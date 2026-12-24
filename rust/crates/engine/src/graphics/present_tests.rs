use super::*;
use crate::graphics::{dcq::Screen, geometry::Color};
#[cfg(feature = "debug-process")]
use crate::host::WindowToken;
use crate::host::{Layer, PresentFrame};
use std::{cell::RefCell, rc::Rc};

type Events = Rc<RefCell<Vec<&'static str>>>;
const ORIGINAL: Color = Color::rgb(31, 67, 99);
const NEXT: Color = Color::rgb(113, 151, 193);

/// Draws through the renderer whose presentation it observes.
struct ReentrantObserver(Events, Renderer);

impl PresentObserver for ReentrantObserver {
    fn suppress_present(&mut self) -> bool {
        assert!(self.1.initialized());
        self.0.borrow_mut().push("suppress");
        false
    }

    fn capture(&mut self, count: u64, _: &[PresentationSample]) -> Option<u64> {
        assert_eq!(count, 1);
        self.1.draw_on_screen(Screen::Main, |canvas| {
            assert_eq!(canvas.color_at(3, 4), ORIGINAL);
            canvas.set_pixel(3, 4, canvas.map_rgba(NEXT.r, NEXT.g, NEXT.b, NEXT.a));
        });
        let events = self.0.clone();
        self.1.callback(move || events.borrow_mut().push("queued"));
        self.0.borrow_mut().push("capture");
        Some(9)
    }

    fn presented(&mut self, renderer: &Renderer, frame: Option<PresentedFrame>) {
        assert_eq!(renderer, &self.1);
        assert!(self.1.has_display());
        let frame = frame.unwrap_or_else(|| panic!("device readback"));
        assert_eq!((frame.count, frame.generation), (1, 9));
        assert_eq!(frame.rgba, [ORIGINAL.r, ORIGINAL.g, ORIGINAL.b, 255]);
        self.0.borrow_mut().push("presented");
        self.1.flush_ex(true);
    }
}

struct ReentrantDisplay(Events);

impl Display for ReentrantDisplay {
    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        let Layer::Screen { canvas, .. } = &frame.layers[0] else {
            panic!("first layer is the main screen");
        };
        assert_eq!(canvas.color_at(3, 4), ORIGINAL);
        let generation = capture(1, &[])?;
        assert_eq!(canvas.color_at(3, 4), ORIGINAL);
        self.0.borrow_mut().push("device");
        Some(PresentedFrame {
            count: 1,
            generation,
            width: 1,
            height: 1,
            rgba: vec![ORIGINAL.r, ORIGINAL.g, ORIGINAL.b, 255],
        })
    }

    fn record(&mut self, _: PresentationSample) {}

    #[cfg(feature = "debug-process")]
    fn native_window(&mut self, _: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
        (WindowToken(0), 0, (0, 0, 0, 0))
    }

    fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn publication_callbacks_can_draw_and_append_work_without_changing_the_committed_pixels() {
    let events = Events::default();
    let renderer = Renderer::new();
    renderer.init(
        VideoMode::default(),
        Some(Presentation {
            display: Box::new(ReentrantDisplay(events.clone())),
            observer: Some(Box::new(ReentrantObserver(
                events.clone(),
                renderer.clone(),
            ))),
            marker: None,
        }),
    );
    renderer.draw_on_screen(Screen::Main, |canvas| {
        canvas.set_pixel(
            3,
            4,
            canvas.map_rgba(ORIGINAL.r, ORIGINAL.g, ORIGINAL.b, 255),
        );
    });
    renderer.swap_buffers(Redraw::Yes);
    assert_eq!(
        *events.borrow(),
        ["suppress", "capture", "device", "presented", "queued"]
    );
    assert_eq!(
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.color_at(3, 4)),
        NEXT
    );
    assert!(renderer.with(|g| g.display.as_ref().unwrap().observer.is_some()));
    drop(renderer.uninit());
}

#[test]
fn tail_sprite_handoff_uses_pre_batch_pixels_but_commits_cpu_main() {
    use crate::graphics::{canvas::Canvas, dcq::DrawCommand, geometry::DrawMode, image::Image};
    use crate::host::{SpriteStamp, TailSpriteBatch};

    const PREVIOUS: u32 = 0x1234_5600;
    const BARRIER: u32 = 0x7645_2300;
    const FINISHED: u32 = 0xabcdef00;

    #[derive(Default)]
    struct Shown {
        rasterized: Vec<u32>,
        normal: Vec<(usize, u32)>,
        tails: Vec<[u32; 3]>,
    }

    struct TailDisplay(Rc<RefCell<Shown>>);

    fn main_pixel(frame: &PresentFrame<'_>) -> u32 {
        let Layer::Screen { canvas, .. } = &frame.layers[0] else {
            panic!("first layer is the main screen");
        };
        canvas.pixel(3, 4)
    }

    impl Display for TailDisplay {
        fn accepts_sprite_batches(&self) -> bool {
            true
        }

        fn accepts_tail_sprite_batch(&self) -> bool {
            true
        }

        fn rasterize_sprite_batch(&mut self, stamps: &[SpriteStamp], _: &mut Canvas) -> bool {
            self.0
                .borrow_mut()
                .rasterized
                .extend(stamps.iter().map(|stamp| stamp.source.pixel(0, 0)));
            false
        }

        fn present(
            &mut self,
            frame: &PresentFrame<'_>,
            capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
        ) -> Option<PresentedFrame> {
            assert_eq!(capture(1, &[]), None);
            self.0
                .borrow_mut()
                .normal
                .push((frame.layers.len(), main_pixel(frame)));
            None
        }

        fn present_with_tail_sprite_batch(
            &mut self,
            frame: &PresentFrame<'_>,
            batch: &TailSpriteBatch,
            capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
        ) -> Option<PresentedFrame> {
            assert_eq!(capture(1, &[]), None);
            assert_eq!(frame.layers.len(), 1);
            let [stamp] = batch.stamps.as_slice() else {
                panic!("only the stamp after the callback belongs to the tail");
            };
            assert_eq!(stamp.origin, [3, 4]);
            self.0.borrow_mut().tails.push([
                batch.base.pixel(3, 4),
                stamp.source.pixel(0, 0),
                main_pixel(frame),
            ]);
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

    struct SilentObserver;

    impl PresentObserver for SilentObserver {
        fn suppress_present(&mut self) -> bool {
            false
        }

        fn capture(&mut self, _: u64, _: &[PresentationSample]) -> Option<u64> {
            None
        }

        fn presented(&mut self, _: &Renderer, _: Option<PresentedFrame>) {}
    }

    for (skip_swap, overlay, observed) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let shown = Rc::new(RefCell::new(Shown::default()));
        let renderer = Renderer::new();
        renderer.init(
            VideoMode::default(),
            Some(Presentation {
                display: Box::new(TailDisplay(shown.clone())),
                observer: observed.then(|| Box::new(SilentObserver) as Box<dyn PresentObserver>),
                marker: None,
            }),
        );
        if overlay {
            renderer.set_system_rect(Some(Rect::new(3, 4, 1, 1)));
        }
        let enqueue = |pixel| {
            renderer.with(|g| {
                let mut sprite = Image::true_color(1, 1, false);
                sprite.canvas_mut().set_pixel(0, 0, pixel);
                let image = g.images.insert(sprite);
                g.enqueue(DrawCommand::Image {
                    image,
                    x: 3,
                    y: 4,
                    colormap: None,
                    mode: DrawMode::REPLACE,
                    scale: 0,
                    scale_mode: 0,
                    dest: Screen::Main,
                });
            });
        };
        enqueue(PREVIOUS);
        let seen = renderer.clone();
        renderer.callback(move || {
            seen.draw_on_screen(Screen::Main, |canvas| {
                assert_eq!(canvas.pixel(3, 4), PREVIOUS);
                canvas.set_pixel(3, 4, BARRIER);
            });
        });
        enqueue(FINISHED);
        renderer.flush_ex(skip_swap);
        assert_eq!(
            renderer.draw_on_screen(Screen::Main, |canvas| canvas.pixel(3, 4)),
            FINISHED
        );
        {
            let shown = shown.borrow();
            if skip_swap || overlay || observed {
                assert_eq!(shown.rasterized, [PREVIOUS, FINISHED]);
                assert!(shown.tails.is_empty());
                if skip_swap {
                    assert!(shown.normal.is_empty());
                } else {
                    assert_eq!(shown.normal, [(1 + usize::from(overlay), FINISHED)]);
                }
            } else {
                assert_eq!(shown.rasterized, [PREVIOUS]);
                assert!(shown.normal.is_empty());
                assert_eq!(shown.tails, [[BARRIER, FINISHED, FINISHED]]);
            }
        }
        if skip_swap {
            renderer.swap_buffers(Redraw::Yes);
            let shown = shown.borrow();
            assert!(shown.tails.is_empty());
            assert_eq!(shown.normal, [(1, FINISHED)]);
        }
        drop(renderer.uninit());
    }
}
