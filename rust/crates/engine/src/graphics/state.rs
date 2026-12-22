//! The graphics state of the game thread: screens, images, drawables,
//! contexts, fonts, colour maps, the draw command queue and the display it
//! is presented on.
//!
//! One value replaces the C globals of dcqueue.c, cmap.c, context.c,
//! drawable.c, gfx_common.c, sdl_common.c and bbox.c. A
//! [`Renderer`](super::renderer::Renderer) owns it.
use super::arena::Arena;
use super::bbox::BoundingBox;
use super::canvas::{self, Canvas, PixelRect};
use super::colormap::{ColorMap, ColorMaps};
use super::context::{ContextId, Contexts};
use super::dcq::{DrawCommand, Queue, Screen};
use super::drawable::{Drawables, FrameKind};
use super::font::{Fonts, Glyph};
use super::geometry::{DrawMode, Point, Rect};
use super::image::{self, Image, ImageRef};
use super::present::Presentation;
use super::restore_frame::{
    CopyDirection, InvocationCopy, InvocationState, RestoreFrameCandidate, RestoreInvocation,
};
use crate::host::SpriteStamp;
use std::sync::Arc;

/// `GSCALE_IDENTITY`.
pub const GSCALE_IDENTITY: i32 = 256;

/// The logical screen size the game draws at.
pub const SCREEN_WIDTH: i32 = 320;
pub const SCREEN_HEIGHT: i32 = 240;

/// `TFB_GFXFLAGS_*` bits used by the engine.
pub const GFXFLAGS_FULLSCREEN: i32 = 1;
pub const GFXFLAGS_SHOWFPS: i32 = 2;
pub const GFXFLAGS_SCANLINES: i32 = 4;

/// Video mode as configured (C: `GraphicsDriver`, `GfxFlags`,
/// `ScreenWidthActual`, `ScreenHeightActual`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoMode {
    pub driver: i32,
    pub flags: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug)]
pub(crate) struct FlushState {
    pub last_fade: i32,
    pub last_transition: i32,
    pub rendered_frames: i32,
    pub last_time: u32,
    pub fps_counter: u32,
}

#[derive(Debug)]
pub(crate) struct SwapState {
    pub last_fade: i32,
    pub last_transition: i32,
    pub system_box: Option<Rect>,
}

pub(crate) struct Graphics {
    pub images: Arena<Image>,
    pub drawables: Drawables,
    pub contexts: Contexts,
    pub fonts: Fonts,
    pub colormaps: ColorMaps,
    pub queue: Queue,
    /// Commands queued by the current step, pushed when it ends.
    pending: Vec<DrawCommand>,
    pub screens: Vec<Canvas>,
    pub(super) restore_invocation: Option<InvocationState>,
    pub(super) restore_candidate: Option<RestoreFrameCandidate>,
    pub(super) restore_armed: Option<crate::host::RestoreArmed>,
    #[cfg(test)]
    pub(super) executed_copies: Vec<(Screen, Screen, PixelRect)>,
    pub bbox: BoundingBox,
    pub scale: i32,
    pub scale_mode: i32,
    pub transition_amount: i32,
    pub transition_clip: Rect,
    pub video: VideoMode,
    pub quit_posted: bool,
    pub game_active: bool,
    pub flush: FlushState,
    pub swap: SwapState,
    pub display: Option<Presentation>,
    /// The context flashes draw with, created on first use.
    pub flash_work: Option<ContextId>,
    /// The observing run's sink, lent by its kernel.
    pub trace: crate::collections::observation::Sink,
    pub highlights: super::highlight::Scheduled,
}

impl Graphics {
    pub(super) fn new() -> Self {
        Self {
            images: Arena::new(),
            drawables: Drawables::default(),
            contexts: Contexts::default(),
            fonts: Fonts::default(),
            colormaps: ColorMaps::new(),
            queue: Queue::new(),
            pending: Vec::new(),
            screens: Vec::new(),
            restore_invocation: None,
            restore_candidate: None,
            restore_armed: None,
            #[cfg(test)]
            executed_copies: Vec::new(),
            bbox: BoundingBox::new(),
            scale: GSCALE_IDENTITY,
            scale_mode: 1,
            transition_amount: 255,
            transition_clip: Rect::default(),
            video: VideoMode::default(),
            quit_posted: false,
            game_active: true,
            flush: FlushState {
                last_fade: 255,
                last_transition: 255,
                rendered_frames: 0,
                last_time: 0,
                fps_counter: 0,
            },
            swap: SwapState {
                last_fade: 255,
                last_transition: 255,
                system_box: None,
            },
            display: None,
            flash_work: None,
            trace: crate::collections::observation::Sink::default(),
            highlights: super::highlight::Scheduled::default(),
        }
    }

    /// Queue a screen command that draws nothing (C:
    /// `TFB_EnqueueDrawCommand`).
    pub(crate) fn enqueue(&mut self, command: DrawCommand) {
        self.pending.push(command);
    }

    /// Queue a drawing command made through `context` (C:
    /// `TFB_EnqueueDrawCommand`). While the context draws onto the screen
    /// frame, a scissor change goes first when its clip differs from the
    /// last one queued.
    pub(crate) fn enqueue_drawing(&mut self, context: ContextId, command: DrawCommand) {
        let (frame, clip) = {
            let context = self.context(context);
            (context.fg_frame, context.clip)
        };
        if frame.drawable().is_some()
            && self.frame(frame).kind == FrameKind::Screen
            && clip != self.queue.scissor
        {
            self.queue.scissor = clip;
            self.pending.push(if clip.extent.width != 0 {
                DrawCommand::ScissorEnable(clip)
            } else {
                DrawCommand::ScissorDisable
            });
        }
        self.pending.push(command);
    }

    /// The screen commands queued by the current step.
    pub(super) fn take_pending(&mut self) -> Vec<DrawCommand> {
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn screen(&mut self, screen: Screen) -> &mut Canvas {
        assert!(
            !self.screens.is_empty(),
            "graphics screens are not initialized"
        );
        &mut self.screens[screen.index()]
    }

    /// C: `TFB_GetColorMap`.
    pub(crate) fn color_map(&self, index: i32) -> Arc<ColorMap> {
        self.colormaps.get(index)
    }
}

/// The logical screen size (C: `ScreenWidth`, `ScreenHeight`).
pub fn screen_dimensions() -> (i32, i32) {
    (SCREEN_WIDTH, SCREEN_HEIGHT)
}

fn register_image(
    images: &Arena<Image>,
    bbox: &mut BoundingBox,
    id: &ImageRef,
    x: i32,
    y: i32,
    scale: i32,
) {
    let image = images.get(id);
    let (origin, extent) = if scale != 0 {
        (image.last_scale_hot_spot(), image.scaled_extent())
    } else {
        (image.normal_hs, image.canvas_extent())
    };
    bbox.register_rect(Rect {
        corner: Point::new(
            (x - i32::from(origin.x)) as i16,
            (y - i32::from(origin.y)) as i16,
        ),
        extent,
    });
}

pub(super) fn snapshot_sprite(g: &mut Graphics, command: &DrawCommand) -> Option<SpriteStamp> {
    let DrawCommand::Image {
        image: id,
        x,
        y,
        colormap,
        mode,
        scale,
        scale_mode,
        dest: Screen::Main,
    } = command
    else {
        return None;
    };
    if !g.display.as_ref()?.display.accepts_sprite_batches() {
        return None;
    }
    let stamp = image::snapshot_sprite(
        &mut g.images,
        id,
        image::Placement {
            x: *x,
            y: *y,
            scale: *scale,
            scale_mode: *scale_mode,
        },
        colormap.as_deref(),
        *mode,
        &g.screens[Screen::Main.index()],
    )?;
    register_image(&g.images, &mut g.bbox, id, *x, *y, *scale);
    Some(stamp)
}

pub(super) fn rasterize_sprites(g: &mut Graphics, stamps: &[SpriteStamp]) {
    let target = &mut g.screens[Screen::Main.index()];
    if g.display
        .as_mut()
        .is_some_and(|p| p.display.rasterize_sprite_batch(stamps, target))
    {
        return;
    }
    replay_sprites(target, stamps);
}

pub(super) fn replay_sprites(target: &mut Canvas, stamps: &[SpriteStamp]) {
    for stamp in stamps {
        let [x, y] = stamp.origin;
        let mut rect = PixelRect::new(x, y, 0, 0);
        canvas::blit(&stamp.source, None, target, Some(&mut rect));
    }
}

/// For a screen copy, report the source, destination and post-blit destination rect.
/// An executed but completely clipped copy still reports an empty rect.
pub(super) fn execute_drawing(
    g: &mut Graphics,
    command: DrawCommand,
) -> Option<(Screen, Screen, PixelRect)> {
    if matches!(
        command,
        DrawCommand::Image { .. } | DrawCommand::FilledImage { .. } | DrawCommand::FontChar { .. }
    ) {
        execute_image(g, command);
        return None;
    }
    let Graphics {
        images,
        screens,
        bbox,
        restore_invocation,
        ..
    } = g;
    let NormalizedCommand { command, bound } = normalize_command(command);
    match command {
        DrawCommand::Line { .. }
        | DrawCommand::Rect { .. }
        | DrawCommand::ScissorEnable(_)
        | DrawCommand::ScissorDisable
        | DrawCommand::CopyToImage { .. }
        | DrawCommand::Copy { .. } => {
            execute_screen_draw(images, screens, bbox, restore_invocation, bound, command)
        }
        command => execute_remaining_command(images, command),
    }
}

/// Screen draws and copies, after normalization.
fn execute_screen_draw(
    images: &mut Arena<Image>,
    screens: &mut [Canvas],
    bbox: &mut BoundingBox,
    restore_invocation: &mut Option<InvocationState>,
    bound: Option<(RestoreInvocation, CopyDirection)>,
    command: DrawCommand,
) -> Option<(Screen, Screen, PixelRect)> {
    match command {
        DrawCommand::Line { .. } | DrawCommand::Rect { .. } => {
            execute_shape(screens, bbox, command);
            None
        }
        DrawCommand::ScissorEnable(rect) => {
            execute_scissor_enable(screens, bbox, rect);
            None
        }
        DrawCommand::ScissorDisable => {
            execute_scissor_disable(screens, bbox);
            None
        }
        DrawCommand::CopyToImage {
            image,
            rect,
            source,
        } => {
            execute_copy_to_image(images, screens, image, rect, source);
            None
        }
        DrawCommand::Copy { rect, source, dest } => execute_copy(
            screens,
            bbox,
            restore_invocation,
            bound,
            ScreenCopy { rect, source, dest },
        ),
        _ => unreachable!("screen draw command"),
    }
}

/// A line or rectangle draw, with the bbox registration for the main screen.
fn execute_shape(screens: &mut [Canvas], bbox: &mut BoundingBox, command: DrawCommand) {
    match command {
        DrawCommand::Line {
            points,
            color,
            mode,
            dest,
        } => execute_line(
            screens,
            bbox,
            LineDraw {
                points,
                color,
                mode,
                dest,
            },
        ),
        DrawCommand::Rect {
            rect,
            color,
            mode,
            dest,
        } => execute_rect(
            screens,
            bbox,
            RectDraw {
                rect,
                color,
                mode,
                dest,
            },
        ),
        _ => unreachable!("screen draw command"),
    }
}

/// Commands that are not screen draws or copies.
fn execute_remaining_command(
    images: &mut Arena<Image>,
    command: DrawCommand,
) -> Option<(Screen, Screen, PixelRect)> {
    match command {
        DrawCommand::SetMipmap { image, mipmap, hot } => {
            image::set_mipmap(images, &image, &mipmap, hot);
        }
        DrawCommand::ReleaseImage(image) => drop(image),
        DrawCommand::Image { .. }
        | DrawCommand::FilledImage { .. }
        | DrawCommand::FontChar { .. } => {
            unreachable!("executed by execute_image")
        }
        DrawCommand::InvocationCopy(_) => unreachable!("normalized before execution"),
        DrawCommand::ReinitVideo(_) | DrawCommand::Callback(_) => {
            unreachable!("executed outside the graphics state")
        }
        _ => unreachable!("screen draw command"),
    }
    None
}

/// A draw command with an invocation-bound copy turned into its plain `Copy`,
/// plus the binding that observes its execution.
struct NormalizedCommand {
    command: DrawCommand,
    bound: Option<(RestoreInvocation, CopyDirection)>,
}

fn normalize_command(command: DrawCommand) -> NormalizedCommand {
    match command {
        DrawCommand::InvocationCopy(InvocationCopy {
            rect,
            id,
            direction,
        }) => {
            let (source, dest) = match direction {
                CopyDirection::Save => (Screen::Main, Screen::Extra),
                CopyDirection::Restore => (Screen::Extra, Screen::Main),
            };
            NormalizedCommand {
                command: DrawCommand::Copy { rect, source, dest },
                bound: Some((id, direction)),
            }
        }
        command => NormalizedCommand {
            command,
            bound: None,
        },
    }
}

/// A `Line` draw command, without the queue tag.
struct LineDraw {
    points: [i32; 4],
    color: Color,
    mode: DrawMode,
    dest: Screen,
}

fn execute_line(screens: &mut [Canvas], bbox: &mut BoundingBox, line: LineDraw) {
    let LineDraw {
        points,
        color,
        mode,
        dest,
    } = line;
    if dest == Screen::Main {
        bbox.register_point(points[0], points[1]);
        bbox.register_point(points[2], points[3]);
    }
    image::draw_line(&mut screens[dest.index()], points, color, mode);
}

/// A `Rect` draw command, without the queue tag.
struct RectDraw {
    rect: Rect,
    color: Color,
    mode: DrawMode,
    dest: Screen,
}

fn execute_rect(screens: &mut [Canvas], bbox: &mut BoundingBox, rect: RectDraw) {
    let RectDraw {
        rect,
        color,
        mode,
        dest,
    } = rect;
    if dest == Screen::Main {
        bbox.register_rect(rect);
    }
    image::draw_rect(&mut screens[dest.index()], rect, color, mode);
}

fn execute_copy_to_image(
    images: &mut Arena<Image>,
    screens: &mut [Canvas],
    image: ImageRef,
    rect: Rect,
    source: Screen,
) {
    image::copy_screen_into(images, &image, &screens[source.index()], rect);
}

/// A plain screen copy: the rect and its source and destination screens.
struct ScreenCopy {
    rect: Rect,
    source: Screen,
    dest: Screen,
}

fn execute_copy(
    screens: &mut [Canvas],
    bbox: &mut BoundingBox,
    restore_invocation: &mut Option<InvocationState>,
    bound: Option<(RestoreInvocation, CopyDirection)>,
    copy: ScreenCopy,
) -> Option<(Screen, Screen, PixelRect)> {
    let ScreenCopy { rect, source, dest } = copy;
    if dest == Screen::Main {
        bbox.register_rect(rect);
    }
    let (from, to) = pair(screens, source, dest);
    let coverage = image::copy_rect(from, rect, to, rect.corner);
    if let (Some((id, direction)), Some(invocation)) = (bound, restore_invocation.as_mut()) {
        invocation.observe_copy(id, direction, coverage, from, to);
    }
    Some((source, dest, coverage))
}

fn execute_scissor_enable(screens: &mut [Canvas], bbox: &mut BoundingBox, rect: Rect) {
    screens[Screen::Main.index()].set_clip_rect(Some(pixel_rect(rect)));
    bbox.set_clip(Some(rect));
}

fn execute_scissor_disable(screens: &mut [Canvas], bbox: &mut BoundingBox) {
    screens[Screen::Main.index()].set_clip_rect(None);
    bbox.set_clip(None);
}

/// A queued glyph, marking its box on the main screen.
fn draw_glyph(
    images: &mut Arena<Image>,
    screens: &mut [Canvas],
    bbox: &mut BoundingBox,
    (glyph, backing): (Glyph, ImageRef),
    (x, y): (i32, i32),
    mode: DrawMode,
    dest: Screen,
) {
    image::draw_font_char(
        images,
        &glyph,
        &backing,
        x,
        y,
        mode,
        &mut screens[dest.index()],
    );
    if dest == Screen::Main {
        bbox.register_rect(Rect {
            corner: Point::new(
                (x - i32::from(glyph.hot_spot.x)) as i16,
                (y - i32::from(glyph.hot_spot.y)) as i16,
            ),
            extent: glyph.extent,
        });
    }
}

/// Image, filled-image and glyph commands, which mark the main screen's
/// changed area by what they drew.
fn execute_image(g: &mut Graphics, command: DrawCommand) {
    let Graphics {
        images,
        screens,
        bbox,
        ..
    } = g;
    match command {
        DrawCommand::Image {
            image: id,
            x,
            y,
            colormap,
            mode,
            scale,
            scale_mode,
            dest,
        } => {
            image::draw(
                images,
                &id,
                image::Placement {
                    x,
                    y,
                    scale,
                    scale_mode,
                },
                colormap,
                mode,
                &mut screens[dest.index()],
            );
            if dest == Screen::Main {
                register_image(images, bbox, &id, x, y, scale);
            }
        }
        DrawCommand::FilledImage {
            image: id,
            x,
            y,
            color,
            mode,
            scale,
            scale_mode,
            dest,
        } => {
            image::draw_filled(
                images,
                &id,
                image::Placement {
                    x,
                    y,
                    scale,
                    scale_mode,
                },
                color,
                mode,
                &mut screens[dest.index()],
            );
            if dest == Screen::Main {
                register_image(images, bbox, &id, x, y, scale);
            }
        }
        DrawCommand::FontChar {
            glyph,
            backing,
            x,
            y,
            mode,
            dest,
        } => draw_glyph(images, screens, bbox, (glyph, backing), (x, y), mode, dest),
        _ => unreachable!("not an image command"),
    }
}

fn pair(screens: &mut [Canvas], a: Screen, b: Screen) -> (&Canvas, &mut Canvas) {
    assert_ne!(a, b, "screen copied onto itself");
    let (a, b) = (a.index(), b.index());
    if a < b {
        let (low, high) = screens.split_at_mut(b);
        (&low[a], &mut high[0])
    } else {
        let (low, high) = screens.split_at_mut(a);
        (&high[0], &mut low[b])
    }
}

pub(crate) fn pixel_rect(rect: Rect) -> super::canvas::PixelRect {
    super::canvas::PixelRect::new(
        i32::from(rect.corner.x),
        i32::from(rect.corner.y),
        i32::from(rect.extent.width),
        i32::from(rect.extent.height),
    )
}

#[cfg(test)]
mod thread_tests {
    use super::super::{context::LoadedContext, drawable::LoadedDrawable, renderer::Renderer};

    #[test]
    fn sprite_batches_preserve_palettes_clips_and_cpu_barriers() {
        use super::*;
        use crate::graphics::canvas::PixelFormat;
        use crate::graphics::geometry::Color;
        use crate::graphics::presentation_diagnostics::PresentationSample;
        use crate::graphics::presented_frame::PresentedFrame;
        #[cfg(feature = "debug-process")]
        use crate::host::WindowToken;
        use crate::host::{Display, PresentFrame};
        use std::{cell::RefCell, rc::Rc};

        type Batches = Rc<RefCell<Vec<(PixelRect, Vec<Color>)>>>;
        struct DecliningDisplay(Batches);
        impl Display for DecliningDisplay {
            fn accepts_sprite_batches(&self) -> bool {
                true
            }

            fn rasterize_sprite_batch(&mut self, stamps: &[SpriteStamp], dst: &mut Canvas) -> bool {
                let colors = stamps
                    .iter()
                    .map(|s| s.source.palette().unwrap()[1])
                    .collect();
                self.0.borrow_mut().push((dst.clip_rect(), colors));
                false
            }

            fn present(
                &mut self,
                _: &PresentFrame<'_>,
                _: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
            ) -> Option<PresentedFrame> {
                None
            }

            fn record(&mut self, _: PresentationSample) {}

            #[cfg(feature = "debug-process")]
            fn native_window(&mut self, _: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
                unreachable!()
            }

            fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
                unreachable!()
            }
        }

        const CALLBACK_PIXEL: u32 = 0x1756_8900;
        let batches: Batches = Default::default();
        let run = |display| {
            let renderer = Renderer::new();
            renderer.init(VideoMode::default(), display);
            let red = Color::rgb(255, 0, 0);
            let blue = Color::rgb(0, 0, 255);
            let green = Color::rgb(0, 255, 0);
            let tail = renderer.with(|g| {
                let mut canvas = Canvas::new(PixelFormat::Indexed, 3, 1);
                canvas.indexes_mut().copy_from_slice(&[1, 0, 1]);
                canvas.set_color_key(Some(0));
                let image = g.images.insert(Image::new(canvas));
                let draw = |x, scale, colormap| DrawCommand::Image {
                    image: image.clone(),
                    x,
                    y: 1,
                    colormap,
                    mode: DrawMode::REPLACE,
                    scale,
                    scale_mode: 0,
                    dest: Screen::Main,
                };
                let map = |version, color| {
                    Arc::new(ColorMap {
                        index: 0,
                        version,
                        palette: [color; 256],
                    })
                };
                let rect = Rect::new(1, 1, 3, 1);
                g.enqueue(DrawCommand::ScissorEnable(rect));
                g.enqueue(draw(0, 0, Some(map(1, red))));
                g.enqueue(draw(1, GSCALE_IDENTITY, Some(map(2, blue))));
                g.enqueue(DrawCommand::Copy {
                    rect,
                    source: Screen::Main,
                    dest: Screen::Extra,
                });
                g.enqueue(DrawCommand::ScissorDisable);
                g.enqueue(draw(0, 0, Some(map(3, red))));
                draw(1, 0, Some(map(4, green)))
            });
            let seen = renderer.clone();
            renderer.callback(move || {
                assert_eq!(
                    seen.draw_on_screen(Screen::Extra, |c| [
                        c.pixel(1, 1),
                        c.pixel(2, 1),
                        c.pixel(3, 1)
                    ]),
                    [0x0000_ff00, 0xff00_0000, 0x0000_ff00]
                );
                seen.draw_on_screen(Screen::Main, |c| {
                    assert_eq!(
                        [c.pixel(0, 1), c.pixel(1, 1), c.pixel(2, 1), c.pixel(3, 1)],
                        [0xff00_0000, 0x0000_ff00, 0xff00_0000, 0x0000_ff00]
                    );
                    c.set_pixel(2, 1, CALLBACK_PIXEL);
                });
            });
            renderer.with(|g| g.enqueue(tail));
            renderer.flush_ex(false);
            assert_eq!(
                renderer.draw_on_screen(Screen::Main, |c| [
                    c.pixel(0, 1),
                    c.pixel(1, 1),
                    c.pixel(2, 1),
                    c.pixel(3, 1)
                ]),
                [0xff00_0000, 0x00ff_0000, CALLBACK_PIXEL, 0x00ff_0000]
            );
            assert_eq!(
                renderer.draw_on_screen(Screen::Extra, |c| [
                    c.pixel(1, 1),
                    c.pixel(2, 1),
                    c.pixel(3, 1)
                ]),
                [0x0000_ff00, 0xff00_0000, 0x0000_ff00]
            );
            let pixels = renderer.draw_on_screen(Screen::Main, |c| c.words().to_vec());
            renderer.uninit();
            pixels
        };
        let software = run(None);
        let declined = run(Some(Presentation {
            display: Box::new(DecliningDisplay(batches.clone())),
            observer: None,
            marker: None,
        }));
        assert_eq!(software, declined);
        assert_eq!(
            *batches.borrow(),
            [
                (
                    PixelRect::new(1, 1, 3, 1),
                    vec![Color::rgb(255, 0, 0), Color::rgb(0, 0, 255)]
                ),
                (
                    PixelRect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT),
                    vec![Color::rgb(255, 0, 0)]
                ),
                (
                    PixelRect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT),
                    vec![Color::rgb(0, 255, 0)]
                ),
            ]
        );
    }

    #[test]
    fn command_owns_live_image_pixels_until_drain_or_hidden_purge() {
        use super::*;
        for discard in [false, true] {
            let renderer = Renderer::new();
            renderer.init_headless(VideoMode::default());
            let before = renderer.with(|g| g.images.len());
            let image = renderer.with(|g| g.images.insert(Image::true_color(1, 1, false)));
            let weak = image.downgrade();
            renderer.batch();
            renderer.with(|g| {
                g.enqueue(DrawCommand::Image {
                    image: image.clone(),
                    x: 2,
                    y: 3,
                    colormap: None,
                    mode: DrawMode::REPLACE,
                    scale: 0,
                    scale_mode: 1,
                    dest: Screen::Main,
                })
            });
            renderer.with(|g| {
                g.images
                    .get_mut(&image)
                    .canvas_mut()
                    .set_pixel(0, 0, 0x1f43_6300)
            });
            drop(image);
            assert!(weak.upgrade().is_some());
            if discard {
                renderer.purge();
            } else {
                renderer.reset_batch();
                renderer.flush_ex(true);
            }
            assert!(weak.upgrade().is_none());
            assert_eq!(renderer.with(|g| g.images.len()), before);
            assert_eq!(
                renderer.draw_on_screen(Screen::Main, |canvas| canvas.pixel(2, 3)),
                if discard { 0 } else { 0x1f43_6300 }
            );
            renderer.uninit_headless();
        }
    }

    #[test]
    fn purge_drops_callback_leases_without_holding_the_renderer_borrow() {
        use super::*;
        use crate::graphics::context::ContextLease;

        let renderer = Renderer::new();
        renderer.init_headless(VideoMode::default());
        let before = renderer.with(|g| g.images.len());
        let owner = LoadedContext::create(&renderer, c"purged callback");
        let context = owner.context();
        let lease = owner.lease();
        let drawable = LoadedDrawable::create(&renderer, 0, 2, 2, 1)
            .unwrap_or_else(|| panic!("drawable fixture allocation"));
        lease.set_frame(drawable.lease().context_frame(0));
        renderer.batch();
        renderer.callback(move || drop(lease));
        drop(owner);
        drop(drawable);
        assert_eq!(renderer.with(|g| g.images.len()), before + 1);
        renderer.purge();
        assert_eq!(renderer.with(|g| g.images.len()), before);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ContextLease::retain(&renderer, context)
        }))
        .is_err());
        renderer.reset_batch();
        renderer.uninit_headless();
    }

    #[test]
    fn shutdown_discards_hidden_work_before_releasing_the_screens() {
        use super::*;
        use std::{cell::Cell, rc::Rc};

        let renderer = Renderer::new();
        renderer.init_headless(VideoMode::default());
        let called = Rc::new(Cell::new(false));
        let retained = Rc::new(());
        let storage = Rc::downgrade(&retained);
        let call = called.clone();
        renderer.batch();
        renderer.callback(move || {
            call.set(true);
            drop(retained);
        });
        assert!(storage.upgrade().is_some());
        renderer.uninit_headless();
        assert!(storage.upgrade().is_none());
        assert!(!called.get());
        renderer.init_headless(VideoMode::default());
        renderer.flush_ex(true);
        assert!(!called.get());
        renderer.uninit_headless();
    }

    /// #891: each thread draws with its own renderer, so threads allocate
    /// and release without racing each other's registries.
    #[test]
    fn parallel_threads_allocate_and_release_independently() {
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                std::thread::spawn(move || {
                    let renderer = Renderer::new();
                    for _ in 0..50 {
                        let context = LoadedContext::create(&renderer, c"parallel fixture");
                        let drawable = LoadedDrawable::create(&renderer, 0, 4, 4, 2)
                            .unwrap_or_else(|| panic!("worker {worker} drawable"));
                        let lease = drawable.lease();
                        drop(drawable);
                        assert!(lease.frame(1).is_some(), "a lease outlives the owner");
                        drop(lease);
                        drop(context);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap_or_else(|_| panic!("worker"));
        }
    }
}
