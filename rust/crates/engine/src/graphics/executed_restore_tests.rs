use super::canvas::PixelRect;
use super::context::{ContextLease, LoadedContext};
use super::dcq::Screen;
use super::drawable::LoadedDrawable;
use super::geometry::Rect;
use super::renderer::Renderer;
use super::state::{VideoMode, SCREEN_HEIGHT, SCREEN_WIDTH};

const FULL: PixelRect = PixelRect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT);
const REGION: Rect = Rect::new(0, 0, SCREEN_WIDTH as i16, SCREEN_HEIGHT as i16);
const REPLACEMENT: u32 = 0xfe12_3400;

fn rgb(renderer: &Renderer, screen: Screen) -> Vec<u32> {
    renderer.draw_on_screen(screen, |canvas| {
        canvas
            .words()
            .iter()
            .map(|word| word & 0xffff_ff00)
            .collect()
    })
}

fn saved_picker(test: impl FnOnce(&Renderer, &ContextLease, &[u32])) {
    let renderer = Renderer::new();
    renderer.init_headless(VideoMode::default());
    let display = LoadedDrawable::display(&renderer, 0);
    let owner = LoadedContext::create(&renderer, c"executed restore");
    let context = owner.lease();
    context.set_frame(display.lease().context_frame(0));
    renderer.draw_on_screen(Screen::Main, |canvas| {
        for (i, word) in canvas.words_mut().iter_mut().enumerate() {
            *word = ((i as u32) + 1) << 8;
        }
    });
    let original = rgb(&renderer, Screen::Main);
    context.save_screen_region(REGION);
    assert_ne!(rgb(&renderer, Screen::Extra), original);
    assert!(renderer.with(|g| g.executed_copies.is_empty()));
    renderer.drain();
    assert_eq!(rgb(&renderer, Screen::Extra), original);
    assert_eq!(
        renderer.with(|g| std::mem::take(&mut g.executed_copies)),
        [(Screen::Main, Screen::Extra, FULL)],
        "full save must report the executed destination coverage"
    );
    test(&renderer, &context, &original);
    drop(context);
    drop(owner);
    drop(display);
    renderer.uninit_headless();
}

fn qualifies(renderer: &Renderer, original: &[u32], extra_before: &[u32]) -> bool {
    renderer.with(|g| g.executed_copies == [(Screen::Extra, Screen::Main, FULL)])
        && extra_before == original
        && rgb(renderer, Screen::Main) == original
}

#[test]
fn full_restore_recovers_the_original_rgb() {
    saved_picker(|renderer, context, original| {
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.words_mut().fill(REPLACEMENT));
        let extra_before = rgb(renderer, Screen::Extra);
        assert_ne!(rgb(renderer, Screen::Main), original);
        context.restore_screen_region(REGION);
        assert!(renderer.with(|g| g.executed_copies.is_empty()));
        renderer.drain();
        assert!(qualifies(renderer, original, &extra_before));
    });
}

#[test]
fn full_copy_from_mutated_extra_does_not_qualify() {
    saved_picker(|renderer, context, original| {
        renderer.draw_on_screen(Screen::Extra, |canvas| canvas.set_pixel(0, 0, REPLACEMENT));
        let extra_before = rgb(renderer, Screen::Extra);
        assert_ne!(extra_before, original);
        context.restore_screen_region(REGION);
        renderer.drain();
        assert_eq!(
            renderer.with(|g| g.executed_copies.clone()),
            [(Screen::Extra, Screen::Main, FULL)]
        );
        assert_eq!(rgb(renderer, Screen::Main), extra_before);
        assert!(!qualifies(renderer, original, &extra_before));
    });
}

#[test]
fn clipped_copy_does_not_qualify_even_if_rgb_matches() {
    saved_picker(|renderer, context, original| {
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(7, 9, REPLACEMENT));
        let extra_before = rgb(renderer, Screen::Extra);
        // Pixels outside the clip already match, so RGB equality alone would pass.
        assert_eq!(extra_before, original);
        assert_ne!(rgb(renderer, Screen::Main), original);
        context.set_clip(Rect::new(7, 9, 11, 13));
        context.restore_screen_region(REGION);
        renderer.drain();
        assert_eq!(
            renderer.with(|g| g.executed_copies.clone()),
            [(Screen::Extra, Screen::Main, PixelRect::new(7, 9, 11, 13))]
        );
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!qualifies(renderer, original, &extra_before));
    });
}

#[test]
fn hidden_then_purged_restore_does_not_qualify_even_if_rgb_matches() {
    saved_picker(|renderer, context, original| {
        let extra_before = rgb(renderer, Screen::Extra);
        // Main already matches, even if the queued restore never writes it.
        renderer.batch();
        context.restore_screen_region(REGION);
        assert_eq!(renderer.with(|g| g.queue.visible()), 0);
        renderer.drain();
        assert!(renderer.with(|g| g.executed_copies.is_empty()));
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!qualifies(renderer, original, &extra_before));
        renderer.purge();
        renderer.unbatch();
        renderer.drain();
        assert!(renderer.with(|g| g.executed_copies.is_empty()));
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!qualifies(renderer, original, &extra_before));
    });
}
