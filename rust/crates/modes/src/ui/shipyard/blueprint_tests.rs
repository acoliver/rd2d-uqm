//! Read back the colours of the flagship blueprint's modules.

use super::*;
use uqm_engine::graphics::drawable::{WANT_ALPHA, WANT_PIXMAP};

#[test]
#[serial_test::serial]
fn crew_pods_are_lighter_than_the_other_blueprint_modules() {
    if !uqm_engine::test_support::native_process::own_graphics_process(concat!(
        module_path!(),
        "::crew_pods_are_lighter_than_the_other_blueprint_modules"
    )) {
        return;
    }
    let mut game = crate::test_support::native_game();
    let display = uqm_engine::test_support::campaign_display::CampaignDisplay::install(&mut game)
        .unwrap_or_else(|error| panic!("blueprint fixture: {error}"));
    let renderer = &game.kernel.renderer;
    let context = ContextLease::require(renderer, game.kernel.status_context);
    let screen = ContextFrame::retain(renderer, game.kernel.screen);
    context.clear_clip();
    let flags = WANT_PIXMAP | WANT_ALPHA;
    let pieces = LoadedDrawable::create(renderer, flags, 8, 8, ids::NUM_MODULES + 6)
        .unwrap_or_else(|| panic!("blueprint pieces"));
    // A filled stamp colours only the opaque pixels of its frame.
    for index in 0..usize::from(ids::NUM_MODULES + 6) {
        context.set_frame(pieces.lease().context_frame(index));
        context.fill_rectangle(rgb15(0x1f, 0x1f, 0x1f), Rect::new(0, 0, 8, 8));
    }
    context.set_frame(screen.clone());
    context.set_background(BLACK);
    context.clear();
    let mut flagship = game.world.data.flagship;
    flagship
        .module_slots
        .fill(equipment::ModuleType::StorageBay as u8);
    for slot in [3, 11] {
        flagship.module_slots[slot] = equipment::ModuleType::CrewPod as u8;
    }
    let graphics = crate::starbase::graphics::Graphics::new(&game.kernel, (320, 240), &context);
    context.set_foreground(rgb15(0, 0, 0x16));
    draw_blueprint_modules(&graphics, &context, &flagship, pieces.first_frame());
    context.flush();
    for slot in 0..ids::NUM_MODULE_SLOTS {
        let pixel = screen.pixel(Point {
            x: ids::MODULE_SIDE.x + slot as i16 * ids::SHIP_PIECE_OFFSET + 4,
            y: ids::MODULE_SIDE.y + 4,
        });
        let expected = if matches!(slot, 3 | 11) {
            (82, 82, 255)
        } else {
            (0, 0, 181)
        };
        assert_eq!((pixel.r, pixel.g, pixel.b), expected, "slot {slot}");
    }
    drop((graphics, pieces, screen, context));
    display.finish(game);
}
