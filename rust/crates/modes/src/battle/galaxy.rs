//! Three live parallax star planes, with the original sort and wrap order.

use uqm_engine::graphics::geometry::Color;
use uqm_engine::graphics::geometry::Point;

pub use uqm_engine::battle::kernel::StarPlane as STAR_BLOCK;

fn projected_coords(point: Point, dx: i16, dy: i16, reduction: u16, step: bool) -> (i32, i32) {
    let x = i32::from(point.x) - i32::from(dx);
    let y = i32::from(point.y) - i32::from(dy);
    if step {
        (x >> reduction, y >> reduction)
    } else {
        (
            (x << 8) / i32::from(reduction),
            (y << 8) / i32::from(reduction),
        )
    }
}

fn project(point: Point, dx: i16, dy: i16, reduction: u16, step: bool) -> Point {
    let (x, y) = projected_coords(point, dx, dy, reduction, step);
    Point {
        x: x as i16,
        y: y as i16,
    }
}

fn wrap_x(x: i16, width: i32) -> i16 {
    let x = i32::from(x);
    (if x < 0 {
        x + width
    } else if x >= width {
        x - width
    } else {
        x
    }) as i16
}

const fn color(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: (r << 3) | (r >> 2),
        g: (g << 3) | (g >> 2),
        b: (b << 3) | (b >> 2),
        a: 255,
    }
}

trait StarPlaneOps {
    fn sort(&mut self);
    fn translate(&mut self, index: usize, dx: i16, dy: i16);
    fn wrap(&mut self, plane: i16, dx: i16, dy: i16, log_height: i32);
}

impl StarPlaneOps for STAR_BLOCK {
    fn sort(&mut self) {
        for i in 0..self.points.len() {
            for j in (i + 1..self.points.len()).rev() {
                if self.points[i].y > self.points[j].y {
                    self.points.swap(i, j);
                }
            }
        }
        self.min_star_index = 0;
    }

    fn translate(&mut self, index: usize, dx: i16, dy: i16) {
        let point = &mut self.points[index];
        point.y = point.y.wrapping_add(dy);
        point.x = point.x.wrapping_add(dx);
    }

    fn wrap(&mut self, plane: i16, dx: i16, dy: i16, log_height: i32) {
        let travel = dy.wrapping_abs();
        let offset = ((log_height << plane) - i32::from(travel)) as i16;
        if dy < 0 {
            wrap_up(self, dx, travel, offset);
        } else {
            wrap_down(self, dx, travel, offset);
        }
    }
}

/// Move the stars up by `travel`. Stars leaving the top come back `offset`
/// lower, starting from the topmost star.
fn wrap_up(stars: &mut STAR_BLOCK, dx: i16, travel: i16, offset: i16) {
    let count = stars.points.len();
    let after = |i: usize| if i + 1 < count { i + 1 } else { 0 };
    let first = stars.min_star_index as usize;
    let mut i = first;
    while stars.points[i].y < travel {
        stars.translate(i, dx, offset);
        i = after(i);
        if i == first {
            return;
        }
    }
    stars.min_star_index = i as u16;
    loop {
        stars.translate(i, dx, travel.wrapping_neg());
        i = after(i);
        if i == first {
            return;
        }
    }
}

/// Move the stars down by `travel`. Stars leaving the bottom come back
/// `offset` higher, starting from the lowest star.
fn wrap_down(stars: &mut STAR_BLOCK, dx: i16, travel: i16, offset: i16) {
    let count = stars.points.len();
    let before = |i: usize| if i > 0 { i - 1 } else { count - 1 };
    let last = before(stars.min_star_index as usize);
    let mut i = last;
    if travel > 0 {
        while stars.points[i].y >= offset {
            stars.translate(i, dx, offset.wrapping_neg());
            i = before(i);
            if i == last {
                return;
            }
        }
        stars.min_star_index = if i + 1 == count { 0 } else { (i + 1) as u16 };
    }
    loop {
        stars.translate(i, dx, travel);
        i = before(i);
        if i == last {
            return;
        }
    }
}

pub(crate) mod engine {
    use super::*;
    use uqm_engine::battle::flags::POINT_PRIMITIVE;
    use uqm_engine::battle::Cx;

    use uqm_engine::battle::STAMP_PRIMITIVE;
    use uqm_engine::math::battle_types::{
        BACKGROUND_SHIFT, MAX_REDUCTION, MAX_VIS_REDUCTION, MAX_ZOOM_OUT, ONE_SHIFT, ZOOM_SHIFT,
    };

    const COUNTS: [usize; 3] = [30, 60, 90];

    pub fn init_galaxy(cx: &mut Cx<'_>) {
        let (screen_width, screen_height) = cx.screen_dimensions();
        let stars = uqm_engine::battle::frames::FrameSelection::retain(
            &cx.kernel.renderer,
            cx.kernel.stars_in_space,
        );
        let mut factor = ONE_SHIFT + MAX_REDUCTION + (BACKGROUND_SHIFT - 3);
        let mut p = 0;
        for (plane, count) in COUNTS.into_iter().enumerate() {
            for index in 0..count {
                assert_eq!(cx.display_pool().alloc(), Some(p as u16));
                if p == 30 || p == 90 {
                    factor += 1;
                }
                let point = Point {
                    x: ((cx.random() as u16 as i32 % (screen_width - 64)) as i16)
                        .wrapping_shl(factor),
                    y: ((cx.random() as u16 as i32 % screen_height) as i16).wrapping_shl(factor),
                };
                cx.kernel.star_planes[plane].points[index] = point;
                cx.kernel.star_planes[plane].displayed[index] = Point { x: 0, y: 0 };
                let tint = if p < 90 {
                    color(11, 11, 31)
                } else if cx.world.activity() as u8 != 3 {
                    color(21, 21, 21)
                } else if cx
                    .world
                    .story_state(uqm_engine::StoryKey::ARILOU_SPACE_SIDE)
                    <= 1
                {
                    color(20, 0, 0)
                } else {
                    color(0, 14, 0)
                };
                let primitive = cx.display_primitive(p as u16);
                primitive.kind = if p < 90 {
                    STAMP_PRIMITIVE
                } else {
                    POINT_PRIMITIVE
                };
                primitive.color = tint;
                if p < 90 {
                    primitive.set_frame(stars.clone());
                    cx.kernel.star_planes[plane].frames[index] = stars.clone();
                }
                p += 1;
            }
            cx.kernel.star_planes[plane].sort();
        }
    }

    /// # Safety
    /// InitGalaxy must have completed; all display primitives and frames remain live.
    fn change_star_frames(cx: &mut Cx<'_>, step: bool, reduction: u16) {
        let star_frame = uqm_engine::battle::frames::FrameSelection::retain(
            &cx.kernel.renderer,
            cx.kernel.stars_in_space,
        );
        if cx.world.activity() as u8 == 3 {
            let mut p = 0;
            for (plane, offset) in [58, 26].into_iter().enumerate() {
                for index in 0..COUNTS[plane] {
                    let random = cx.random();
                    let frame = cx.absolute_frame(star_frame.view(), (random & 31) as u16 + offset);
                    cx.display_primitive(p as u16).set_frame(frame.clone());
                    cx.kernel.star_planes[plane].frames[index] = frame;
                    p += 1;
                }
            }
        } else {
            let mut frames = [cx.advance_frame(star_frame.view()), star_frame];
            let types = if step {
                if reduction > 0 {
                    frames[0] = frames[1].clone();
                    [STAMP_PRIMITIVE, POINT_PRIMITIVE]
                } else {
                    [STAMP_PRIMITIVE; 2]
                }
            } else if reduction > 1 << ZOOM_SHIFT {
                [POINT_PRIMITIVE; 2]
            } else {
                [STAMP_PRIMITIVE, POINT_PRIMITIVE]
            };
            let mut p = 0;
            for plane in 0..2 {
                for index in 0..COUNTS[plane] {
                    cx.display_primitive(p as u16).kind = types[plane];
                    cx.display_primitive(p as u16)
                        .set_frame(frames[plane].clone());
                    cx.kernel.star_planes[plane].frames[index] = frames[plane].clone();
                    p += 1;
                }
            }
        }
    }

    /// Step each hyperspace star to the next of its 32 animation frames.
    fn animate_hyperspace_stars(cx: &mut Cx<'_>) {
        for (plane, count) in COUNTS.into_iter().enumerate().take(2) {
            let offset = if plane == 0 { 0 } else { 30 };
            for index in 0..count {
                let frame = cx.kernel.star_planes[plane].frames[index].clone();
                let base = cx.frame_number(frame.view()).wrapping_sub(26);
                let frame = cx.absolute_frame(
                    frame.view(),
                    ((base & !31) + (base.wrapping_add(1) & 31)).wrapping_add(26),
                );
                cx.display_primitive((offset + index) as u16)
                    .set_frame(frame.clone());
                cx.kernel.star_planes[plane].frames[index] = frame;
            }
        }
    }

    /// Where the view's corner lies on a star plane, and the plane's zoom.
    struct PlaneView {
        dx: i16,
        dy: i16,
        reduction: u16,
        step: bool,
    }

    impl PlaneView {
        fn nearest(cx: &Cx<'_>, (width, height): (i32, i32), reduction: u16, step: bool) -> Self {
            if cx.world.activity() as u8 != 3 {
                return Self {
                    dx: cx.kernel.space_origin.x,
                    dy: cx.kernel.space_origin.y,
                    reduction: if step {
                        reduction.wrapping_add(ONE_SHIFT as u16)
                    } else {
                        reduction.wrapping_shl(ONE_SHIFT)
                    },
                    step,
                };
            }
            let corner = |extent: i32| {
                (((extent >> 1) as i16 as i32)
                    - (extent >> ((MAX_REDUCTION + 1) - MAX_VIS_REDUCTION))) as i16
            };
            Self {
                dx: corner(width),
                dy: corner(height),
                reduction: if step {
                    (MAX_VIS_REDUCTION + ONE_SHIFT) as u16
                } else {
                    (MAX_ZOOM_OUT << ONE_SHIFT) as u16
                },
                step,
            }
        }

        /// The view of the next plane, twice as far away.
        fn farther(&self) -> Self {
            Self {
                dx: self.dx.wrapping_shl(1),
                dy: self.dy.wrapping_shl(1),
                reduction: if self.step {
                    self.reduction.wrapping_add(1)
                } else {
                    self.reduction.wrapping_shl(1)
                },
                step: self.step,
            }
        }

        fn shows(&self, star: Point, displayed: Point) -> bool {
            projected_coords(star, self.dx, self.dy, self.reduction, self.step)
                == (i32::from(displayed.x), i32::from(displayed.y))
        }

        fn project(&self, star: Point) -> Point {
            project(star, self.dx, self.dy, self.reduction, self.step)
        }
    }

    fn place_stars(cx: &mut Cx<'_>, mut view: PlaneView, mut width: i32, redraw: bool) {
        let mut p = 0;
        for (plane, count) in COUNTS.into_iter().enumerate() {
            let stars = &cx.kernel.star_planes[plane];
            if !redraw && view.shows(stars.points[0], stars.displayed[0]) {
                break;
            }
            for index in 0..count {
                let stars = &mut cx.kernel.star_planes[plane];
                stars.points[index].x = wrap_x(stars.points[index].x, width);
                let point = view.project(stars.points[index]);
                stars.displayed[index] = point;
                cx.display_primitive(p as u16).set_point(point);
                p += 1;
            }
            view = view.farther();
            width <<= 1;
        }
    }

    pub fn move_galaxy(cx: &mut Cx<'_>, view: u32, mut dx: i16, mut dy: i16, scale: i32) {
        let (screen_width, screen_height) = cx.screen_dimensions();
        let width = (screen_width - 64) << (ONE_SHIFT + MAX_REDUCTION);
        let height = screen_height << (ONE_SHIFT + MAX_REDUCTION);
        // VIEW_STABLE=0, VIEW_CHANGE=2; TFB_SCALE_STEP=0.
        if view != 0 {
            let reduction = cx.b.zoom_out as u16;
            let step = scale == 0;
            if view == 2 {
                change_star_frames(cx, step, reduction);
            }
            if cx.world.activity() as u8 == 3 {
                animate_hyperspace_stars(cx);
                dx = dx.wrapping_shl(3);
                dy = dy.wrapping_shl(3);
            }
            for plane in (0..3).rev() {
                cx.kernel.star_planes[plane].wrap(plane as i16, dx, dy, height);
            }
            let nearest = PlaneView::nearest(cx, (width, height), reduction, step);
            place_stars(cx, nearest, width, view == 2);
        }
        cx.display_pool().background_order(180);
    }
}

pub use engine::{init_galaxy, move_galaxy};

#[cfg(test)]
mod tests {
    use super::*;
    fn block(points: &[Point]) -> STAR_BLOCK {
        let mut plane = STAR_BLOCK::new(points.len());
        plane.points.copy_from_slice(points);
        plane
    }

    #[test]
    fn sort_preserves_the_original_equal_y_swap_order() {
        let mut points = [
            Point { x: 0, y: 5 },
            Point { x: 1, y: 5 },
            Point { x: 2, y: 1 },
        ];
        {
            let mut plane = block(&points);
            plane.sort();
            points.copy_from_slice(&plane.points);
        }
        assert_eq!(points.map(|p| p.x), [2, 1, 0]);
    }

    #[test]
    fn vertical_wrap_rotates_the_sorted_start_both_directions() {
        let mut points = [
            Point { x: 0, y: 1 },
            Point { x: 1, y: 4 },
            Point { x: 2, y: 9 },
        ];
        let mut block = block(&points);
        {
            block.sort();
            block.wrap(0, 3, -2, 10);
            points.copy_from_slice(&block.points);
            assert_eq!(points.map(|p| (p.x, p.y)), [(3, 9), (4, 2), (5, 7)]);
            assert_eq!(block.min_star_index, 1);
            block.wrap(0, -3, 2, 10);
            points.copy_from_slice(&block.points);
            assert_eq!(points.map(|p| (p.x, p.y)), [(0, 1), (1, 4), (2, 9)]);
            assert_eq!(block.min_star_index, 0);
            block.wrap(0, 1, 0, 10);
            points.copy_from_slice(&block.points);
            assert_eq!(points.map(|p| p.x), [1, 2, 3]);
        }
    }

    #[test]
    fn repeated_wraps_match_each_points_translation_across_cyclic_segments() {
        for plane in 0..3 {
            let height = 10 << plane;
            let mut points = [
                Point { x: 0, y: 0 },
                Point { x: 1, y: 2 },
                Point { x: 2, y: 5 },
                Point { x: 3, y: 9 },
            ];
            let mut expected = points;
            let mut block = block(&points);
            {
                block.sort();
                for dy in [-3, 1, 8, -7, 0, 2, -1] {
                    block.wrap(plane, 3, dy, 10);
                    points.copy_from_slice(&block.points);
                    for point in &mut expected {
                        point.x += 3;
                        point.y = (point.y + dy).rem_euclid(height);
                    }
                    assert_eq!(points.map(|p| (p.x, p.y)), expected.map(|p| (p.x, p.y)));
                }
            }
        }
    }

    #[test]
    fn projection_preserves_shift_vs_signed_division_rounding() {
        let p = Point { x: -1, y: 15 };
        let step = project(p, 0, 0, 2, true);
        let smooth = project(p, 0, 0, 1024, false);
        assert_eq!((step.x, step.y), (-1, 3));
        assert_eq!((smooth.x, smooth.y), (0, 3));
        assert_eq!(wrap_x(-1, 8192), 8191);
        assert_eq!(wrap_x(8192, 8192), 0);
        assert_eq!(color(11, 11, 31).b, 255);
    }
}
