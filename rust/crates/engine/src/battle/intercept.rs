//! Fixed-width prediction over retained subject projections.

use super::flags::*;
use super::{Cx, Subject};
use crate::graphics::geometry::Point;
use crate::graphics::intersection::IntersectControl;
use crate::math::battle_types::ONE_SHIFT;
use crate::math::velocity::{VelocityDesc, VELOCITY_SHIFT};

fn c_size(v: i32) -> i16 {
    v as i16
}

fn velocity_to_world(v: i64) -> i16 {
    (v >> VELOCITY_SHIFT) as i16
}

/// The part of a sweep during which two spans overlap on one axis, measured in
/// distance travelled toward each other.
struct AxisWindow {
    begin: i32,
    end: i32,
    speed: i32,
}

impl AxisWindow {
    /// `None` when the spans never meet at this speed.
    fn new(positions: [i16; 2], extents: [i16; 2], travel: [i16; 2]) -> Option<Self> {
        let distance = i32::from(c_size(i32::from(positions[1]) - i32::from(positions[0])));
        let mut begin = i32::from(c_size(distance - i32::from(extents[0]) + 1));
        let mut end = i32::from(c_size(distance + i32::from(extents[1]) - 1));
        let mut speed = i32::from(c_size(i32::from(travel[0]) - i32::from(travel[1])));
        if !axis_possible(begin, end, speed) {
            return None;
        }
        if end < 0 {
            (begin, end) = (i32::from(c_size(-end)), i32::from(c_size(-begin)));
        } else if begin <= 0 {
            if speed < 0 {
                end = i32::from(c_size(-begin));
            }
            begin = 0;
        }
        if speed < 0 {
            speed = i32::from(c_size(-speed));
        }
        Some(Self {
            begin,
            end: end.min(speed),
            speed,
        })
    }

    fn widened(&self) -> (i64, i64, i64) {
        (self.begin.into(), self.end.into(), self.speed.into())
    }
}

/// Return the first turn at which the two swept rectangles can overlap.
///
/// This is the integer-only broad phase from `PlotIntercept`; the engine
/// narrow-phase collision callback is applied by the live implementation.
pub fn intercept_window(
    p0: (i16, i16),
    v0: (i16, i16),
    p1: (i16, i16),
    v1: (i16, i16),
    max_turns: u16,
    extents: [(i16, i16); 2],
) -> Option<(i16, i16)> {
    let travel = |speed: i16| velocity_to_world(i64::from(speed) * i64::from(max_turns));
    let y = AxisWindow::new(
        [p0.1, p1.1],
        [extents[0].1, extents[1].1],
        [travel(v0.1), travel(v1.1)],
    )?;
    let x = AxisWindow::new(
        [p0.0, p1.0],
        [extents[0].0, extents[1].0],
        [travel(v0.0), travel(v1.0)],
    )?;
    let (begin, end, fract) = match (x.speed, y.speed) {
        (0, 0) => return Some((0, 0)),
        (0, _) => y.widened(),
        (_, 0) => x.widened(),
        _ => {
            let (x_begin, x_end, x_speed) = x.widened();
            let (y_begin, y_end, y_speed) = y.widened();
            (
                (x_begin * y_speed).max(y_begin * x_speed),
                (x_end * y_speed).min(y_end * x_speed),
                x_speed * y_speed,
            )
        }
    };
    let first = if begin * i64::from(max_turns) < fract {
        0
    } else {
        ((begin * i64::from(max_turns)) / fract) as i16
    };
    let last = if end >= fract {
        (i32::from(max_turns) - 1) as i16
    } else {
        ((end * i64::from(max_turns)) / fract) as i16
    };
    (first <= last).then_some((first, last))
}

fn axis_possible(t0: i32, t1: i32, velocity: i32) -> bool {
    (t0 <= 0 && t1 >= 0) || (t0 > 0 && velocity >= t0) || (t1 < 0 && velocity <= t1)
}

fn current_velocity(v: &crate::math::velocity::VelocityDesc) -> (i16, i16) {
    let (x, y) = v.get_current_components();
    (x as i16, y as i16)
}

/// The turns to look ahead, cut short by whichever subject expires first.
fn turns_alive(a: &Subject, b: &Subject, turns: u16) -> u16 {
    [a, b]
        .into_iter()
        .filter(|subject| subject.flags & FINITE_LIFE as u16 != 0)
        .fold(turns, |turns, subject| turns.min(subject.life))
}

/// The world position and size of a subject's collision frame.
fn frame_bounds(cx: &Cx<'_>, subject: &Subject) -> ((i16, i16), (i16, i16)) {
    let rect = cx.frame_rect(cx.subject_intersect_frame(subject));
    let world = |pixels: i32| pixels.wrapping_shl(ONE_SHIFT) as i16;
    let at = subject.current.location;
    (
        (
            at.x.wrapping_add(world(rect.corner.x.into())),
            at.y.wrapping_add(world(rect.corner.y.into())),
        ),
        (
            world(rect.extent.width.into()),
            world(rect.extent.height.into()),
        ),
    )
}

/// A subject moved ahead of the live battle for collision tests.
struct Projection {
    control: IntersectControl,
    position: Point,
    velocity: VelocityDesc,
}

impl Projection {
    fn new(subject: &Subject) -> Self {
        Self {
            control: subject.intersection(),
            position: subject.current.location,
            velocity: subject.velocity,
        }
    }

    fn advance(&mut self, turns: u16) {
        let (x, y) = next_velocity(&mut self.velocity, turns);
        self.position.x = self.position.x.wrapping_add(x);
        self.position.y = self.position.y.wrapping_add(y);
        self.end_at_position();
    }

    fn step(&mut self) {
        self.control.intersect_stamp.origin = self.control.end_point;
        self.advance(1);
    }

    fn end_at_position(&mut self) {
        self.control.end_point.x = self.position.x >> ONE_SHIFT;
        self.control.end_point.y = self.position.y >> ONE_SHIFT;
    }
}

pub fn plot_intercept(cx: &mut Cx<'_>, a: &Subject, b: &Subject, turns: u16, margin: u16) -> u16 {
    let turns = turns_alive(a, b, turns);
    let ((pos_a, size_a), (pos_b, size_b)) = if margin != 0 {
        let (from, to) = (a.current.location, b.current.location);
        let size = (i32::from(margin) << 1) as i16;
        let reach = margin as i16;
        (
            ((from.x, from.y), (1, 1)),
            (
                (to.x.wrapping_sub(reach), to.y.wrapping_sub(reach)),
                (size, size),
            ),
        )
    } else {
        (frame_bounds(cx, a), frame_bounds(cx, b))
    };
    let Some((first, last)) = intercept_window(
        pos_a,
        current_velocity(&a.velocity),
        pos_b,
        current_velocity(&b.velocity),
        turns,
        [size_a, size_b],
    ) else {
        return 0;
    };
    if margin != 0 {
        return (first as u16).wrapping_add(1);
    }

    let appearing = (a.flags | b.flags) & APPEARING as u16 != 0;
    let (mut a, mut b) = (Projection::new(a), Projection::new(b));
    if first != 0 {
        a.advance(first as u16);
        b.advance(first as u16);
    }
    let mut turn = first;
    loop {
        turn = turn.wrapping_add(1);
        a.step();
        b.step();
        let hit = cx.projected_intersect(&mut a.control, &mut b.control, MAX_TIME_VALUE as u16);
        if hit == 1 && turn == 1 && appearing {
            // Already touching when it appeared: undo the collision's cut.
            a.end_at_position();
            b.end_at_position();
        } else if hit != 0 {
            return turn as u16;
        }
        if turn >= last {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intersect_window_handles_stationary_and_relative_motion() {
        assert_eq!(
            intercept_window((0, 0), (0, 0), (0, 0), (0, 0), 10, [(1, 1), (1, 1)]),
            Some((0, 0))
        );
        assert_eq!(
            intercept_window((0, 0), (640, 0), (50, 0), (0, 0), 10, [(1, 1), (1, 1)]),
            Some((2, 2))
        );
        assert_eq!(
            intercept_window((0, 0), (0, 0), (100, 100), (0, 0), 10, [(1, 1), (1, 1)]),
            None
        );
    }
    #[test]
    fn intercept_requires_overlapping_time_windows_on_both_axes() {
        assert_eq!(
            intercept_window((0, 0), (320, 640), (100, 100), (0, 0), 20, [(1, 1), (1, 1)]),
            None
        );
        assert_eq!(
            intercept_window((0, 0), (320, 320), (100, 100), (0, 0), 20, [(1, 1), (1, 1)]),
            Some((10, 10))
        );
    }
    #[test]
    fn intercept_handles_negative_motion_and_one_stationary_axis() {
        for (position, velocity) in [(100, 320), (-100, -320)] {
            assert_eq!(
                intercept_window(
                    (0, 0),
                    (velocity, 0),
                    (position, 0),
                    (-velocity, 0),
                    10,
                    [(1, 1), (1, 1)]
                ),
                Some((5, 5))
            );
        }
        assert_eq!(
            intercept_window((0, 0), (0, 320), (0, 50), (0, 0), 10, [(1, 1), (1, 1)]),
            Some((5, 5))
        );
    }
    #[test]
    fn intercept_rejects_receding_objects_and_preserves_initial_overlap() {
        assert_eq!(
            intercept_window((0, 0), (-320, 0), (100, 0), (320, 0), 10, [(1, 1), (1, 1)]),
            None
        );
        assert_eq!(
            intercept_window((0, 0), (0, 0), (3, 3), (0, 0), 0, [(4, 4), (4, 4)]),
            Some((0, 0))
        );
    }
    #[test]
    fn intercept_narrows_turn_endpoints_to_signed_size_before_comparing() {
        assert_eq!(
            intercept_window((0, 0), (16, 0), (19000, 0), (0, 0), 40000, [(1, 1), (1, 1)]),
            Some((-27536, -27536))
        );
    }
}

#[cfg(test)]
mod conversion_tests {
    use super::*;
    #[test]
    fn conversion_widths_follow_signed_size_and_unsigned_count() {
        assert_eq!(c_size(32768), i16::MIN);
        assert_eq!(
            velocity_to_world(i64::from(i16::MAX) * 64),
            (i32::from(i16::MAX) * 2) as i16
        );
        assert_eq!(crate::math::normalize_angle(-1), 63);
        assert_eq!(crate::math::facing_to_angle(15), 60);
    }
}

pub fn next_velocity(v: &mut crate::math::velocity::VelocityDesc, turns: u16) -> (i16, i16) {
    let (x, y) = v.get_next_components(turns);
    (x as i16, y as i16)
}
