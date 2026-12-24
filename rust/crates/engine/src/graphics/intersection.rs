//! Fixed-point collision walker, ported from intersec.c (GPL-2.0-or-later).
use super::drawable::FrameId;
use super::geometry::{Extent, HotSpot, Point, Rect};
use super::image::ImageRef;
use super::renderer::Renderer;

/// A stamp: a frame at an origin (C: `STAMP`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub origin: Point,
    pub frame: FrameId,
}

/// A moving stamp's sweep for collision tests (C: `INTERSECT_CONTROL`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntersectControl {
    pub last_time_val: u16,
    pub end_point: Point,
    pub intersect_stamp: Stamp,
}

/// What the sweep reads of a stamp's frame.
#[derive(Clone, Debug)]
struct Shape {
    hot_spot: HotSpot,
    bounds: Extent,
    image: Option<ImageRef>,
}

const TIME_SHIFT: u32 = 8;
const TIME_SCALE: i16 = 1 << TIME_SHIFT;
const MAX_TIME_VALUE: u16 = TIME_SCALE as u16 + 1;

type ImageIntersect<'a> =
    dyn FnMut(Option<&ImageRef>, Point, Option<&ImageRef>, Point, &Rect) -> bool + 'a;

/// One axis of a stamp's Bresenham walk.
struct WalkAxis {
    step: i16,
    delta: i16,
    error: i16,
}

impl WalkAxis {
    fn new(travel: i16) -> Self {
        let (step, delta) = if travel >= 0 {
            (1, travel)
        } else {
            (-1, travel.wrapping_neg())
        };
        Self {
            step,
            delta,
            error: 0,
        }
    }

    /// Take one step of the walk and return the pixels moved.
    fn advance(&mut self, cycle: i16) -> i16 {
        self.error = self.error.wrapping_sub(self.delta);
        if self.error > 0 {
            return 0;
        }
        self.error = self.error.wrapping_add(cycle);
        self.step
    }

    /// Take `steps` steps of the walk at once and return the pixels moved.
    fn skip(&mut self, steps: u16, cycle: i16) -> i16 {
        let error = i64::from(self.error) - i64::from(self.delta) * i64::from(steps);
        if error > 0 {
            self.error = error as i16;
            return 0;
        }
        let pixels = ((error / i64::from(cycle)) as i16)
            .wrapping_neg()
            .wrapping_add(1);
        self.error = (error + i64::from(cycle) * i64::from(pixels)) as i16;
        self.step.wrapping_mul(pixels)
    }
}

/// A stamp's walk along its path, `cycle` steps in `TIME_SCALE` ticks.
struct Walker {
    corner: Point,
    x: WalkAxis,
    y: WalkAxis,
    cycle: i16,
    time_error: i16,
}

impl Walker {
    fn new(path: &Rect) -> Self {
        let mut x = WalkAxis::new(path.extent.width);
        let mut y = WalkAxis::new(path.extent.height);
        let cycle = x.delta.max(y.delta);
        x.error = cycle;
        y.error = cycle;
        Self {
            corner: path.corner,
            x,
            y,
            cycle,
            time_error: 0,
        }
    }

    fn move_by(&mut self, x: i16, y: i16) {
        self.corner.x = self.corner.x.wrapping_add(x);
        self.corner.y = self.corner.y.wrapping_add(y);
    }

    fn fast_forward(&mut self, ticks: u16) {
        let progress = (self.cycle as u16).wrapping_mul(ticks);
        self.time_error = (progress & (TIME_SCALE as u16 - 1)) as i16;
        let steps = progress >> TIME_SHIFT;
        if steps > 0 {
            let x = self.x.skip(steps, self.cycle);
            let y = self.y.skip(steps, self.cycle);
            self.move_by(x, y);
        }
    }

    /// Advance one tick. Returns whether the walk took a step.
    fn tick(&mut self) -> bool {
        self.time_error = self.time_error.wrapping_add(self.cycle);
        if self.time_error < TIME_SCALE {
            return false;
        }
        self.time_error = self.time_error.wrapping_sub(TIME_SCALE);
        let x = self.x.advance(self.cycle);
        let y = self.y.advance(self.cycle);
        self.move_by(x, y);
        true
    }
}

fn shapes_overlap(
    (shape0, corner0): (&Shape, Point),
    (shape1, corner1): (&Shape, Point),
    images_intersect: &mut ImageIntersect<'_>,
) -> bool {
    let bounds = |shape: &Shape, corner| Rect {
        corner,
        extent: shape.bounds,
    };
    let mut overlap = Rect::default();
    super::bbox::box_intersect(
        bounds(shape0, corner0),
        bounds(shape1, corner1),
        &mut overlap,
    ) != 0
        && images_intersect(
            shape0.image.as_ref(),
            corner0,
            shape1.image.as_ref(),
            corner1,
            &overlap,
        )
}

// SIZE and COUNT in the C algorithm are signed/unsigned 16-bit. Wrapping
// operations preserve assignment narrowing, including the fast-forward COUNT.
fn frame_intersect(
    (control0, frame0, r0): (&mut IntersectControl, &Shape, &mut Rect),
    (control1, frame1, r1): (&mut IntersectControl, &Shape, &mut Rect),
    (mut t0, t1): (u16, u16),
    images_intersect: &mut ImageIntersect<'_>,
) -> u16 {
    let mut walk0 = Walker::new(r0);
    let mut walk1 = Walker::new(r1);
    let mut hit = |walk0: &Walker, walk1: &Walker| {
        shapes_overlap(
            (frame0, walk0.corner),
            (frame1, walk1.corner),
            images_intersect,
        )
    };

    if t0 == 0 {
        // C jumps directly to CheckFirstIntersection, bypassing last_time_val.
        t0 = 1;
        if hit(&walk0, &walk1) {
            return t0;
        }
        if t0 > t1 {
            return 0;
        }
    } else {
        walk0.fast_forward(t0 - 1);
        walk1.fast_forward(t0 - 1);
        r0.corner = walk0.corner;
        r1.corner = walk1.corner;
        control0.last_time_val = t0;
        control1.last_time_val = t0;
    }

    loop {
        t0 = t0.wrapping_add(1);
        let moved0 = walk0.tick();
        let moved1 = walk1.tick();
        if (moved0 || moved1) && hit(&walk0, &walk1) {
            return t0;
        }
        if moved0 {
            r0.corner = walk0.corner;
            control0.last_time_val = t0;
        }
        if moved1 {
            r1.corner = walk1.corner;
            control1.last_time_val = t0;
        }
        if t0 > t1 {
            return 0;
        }
    }
}

/// C: `DrawablesIntersect`: the first tick (1-based) within `max_time` at
/// which the two sweeping stamps' pixels overlap, or zero; on a hit both
/// end points move to the last positions before it. Both stamps are frames
/// of `renderer`.
pub fn drawables_intersect(
    renderer: &Renderer,
    control0: &mut IntersectControl,
    control1: &mut IntersectControl,
    max_time: u16,
) -> u16 {
    renderer.with(|g| {
        let shape = |frame: FrameId| {
            (!frame.is_null()).then(|| {
                let frame = g.frame(frame);
                Shape {
                    hot_spot: frame.hot_spot,
                    bounds: frame.bounds,
                    image: frame.image.clone(),
                }
            })
        };
        let shapes = (
            shape(control0.intersect_stamp.frame),
            shape(control1.intersect_stamp.frame),
        );
        sweep(
            control0,
            control1,
            shapes,
            max_time,
            &mut |a, ao, b, bo, area| {
                super::image::intersect(
                    &g.images,
                    a.unwrap_or_else(|| panic!("collision frame without an image")),
                    ao,
                    b.unwrap_or_else(|| panic!("collision frame without an image")),
                    bo,
                    *area,
                )
            },
        )
    })
}

/// How two swept boxes approach each other along one axis: the relative
/// travel at which they start and stop sharing pixels, and the relative
/// travel of the whole sweep.
#[derive(Clone, Copy)]
struct Approach {
    first: i16,
    last: i16,
    travel: i16,
}

impl Approach {
    fn new(offset: i16, (size0, size1): (i16, i16), travel: i16) -> Self {
        Self {
            first: offset.wrapping_sub(size0).wrapping_add(1),
            last: offset.wrapping_add(size1).wrapping_sub(1),
            travel,
        }
    }

    fn meets(&self) -> bool {
        (self.first <= 0 && self.last >= 0)
            || (self.first > 0 && self.travel >= self.first)
            || (self.last < 0 && self.travel <= self.last)
    }

    /// The same approach with its travel made positive, widened by a pixel
    /// at each end.
    fn forward(self) -> Self {
        let Self {
            mut first,
            mut last,
            mut travel,
        } = self;
        if last < 0 {
            (first, last) = (last.wrapping_neg(), first.wrapping_neg());
        } else if first <= 0 {
            if travel < 0 {
                last = first.wrapping_neg();
            }
            first = 0;
        }
        if travel < 0 {
            travel = travel.wrapping_neg();
        }
        Self {
            first: first.wrapping_sub(1),
            last: last.min(travel).wrapping_add(1),
            travel,
        }
    }
}

/// The ticks between which the boxes can overlap on both axes.
fn time_window(x: Approach, y: Approach, max_time: u16) -> (i16, i16) {
    if x.travel == 0 && y.travel == 0 {
        return (0, 0);
    }
    let (x, y) = (x.forward(), y.forward());
    let (dx, dy) = (i64::from(x.travel), i64::from(y.travel));
    let (begin, end, scale) = if dx == 0 {
        (i64::from(y.first), i64::from(y.last), dy)
    } else if dy == 0 {
        (i64::from(x.first), i64::from(x.last), dx)
    } else {
        (
            (i64::from(x.first) * dy).max(i64::from(y.first) * dx),
            (i64::from(x.last) * dy).min(i64::from(y.last) * dx),
            dx * dy,
        )
    };

    let begin = begin << TIME_SHIFT;
    let first = if begin < scale {
        0
    } else {
        (begin / scale) as i16
    };
    let shifted_end = end << TIME_SHIFT;
    let last = if end >= scale || shifted_end >= scale * i64::from(max_time) {
        (max_time - 1) as i16
    } else {
        (((shifted_end + scale - 1) / scale) as i16).wrapping_sub(1)
    };
    (first, last)
}

/// The path of a stamp's top left corner, with its travel as the extent.
fn path(control: &IntersectControl, shape: &Shape) -> Rect {
    let origin = control.intersect_stamp.origin;
    Rect {
        corner: Point {
            x: origin.x.wrapping_sub(shape.hot_spot.x),
            y: origin.y.wrapping_sub(shape.hot_spot.y),
        },
        extent: Extent {
            width: control.end_point.x.wrapping_sub(origin.x),
            height: control.end_point.y.wrapping_sub(origin.y),
        },
    }
}

fn stop_at(control: &mut IntersectControl, shape: &Shape, corner: Point) {
    control.end_point.x = corner.x.wrapping_add(shape.hot_spot.x);
    control.end_point.y = corner.y.wrapping_add(shape.hot_spot.y);
}

fn sweep(
    control0: &mut IntersectControl,
    control1: &mut IntersectControl,
    shapes: (Option<Shape>, Option<Shape>),
    max_time: u16,
    images_intersect: &mut ImageIntersect<'_>,
) -> u16 {
    if max_time == 0 {
        return 0;
    }
    let max_time = max_time.min(MAX_TIME_VALUE);

    control0.last_time_val = 0;
    control1.last_time_val = 0;
    let (Some(frame0), Some(frame1)) = shapes else {
        return 0;
    };
    let mut r0 = path(control0, &frame0);
    let mut r1 = path(control1, &frame1);

    let x = Approach::new(
        r1.corner.x.wrapping_sub(r0.corner.x),
        (frame0.bounds.width, frame1.bounds.width),
        r0.extent.width.wrapping_sub(r1.extent.width),
    );
    let y = Approach::new(
        r1.corner.y.wrapping_sub(r0.corner.y),
        (frame0.bounds.height, frame1.bounds.height),
        r0.extent.height.wrapping_sub(r1.extent.height),
    );
    if !y.meets() || !x.meets() {
        return 0;
    }
    let (first, last) = time_window(x, y, max_time);
    if first > last {
        return 0;
    }

    let intersect_time = frame_intersect(
        (control0, &frame0, &mut r0),
        (control1, &frame1, &mut r1),
        (first as u16, last as u16),
        images_intersect,
    );
    if intersect_time != 0 {
        stop_at(control0, &frame0, r0.corner);
        stop_at(control1, &frame1, r1.corner);
    }
    intersect_time
}

/// A collision sweep holding its frame while the sweep updates its end
/// point.
pub struct FrameIntersection {
    renderer: Renderer,
    control: IntersectControl,
    frame: super::drawable::ContextFrame,
}

impl FrameIntersection {
    pub fn new(renderer: &Renderer, frame: super::drawable::ContextFrame, origin: Point) -> Self {
        Self {
            renderer: renderer.clone(),
            control: IntersectControl {
                last_time_val: 0,
                end_point: origin,
                intersect_stamp: Stamp {
                    origin,
                    frame: frame.frame(),
                },
            },
            frame,
        }
    }

    pub fn set_frame(&mut self, frame: super::drawable::ContextFrame, origin: Point) {
        self.control.intersect_stamp = Stamp {
            origin,
            frame: frame.frame(),
        };
        self.control.end_point = origin;
        self.frame = frame;
    }

    pub fn intersect(&mut self, other: &mut Self, max_time: u16) -> u16 {
        assert_eq!(
            self.renderer, other.renderer,
            "collision sweeps of two renderers"
        );
        drawables_intersect(
            &self.renderer,
            &mut self.control,
            &mut other.control,
            max_time,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: i16, y: i16) -> Point {
        Point { x, y }
    }

    fn frame(width: i16, height: i16) -> Shape {
        Shape {
            hot_spot: point(0, 0),
            bounds: Extent { width, height },
            image: None,
        }
    }

    struct Probe<'a> {
        control: IntersectControl,
        shape: Option<&'a Shape>,
    }

    impl std::ops::Deref for Probe<'_> {
        type Target = IntersectControl;
        fn deref(&self) -> &IntersectControl {
            &self.control
        }
    }

    impl std::ops::DerefMut for Probe<'_> {
        fn deref_mut(&mut self) -> &mut IntersectControl {
            &mut self.control
        }
    }

    fn control(shape: &Shape, origin: Point, end_point: Point) -> Probe<'_> {
        Probe {
            control: IntersectControl {
                last_time_val: 99,
                end_point,
                intersect_stamp: Stamp {
                    origin,
                    frame: FrameId::NULL,
                },
            },
            shape: Some(shape),
        }
    }

    fn intersect(a: &mut Probe<'_>, b: &mut Probe<'_>, max: u16) -> u16 {
        let shapes = (a.shape.cloned(), b.shape.cloned());
        sweep(
            &mut a.control,
            &mut b.control,
            shapes,
            max,
            &mut |_, _, _, _, _| true,
        )
    }

    #[test]
    fn stationary_overlap_returns_one_and_preserves_zero_last_time() {
        let fa = frame(2, 2);
        let fb = frame(2, 2);
        let mut a = control(&fa, point(0, 0), point(0, 0));
        let mut b = control(&fb, point(1, 1), point(1, 1));
        assert_eq!(intersect(&mut a, &mut b, 257), 1);
        assert_eq!((a.last_time_val, b.last_time_val), (0, 0));
        assert_eq!((a.end_point, b.end_point), (point(0, 0), point(1, 1)));
    }

    #[test]
    fn moving_point_returns_collision_tick_but_previous_noncolliding_endpoint() {
        // cycle=4: pixel steps occur at 65,129,193,257. Search begins at 64.
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(4, 0));
        let mut b = control(&fb, point(2, 0), point(2, 0));
        assert_eq!(intersect(&mut a, &mut b, 257), 129);
        assert_eq!((a.last_time_val, b.last_time_val), (65, 64));
        assert_eq!((a.end_point, b.end_point), (point(1, 0), point(2, 0)));
    }

    #[test]
    fn reverse_motion_has_the_same_time_and_previous_endpoint() {
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(4, 0), point(0, 0));
        let mut b = control(&fb, point(2, 0), point(2, 0));
        assert_eq!(intersect(&mut a, &mut b, 257), 129);
        assert_eq!((a.last_time_val, b.last_time_val), (65, 64));
        assert_eq!(a.end_point, point(3, 0));
    }

    #[test]
    fn simultaneous_steps_are_tested_together_after_fast_forward() {
        // Relative cycle=8 sets t0=96. Each walker starts at its first pixel.
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(4, 0));
        let mut b = control(&fb, point(4, 0), point(0, 0));
        assert_eq!(intersect(&mut a, &mut b, 257), 129);
        assert_eq!((a.last_time_val, b.last_time_val), (96, 96));
        assert_eq!((a.end_point, b.end_point), (point(1, 0), point(3, 0)));
    }

    #[test]
    fn bresenham_minor_axis_does_not_use_linear_sampling() {
        // cycle=5, errors=(5,5): (1,0) at 53, (2,0) at 104, (3,1) at 155.
        // Linear sampling invents (2,1) at 129, but the C walker never visits it.
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(5, 2));
        let mut b = control(&fb, point(2, 1), point(2, 1));
        assert_eq!(intersect(&mut a, &mut b, 257), 0);
        assert_eq!((a.last_time_val, b.last_time_val), (104, 51));
        assert_eq!((a.end_point, b.end_point), (point(5, 2), point(2, 1)));
    }

    #[test]
    fn touching_box_edges_are_not_overlapping_pixels() {
        let fa = frame(2, 2);
        let fb = frame(2, 2);
        let mut a = control(&fa, point(0, 0), point(0, 0));
        let mut b = control(&fb, point(2, 0), point(2, 0));
        assert_eq!(intersect(&mut a, &mut b, 257), 0);
        a.end_point = point(2, 0);
        // First one-pixel move is at 129; the boxes now share a column.
        assert_eq!(intersect(&mut a, &mut b, 257), 129);
        assert_eq!((a.last_time_val, b.last_time_val), (0, 0));
        assert_eq!(a.end_point, point(0, 0));
    }

    #[test]
    fn time_limit_is_inclusive_and_clamped_to_257() {
        for (max, expected) in [(128, 0), (129, 129), (257, 129), (u16::MAX, 129)] {
            let fa = frame(1, 1);
            let fb = frame(1, 1);
            let mut a = control(&fa, point(0, 0), point(4, 0));
            let mut b = control(&fb, point(2, 0), point(2, 0));
            assert_eq!(intersect(&mut a, &mut b, max), expected);
        }
    }

    #[test]
    fn fast_forward_keeps_error_remainders() {
        // t0=192: start=8*191=1528, five steps plus time_error=248.
        // The next pixels are x=6 at 193 and x=7 at 225.
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(8, 0));
        let mut b = control(&fb, point(7, 0), point(7, 0));
        assert_eq!(intersect(&mut a, &mut b, 257), 225);
        assert_eq!((a.last_time_val, b.last_time_val), (193, 192));
        assert_eq!(a.end_point, point(6, 0));
    }

    #[test]
    fn zero_limit_does_not_touch_controls() {
        let shape = Some(frame(1, 1));
        assert_eq!(
            sweep(
                &mut IntersectControl::default(),
                &mut IntersectControl::default(),
                (shape.clone(), shape),
                0,
                &mut |_, _, _, _, _| panic!("early exit must not test pixels"),
            ),
            0
        );
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(4, 0));
        let mut b = control(&fb, point(2, 0), point(2, 0));
        assert_eq!(intersect(&mut a, &mut b, 0), 0);
        assert_eq!((a.last_time_val, b.last_time_val), (99, 99));
        a.shape = None;
        assert_eq!(intersect(&mut a, &mut b, 257), 0);
        assert_eq!((a.last_time_val, b.last_time_val), (0, 0));
    }
    #[test]
    fn diagonal_hit_applies_hotspots_and_updates_only_after_missed_steps() {
        // (dx,dy)=(4,2): (1,0) at 65, then (2,1) at 129.
        let mut fa = frame(1, 1);
        let mut fb = frame(1, 1);
        fa.hot_spot = point(2, 3);
        fb.hot_spot = point(2, 3);
        let mut a = control(&fa, point(10, 20), point(14, 22));
        let mut b = control(&fb, point(12, 21), point(12, 21));
        assert_eq!(intersect(&mut a, &mut b, 257), 129);
        assert_eq!((a.last_time_val, b.last_time_val), (65, 64));
        assert_eq!((a.end_point, b.end_point), (point(11, 20), point(12, 21)));
    }

    #[test]
    fn vertical_motion_in_both_directions_uses_the_same_ticks() {
        for (start, end, previous) in [(0, 4, 1), (4, 0, 3)] {
            let fa = frame(1, 1);
            let fb = frame(1, 1);
            let mut a = control(&fa, point(0, start), point(0, end));
            let mut b = control(&fb, point(0, 2), point(0, 2));
            assert_eq!(intersect(&mut a, &mut b, 257), 129);
            assert_eq!((a.last_time_val, b.last_time_val), (65, 64));
            assert_eq!(a.end_point, point(0, previous));
        }
    }

    #[test]
    fn same_velocity_checks_only_the_initial_pixels() {
        let fa = frame(2, 2);
        let fb = frame(2, 2);
        let mut a = control(&fa, point(0, 0), point(4, 2));
        let mut b = control(&fb, point(1, 1), point(5, 3));
        let mut checks = 0;
        assert_eq!(
            sweep(
                &mut a.control,
                &mut b.control,
                (Some(fa.clone()), Some(fb.clone())),
                257,
                &mut |_, _, _, _, _| {
                    checks += 1;
                    false
                }
            ),
            0
        );
        assert_eq!(checks, 1);
        assert_eq!((a.last_time_val, b.last_time_val), (0, 0));
        assert_eq!((a.end_point, b.end_point), (point(4, 2), point(5, 3)));
    }

    #[test]
    fn bounding_rejection_does_not_call_pixel_intersection() {
        for target in [point(8, 0), point(0, 8)] {
            let fa = frame(1, 1);
            let fb = frame(1, 1);
            let mut a = control(&fa, point(0, 0), point(-4, -4));
            let mut b = control(&fb, target, target);
            assert_eq!(
                sweep(
                    &mut a.control,
                    &mut b.control,
                    (Some(fa.clone()), Some(fb.clone())),
                    257,
                    &mut |_, _, _, _, _| panic!("disjoint swept boxes")
                ),
                0
            );
            assert_eq!((a.last_time_val, b.last_time_val), (0, 0));
        }
    }

    #[test]
    fn frame_fast_forward_narrows_count_and_advances_only_once_per_tick() {
        // COUNT(512*255)=65024, then >>8 is 254. At 257 the walker
        // advances to 255, not 510 or 512, despite cycle exceeding 256.
        let fa = frame(1, 1);
        let fb = frame(1, 1);
        let mut a = control(&fa, point(0, 0), point(512, 0));
        let mut b = control(&fb, point(255, 0), point(255, 0));
        let mut r0 = Rect {
            corner: point(0, 0),
            extent: Extent {
                width: 512,
                height: 0,
            },
        };
        let mut r1 = Rect {
            corner: point(255, 0),
            extent: Extent::default(),
        };
        assert_eq!(
            frame_intersect(
                (&mut a.control, &fa, &mut r0),
                (&mut b.control, &fb, &mut r1),
                (256, 256),
                &mut |_, _, _, _, _| true,
            ),
            257
        );
        assert_eq!(r0.corner, point(254, 0));
        assert_eq!((a.last_time_val, b.last_time_val), (256, 256));
    }
}
