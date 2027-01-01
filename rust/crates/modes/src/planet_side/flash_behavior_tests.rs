use super::super::session::{DamageFlash, PlanetSideSession};
use super::next_damage_flash;

#[test]
fn flash_snapshot_values_cover_six_frames_then_clear() {
    let mut session = PlanetSideSession::new(
        super::super::simulation::LanderState::new(
            super::super::model::SurfacePoint::default(),
            0,
            super::super::model::CrewCount::new(12),
            Default::default(),
        ),
        super::super::cargo::MineralCargo::new(100, 0, false),
    );
    session.damage_flash = Some(DamageFlash {
        remaining_frames: 6,
        shielded: false,
    });
    let values: Vec<_> = (0..6)
        .map(|_| next_damage_flash(&mut session).unwrap().remaining_frames)
        .collect();
    assert_eq!(values, [5, 4, 3, 2, 1, 0]);
    assert_eq!(next_damage_flash(&mut session), None);
    assert_eq!(session.damage_flash, None);
}

#[test]
fn shielded_flash_retains_its_kind_and_a_new_hit_restarts_the_count() {
    let mut session = PlanetSideSession::new(
        super::super::simulation::LanderState::new(
            super::super::model::SurfacePoint::default(),
            0,
            super::super::model::CrewCount::new(12),
            Default::default(),
        ),
        super::super::cargo::MineralCargo::new(100, 0, false),
    );
    session.damage_flash = Some(DamageFlash {
        remaining_frames: 2,
        shielded: true,
    });
    assert_eq!(
        next_damage_flash(&mut session),
        Some(DamageFlash {
            remaining_frames: 1,
            shielded: true,
        })
    );
    session.damage_flash = Some(DamageFlash {
        remaining_frames: 6,
        shielded: true,
    });
    assert_eq!(
        next_damage_flash(&mut session),
        Some(DamageFlash {
            remaining_frames: 5,
            shielded: true,
        })
    );
}
