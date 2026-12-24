//! Rectangle intersection, line clipping and the drawn-region bounding box,
//! ported from boxint.c, clipline.c and bbox.c (GPL-2.0-or-later).
use super::geometry::{Extent, Point, Rect};

pub const LEFT: u8 = 1;
pub const TOP: u8 = 2;
pub const RIGHT: u8 = 4;
pub const BOTTOM: u8 = 8;
pub const NOCLIP: u8 = 128;

/// C: `BoxIntersect`: the overlap of `a` with `b` in `out` and the clip code,
/// zero when they do not overlap (`out` is then unchanged).
pub fn box_intersect(a: Rect, b: Rect, out: &mut Rect) -> u8 {
    let mut code = NOCLIP;
    let mut x = i32::from(a.corner.x) - i32::from(b.corner.x);
    let mut w = i32::from(a.extent.width);
    let delta = i32::from(b.extent.width) - x;
    if delta <= w {
        if delta != w {
            w = delta;
            code &= !NOCLIP;
        }
        code |= RIGHT;
    }
    if x <= 0 {
        if x < 0 {
            w += x;
            x = 0;
            code &= !NOCLIP;
        }
        code |= LEFT;
    }
    if w <= 0 {
        return 0;
    }
    let mut y = i32::from(a.corner.y) - i32::from(b.corner.y);
    let mut h = i32::from(a.extent.height);
    let delta = i32::from(b.extent.height) - y;
    if delta <= h {
        if delta != h {
            h = delta;
            code &= !NOCLIP;
        }
        code |= BOTTOM;
    }
    if y <= 0 {
        if y < 0 {
            h += y;
            y = 0;
            code &= !NOCLIP;
        }
        code |= TOP;
    }
    if h <= 0 {
        return 0;
    }
    *out = Rect {
        corner: Point::new(
            (x + i32::from(b.corner.x)) as i16,
            (y + i32::from(b.corner.y)) as i16,
        ),
        extent: Extent::new(w as i16, h as i16),
    };
    code
}

/// C: `BoxUnion`.
pub fn box_union(a: Rect, b: Rect) -> Rect {
    let x = i32::from(a.corner.x).min(i32::from(b.corner.x));
    let y = i32::from(a.corner.y).min(i32::from(b.corner.y));
    let right = (i32::from(a.corner.x) + i32::from(a.extent.width))
        .max(i32::from(b.corner.x) + i32::from(b.extent.width));
    let bottom = (i32::from(a.corner.y) + i32::from(a.extent.height))
        .max(i32::from(b.corner.y) + i32::from(b.extent.height));
    Rect::new(x as i16, y as i16, (right - x) as i16, (bottom - y) as i16)
}

/// A line prepared for Bresenham walking (C: `BRESENHAM_LINE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BresenhamLine {
    pub first: Point,
    pub second: Point,
    pub abs_delta_x: i16,
    pub abs_delta_y: i16,
    pub error_term: i16,
    pub end_points_exchanged: bool,
    pub intersect_code: u8,
}

/// One axis of a sloped line being clipped, measured from its first point.
struct ClipAxis {
    start: i32,
    end: i32,
    min: i32,
    max: i32,
    /// Twice the length of the line along this axis.
    delta: i32,
    /// The clip codes for the `min` and `max` sides.
    sides: (u8, u8),
}

/// Clip a sloped line, first along its longer axis and then along the other.
/// Returns the clipped sides, or `None` when the line misses.
fn clip_sloped(major: &mut ClipAxis, minor: &mut ClipAxis) -> Option<u8> {
    let half = major.delta >> 1;
    let mut code = 0;
    if major.start < major.min {
        major.start = major.min;
        minor.start = (minor.delta * major.start + half) / major.delta;
        if minor.start > minor.max {
            return None;
        }
        code |= major.sides.0;
    }
    if major.end > major.max {
        major.end = major.max;
        minor.end = (minor.delta * major.end + half) / major.delta;
        if minor.end < minor.min {
            return None;
        }
        code |= major.sides.1;
    }
    if minor.start < minor.min {
        minor.start = minor.min;
        major.start = (major.delta * minor.start - half + (minor.delta - 1)) / minor.delta;
        if major.start > major.max {
            return None;
        }
        code |= minor.sides.0;
        code &= !major.sides.0;
    }
    if minor.end > minor.max {
        minor.end = minor.max;
        major.end = (major.delta * (minor.end + 1) - half + (minor.delta - 1)) / minor.delta - 1;
        if major.end < major.min {
            return None;
        }
        code |= minor.sides.1;
        code &= !major.sides.1;
    }
    Some(code)
}

/// The inclusive pixel limits of a clip rectangle.
struct ClipLimits {
    xmin: i32,
    ymin: i32,
    xmax: i32,
    ymax: i32,
}

impl ClipLimits {
    fn new(clip: Rect) -> Self {
        let (xmin, ymin) = (i32::from(clip.corner.x), i32::from(clip.corner.y));
        Self {
            xmin,
            ymin,
            xmax: xmin + i32::from(clip.extent.width) - 1,
            ymax: ymin + i32::from(clip.extent.height) - 1,
        }
    }

    /// Whether both ends of the line, ordered by x, lie past the same side.
    fn misses(&self, l: &BresenhamLine) -> bool {
        let (y0, y1) = (i32::from(l.first.y), i32::from(l.second.y));
        i32::from(l.first.x) > self.xmax
            || i32::from(l.second.x) < self.xmin
            || y0.min(y1) > self.ymax
            || y0.max(y1) < self.ymin
    }

    fn clip_horizontal(&self, l: &mut BresenhamLine) -> u8 {
        let mut code = 0;
        if i32::from(l.first.x) < self.xmin {
            l.first.x = self.xmin as i16;
            code |= LEFT;
        }
        if i32::from(l.second.x) > self.xmax {
            l.second.x = self.xmax as i16;
            code |= RIGHT;
        }
        code
    }

    fn clip_vertical(&self, l: &mut BresenhamLine) -> u8 {
        let mut code = 0;
        if i32::from(l.first.y) < self.ymin {
            l.first.y = self.ymin as i16;
            code |= TOP;
        }
        if i32::from(l.second.y) > self.ymax {
            l.second.y = self.ymax as i16;
            code |= BOTTOM;
        }
        code
    }
}

/// C: `_clip_line`: clip the line to `clip`, with the same half-pixel
/// rounding as the original line walker. Returns the clip code, zero when
/// the line misses.
pub fn clip_line(clip: Rect, l: &mut BresenhamLine) -> u8 {
    if clip.extent.width <= 0 || clip.extent.height <= 0 {
        return 0;
    }
    let limits = ClipLimits::new(clip);
    l.end_points_exchanged = l.first.x > l.second.x;
    if l.end_points_exchanged {
        std::mem::swap(&mut l.first, &mut l.second);
    }
    if limits.misses(l) {
        return 0;
    }
    let (ox, oy) = (i32::from(l.first.x), i32::from(l.first.y));
    let (x1, y1) = (i32::from(l.second.x) - ox, i32::from(l.second.y) - oy);
    let (dx, dy) = (x1.abs() * 2, y1.abs() * 2);
    let up = y1 < 0;
    l.abs_delta_x = dx as i16;
    l.abs_delta_y = (if up { -dy } else { dy }) as i16;

    let (mut x0, mut y0) = (0, 0);
    let sides = if dy == 0 {
        limits.clip_horizontal(l)
    } else if dx == 0 {
        if up {
            std::mem::swap(&mut l.first.y, &mut l.second.y);
            l.abs_delta_y = dy as i16;
        }
        limits.clip_vertical(l)
    } else {
        let mut x = ClipAxis {
            start: 0,
            end: x1,
            min: limits.xmin - ox,
            max: limits.xmax - ox,
            delta: dx,
            sides: (LEFT, RIGHT),
        };
        // A rising line is clipped upside down.
        let (min, max, sides) = if up {
            (oy - limits.ymax, oy - limits.ymin, (BOTTOM, TOP))
        } else {
            (limits.ymin - oy, limits.ymax - oy, (TOP, BOTTOM))
        };
        let mut y = ClipAxis {
            start: 0,
            end: y1,
            min,
            max,
            delta: dy,
            sides,
        };
        let clipped = if dx > dy {
            clip_sloped(&mut x, &mut y)
        } else {
            clip_sloped(&mut y, &mut x)
        };
        let Some(sides) = clipped else {
            return 0;
        };
        let row = |y: i32| (if up { oy - y } else { oy + y }) as i16;
        l.first = Point::new((ox + x.start) as i16, row(y.start));
        l.second = Point::new((ox + x.end) as i16, row(y.end));
        (x0, y0) = (x.start, y.start);
        sides
    };

    if sides == 0 {
        l.error_term = (-(dx.max(dy) >> 1)) as i16;
        l.intersect_code = NOCLIP;
    } else {
        l.error_term = if dx > dy {
            (x0 * dy - y0 * dx - (dx >> 1)) as i16
        } else {
            (y0 * dx - x0 * dy - (dy >> 1)) as i16
        };
        l.intersect_code = sides;
    }
    l.intersect_code
}

/// The region of the main screen drawn since the last flush.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BoundingBox {
    pub valid: bool,
    pub region: Rect,
    pub clip: Rect,
    max: Extent,
}

impl BoundingBox {
    pub const fn new() -> Self {
        Self {
            valid: false,
            region: Rect::new(0, 0, 0, 0),
            clip: Rect::new(0, 0, 0, 0),
            max: Extent::new(0, 0),
        }
    }

    /// C: `TFB_BBox_Init`.
    pub fn init(&mut self, width: i32, height: i32) {
        self.max = Extent::new(width as i16, height as i16);
        self.clip.extent = self.max;
    }

    /// C: `TFB_BBox_Reset`.
    pub fn reset(&mut self) {
        self.valid = false;
    }

    /// C: `TFB_BBox_SetClipRect`.
    pub fn set_clip(&mut self, rect: Option<Rect>) {
        let Some(rect) = rect else {
            self.clip = Rect {
                corner: Point::default(),
                extent: self.max,
            };
            return;
        };
        let (max_w, max_h) = (i32::from(self.max.width), i32::from(self.max.height));
        self.clip = rect;
        self.clip.corner.x = self.clip.corner.x.max(0);
        self.clip.corner.y = self.clip.corner.y.max(0);
        if i32::from(self.clip.corner.x) + i32::from(self.clip.extent.width) > max_w {
            self.clip.extent.width = (max_w - i32::from(self.clip.corner.x)) as i16;
        }
        if i32::from(self.clip.corner.y) + i32::from(self.clip.extent.height) > max_h {
            self.clip.extent.height = (max_h - i32::from(self.clip.corner.y)) as i16;
        }
    }

    /// C: `TFB_BBox_RegisterPoint`.
    pub fn register_point(&mut self, x: i32, y: i32) {
        let x1 = i32::from(self.clip.corner.x);
        let y1 = i32::from(self.clip.corner.y);
        let x2 = x1 + i32::from(self.clip.extent.width) - 1;
        let y2 = y1 + i32::from(self.clip.extent.height) - 1;
        let x = x.max(x1).min(x2);
        let y = y.max(y1).min(y2);
        if !self.valid {
            self.valid = true;
            self.region = Rect::new(x as i16, y as i16, 1, 1);
            return;
        }
        let r = &mut self.region;
        let (rx, ry) = (i32::from(r.corner.x), i32::from(r.corner.y));
        let (ex, ey) = (i32::from(r.extent.width), i32::from(r.extent.height));
        let far_x = rx + ex - 1;
        let far_y = ry + ey - 1;
        if x < rx {
            r.corner.x = x as i16;
            r.extent.width = (ex + rx - x) as i16;
        }
        if y < ry {
            r.corner.y = y as i16;
            r.extent.height = (ey + ry - y) as i16;
        }
        if x > far_x {
            r.extent.width = (i32::from(r.extent.width) + x - far_x) as i16;
        }
        if y > far_y {
            r.extent.height = (i32::from(r.extent.height) + y - far_y) as i16;
        }
    }

    /// C: `TFB_BBox_RegisterRect`.
    pub fn register_rect(&mut self, r: Rect) {
        self.register_point(i32::from(r.corner.x), i32::from(r.corner.y));
        self.register_point(
            i32::from(r.corner.x) + i32::from(r.extent.width) - 1,
            i32::from(r.corner.y) + i32::from(r.extent.height) - 1,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_intersect_reports_clipped_sides() {
        let mut out = Rect::default();
        let code = box_intersect(Rect::new(-2, 1, 5, 2), Rect::new(0, 0, 4, 4), &mut out);
        assert_eq!(out, Rect::new(0, 1, 3, 2));
        assert_eq!(code, LEFT);
        assert_eq!(
            box_intersect(Rect::new(9, 9, 1, 1), Rect::new(0, 0, 4, 4), &mut out),
            0
        );
        assert_eq!(
            box_union(Rect::new(0, 0, 2, 2), Rect::new(3, 1, 1, 4)),
            Rect::new(0, 0, 4, 5)
        );
    }

    #[test]
    fn bounding_box_grows_within_its_clip() {
        let mut bbox = BoundingBox::new();
        bbox.init(10, 10);
        bbox.register_rect(Rect::new(2, 3, 2, 2));
        bbox.register_point(-5, 20);
        assert!(bbox.valid);
        assert_eq!(bbox.region, Rect::new(0, 3, 4, 7));
        bbox.set_clip(Some(Rect::new(-1, 4, 20, 2)));
        assert_eq!(bbox.clip, Rect::new(0, 4, 10, 2));
    }

    #[test]
    fn clipped_lines_keep_half_pixel_rounding() {
        let mut line = BresenhamLine {
            first: Point::new(-4, 0),
            second: Point::new(8, 6),
            ..BresenhamLine::default()
        };
        let code = clip_line(Rect::new(0, 0, 5, 5), &mut line);
        assert_eq!(code & (LEFT | RIGHT | BOTTOM), LEFT | RIGHT);
        assert_eq!(
            (line.first, line.second),
            (Point::new(0, 2), Point::new(4, 4))
        );
    }
}
