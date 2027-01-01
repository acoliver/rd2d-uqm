use super::*;
use crate::planet_side::cargo::MineralCargo;
use crate::planet_side::model::{CrewCount, LanderUpgrades, SurfacePoint};
use crate::planet_side::resources::{LanderGraphic, PlanetSideAssets};
use crate::planet_side::session::{DamageFlash, PlanetSideSession, SessionPhase};
use crate::planet_side::simulation::LanderState;
use uqm_engine::graphics::context::LoadedContext;
use uqm_engine::graphics::drawable::ContextFrame;
use uqm_engine::graphics::geometry::Color;
use uqm_engine::test_support::native_probe::{self, DrawQueue};

fn render(snapshot: &RenderSnapshot) -> (Vec<Color>, Color) {
    let mut game = crate::test_support::native_game();
    let renderer = game.kernel.renderer.clone();
    let queue = DrawQueue::init(&renderer);
    let target = uqm_engine::graphics::surface::CapturedSurface::pixmap(&renderer, 320, 240, 1);
    let content_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sc2/content")
        .canonicalize()
        .unwrap();
    let mount = uqm_engine::test_support::native_session::ContentMount::new(&content_root);
    game.kernel.admit_content(mount.load_index("uqm.rmp"));
    let palette = uqm_engine::strings::sresins::load_binary_entry(
        &game.kernel.content(),
        c"colortable.main",
        0,
    )
    .unwrap();
    native_probe::set_color_map(&renderer, &palette);
    let resources = uqm_engine::kernel::lander_resources::LanderResources::load(
        &renderer,
        &game.kernel.content(),
    )
    .unwrap();
    let assets = PlanetSideAssets::retain(&resources);
    let lander = assets.graphic(LanderGraphic::Lander).wrapped_frame(0);
    // Stamps use the frame's colour map, not the palette stored in its image.
    let probe = native_probe::probe_frame(&renderer, lander.frame());
    let colors = native_probe::color_map_palette(&renderer, probe.colormap_index);
    let lander_pixel = (0..i32::from(probe.bounds.height))
        .flat_map(|y| {
            let width = i32::from(probe.bounds.width);
            native_probe::frame_index_row(&renderer, lander.frame(), y, width)
        })
        .find(|index| Some(u32::from(*index)) != probe.key)
        .map(|index| colors[usize::from(index)])
        .expect("lander frame has an opaque pixel");
    let context_owner = LoadedContext::create(&renderer, c"lander flash test");
    let context = context_owner.lease();
    context.set_frame(ContextFrame::retain(&renderer, target.first_frame()));
    context.clear();
    draw_lander(&context, &assets, snapshot);
    context.flush();
    let pixels = native_probe::read_pixels(&renderer, target.first_frame(), 320, 240).unwrap();
    drop((context, context_owner, resources, assets, mount, target));
    drop(queue);
    (pixels, lander_pixel)
}

fn snapshot(flash: Option<DamageFlash>) -> RenderSnapshot {
    let session = PlanetSideSession::new(
        LanderState::new(
            SurfacePoint::default(),
            0,
            CrewCount::new(12),
            LanderUpgrades::default(),
        ),
        MineralCargo::new(100, 0, false),
    );
    RenderSnapshot {
        phase: SessionPhase::Active,
        lander: session.lander,
        mineral_level: 0,
        biological_level: 0,
        animation_frame: 0,
        lifecycle_offset: 0,
        damage_flash: flash,
    }
}

#[test]
#[serial_test::serial]
fn unshielded_flash_pixel_uses_damage_color_and_zero_is_white() {
    let (colored, _) = render(&snapshot(Some(DamageFlash {
        remaining_frames: 5,
        shielded: false,
    })));
    let (white, _) = render(&snapshot(Some(DamageFlash {
        remaining_frames: 0,
        shielded: false,
    })));
    assert!(colored.iter().any(|pixel| *pixel == damage_color(5)));
    assert!(white.iter().any(|pixel| *pixel == damage_color(0)));
}

#[test]
#[serial_test::serial]
fn no_flash_draws_lander_pixels() {
    let (pixels, lander_pixel) = render(&snapshot(None));
    assert_ne!(lander_pixel, Color::rgba(0, 0, 0, 255));
    assert!(pixels.contains(&lander_pixel));
}

#[test]
#[serial_test::serial]
fn shielded_flash_at_zero_draws_normal_lander_pixels() {
    assert_eq!(
        render(&snapshot(Some(DamageFlash {
            remaining_frames: 0,
            shielded: true,
        }))),
        render(&snapshot(None)),
    );
}
