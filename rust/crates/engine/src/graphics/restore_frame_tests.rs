use super::context::{ContextLease, LoadedContext};
use super::dcq::Screen;
use super::drawable::LoadedDrawable;
use super::geometry::Rect;
use super::renderer::Renderer;
use super::restore_frame::RestoreInvocation;
use super::state::{VideoMode, SCREEN_HEIGHT, SCREEN_WIDTH};

pub(super) const FULL: Rect = Rect::new(0, 0, SCREEN_WIDTH as i16, SCREEN_HEIGHT as i16);
pub(super) const REPLACEMENT: u32 = 0xfe12_3400;

fn rgb(renderer: &Renderer, screen: Screen) -> Vec<u32> {
    renderer.draw_on_screen(screen, |canvas| {
        canvas
            .words()
            .iter()
            .map(|word| word & 0xffff_ff00)
            .collect()
    })
}

fn paint_picker(renderer: &Renderer, offset: u32) {
    renderer.draw_on_screen(Screen::Main, |canvas| {
        for (i, word) in canvas.words_mut().iter_mut().enumerate() {
            *word = (i as u32 + offset) << 8;
        }
    });
}

pub(super) fn fixture(renderer: &Renderer, test: impl FnOnce(&Renderer, &ContextLease)) {
    let drawable = LoadedDrawable::display(renderer, 0);
    let context = LoadedContext::create(renderer, c"restore frame");
    let lease = context.lease();
    lease.set_frame(drawable.lease().context_frame(0));
    paint_picker(renderer, 1);
    test(renderer, &lease);
}

fn headless(test: impl FnOnce(&Renderer, &ContextLease)) {
    let renderer = Renderer::new();
    renderer.init_headless(VideoMode::default());
    fixture(&renderer, test);
    renderer.uninit_headless();
}

pub(super) fn save(renderer: &Renderer, context: &ContextLease) -> (RestoreInvocation, Vec<u32>) {
    let id = renderer.begin_restore_invocation();
    let original = rgb(renderer, Screen::Main);
    context.save_screen_region_for(FULL, id);
    renderer.drain();
    assert_eq!(rgb(renderer, Screen::Extra), original);
    (id, original)
}

#[test]
fn binds_both_executed_copies_and_saves_rgb_at_execution_not_enqueue() {
    headless(|renderer, context| {
        let id = renderer.begin_restore_invocation();
        let enqueued = rgb(renderer, Screen::Main);
        context.save_screen_region_for(FULL, id);
        assert_ne!(rgb(renderer, Screen::Extra), enqueued);
        paint_picker(renderer, 0x12_3456);
        let original = rgb(renderer, Screen::Main);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Extra), original);
        assert_ne!(original, enqueued);
        paint_picker(renderer, 1);
        context.restore_screen_region_for(FULL, id);
        assert!(!renderer.restore_executed(id));
        assert_eq!(rgb(renderer, Screen::Main), enqueued);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(renderer.restore_executed(id));
    });
}

#[test]
fn rejects_wrong_renderer_and_untagged_restores_even_when_rgb_matches() {
    headless(|renderer, context| {
        let (id, original) = save(renderer, context);
        let other = Renderer::new();
        other.init_headless(VideoMode::default());
        let wrong = other.begin_restore_invocation();
        context.restore_screen_region_for(FULL, wrong);
        context.restore_screen_region(FULL);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!renderer.restore_executed(wrong));
        assert!(!renderer.restore_executed(id));
        context.restore_screen_region_for(FULL, id);
        renderer.drain();
        assert!(renderer.restore_executed(id));
        other.uninit_headless();
    });
}

#[test]
fn rejects_stale_queued_save_and_restore_after_supersession() {
    headless(|renderer, context| {
        let stale = renderer.begin_restore_invocation();
        context.save_screen_region_for(FULL, stale);
        context.restore_screen_region_for(FULL, stale);
        let current = renderer.begin_restore_invocation();
        context.restore_screen_region_for(FULL, current);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Main), rgb(renderer, Screen::Extra));
        assert!(!renderer.restore_executed(stale));
        assert!(!renderer.restore_executed(current));

        let (next, _) = save(renderer, context);
        context.restore_screen_region_for(FULL, next);
        renderer.drain();
        assert!(renderer.restore_executed(next));
        let _ = renderer.begin_restore_invocation();
        assert!(!renderer.restore_executed(next));
    });
}

#[test]
fn rejects_partial_tagged_save_even_when_extra_already_matches() {
    headless(|renderer, context| {
        let original = rgb(renderer, Screen::Main);
        context.save_screen_region(FULL);
        let id = renderer.begin_restore_invocation();
        context.save_screen_region_for(Rect::new(0, 0, 13, 19), id);
        context.restore_screen_region_for(FULL, id);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Extra), original);
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!renderer.restore_executed(id));
    });
}

#[test]
fn rejects_modified_extra_even_when_changed_after_restore_was_queued() {
    headless(|renderer, context| {
        let (id, original) = save(renderer, context);
        context.restore_screen_region_for(FULL, id);
        renderer.draw_on_screen(Screen::Extra, |canvas| canvas.set_pixel(0, 0, REPLACEMENT));
        renderer.drain();
        assert_ne!(rgb(renderer, Screen::Main), original);
        assert_eq!(rgb(renderer, Screen::Main), rgb(renderer, Screen::Extra));
        assert!(!renderer.restore_executed(id));
    });
}

#[test]
fn rejects_clipped_restore_with_exact_main_rgb() {
    headless(|renderer, context| {
        let (id, original) = save(renderer, context);
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(7, 9, REPLACEMENT));
        context.set_clip(Rect::new(7, 9, 11, 13));
        context.restore_screen_region_for(FULL, id);
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!renderer.restore_executed(id));
    });
}

#[test]
fn rejects_hidden_then_purged_restore_with_exact_main_rgb() {
    headless(|renderer, context| {
        let (id, original) = save(renderer, context);
        renderer.batch();
        context.restore_screen_region_for(FULL, id);
        renderer.drain();
        assert!(!renderer.restore_executed(id));
        renderer.purge();
        renderer.unbatch();
        renderer.drain();
        assert_eq!(rgb(renderer, Screen::Main), original);
        assert!(!renderer.restore_executed(id));
    });
}
