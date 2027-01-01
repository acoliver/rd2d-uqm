use super::super::entities::{SurfaceEntity, SurfaceEntityKind, SurfaceHazard, SurfaceWorld};
use super::super::geometry::CollisionMask;
use super::super::model::SurfacePoint;
use super::super::world::{
    self, MaskLookup, WorldRandom, WorldStepInputs, WORLD_HEIGHT, WORLD_WIDTH,
};
use std::collections::VecDeque;

struct Random(VecDeque<u32>);

impl WorldRandom for Random {
    fn next(&mut self) -> u32 {
        self.0.pop_front().unwrap_or_default()
    }
}

struct Masks;

impl MaskLookup for Masks {
    fn mask(&self, _: super::super::entities::SurfaceEntityId) -> Option<&CollisionMask> {
        None
    }
}

fn lava(position: SurfacePoint, facing: u8, life: u16) -> SurfaceEntity {
    SurfaceEntity {
        kind: SurfaceEntityKind::Hazard(SurfaceHazard::Lava { facing, steps: 0 }),
        position,
        finite_life: Some(life),
    }
}

fn step(world: &mut SurfaceWorld, random: &mut Random) -> world::WorldStepEffects {
    world::step_world(
        world,
        WorldStepInputs {
            lander_position: SurfacePoint::default(),
            shot_masks: &Masks,
            creature_masks: &Masks,
            random,
        },
    )
}

#[test]
fn lightning_strikes_hit_once_and_harmless_strikes_draw_nothing() {
    let lander = SurfacePoint::default();
    let mut surface = SurfaceWorld::new();
    let first = surface.insert(SurfaceEntity {
        kind: SurfaceEntityKind::Hazard(SurfaceHazard::Lightning { harmful: true }),
        position: SurfacePoint { x: 80, y: 90 },
        finite_life: Some(20),
    });
    surface.insert(SurfaceEntity {
        kind: SurfaceEntityKind::Hazard(SurfaceHazard::Lightning { harmful: true }),
        position: SurfacePoint { x: 40, y: 50 },
        finite_life: Some(20),
    });
    surface.insert(SurfaceEntity {
        kind: SurfaceEntityKind::Hazard(SurfaceHazard::Lightning { harmful: false }),
        position: SurfacePoint { x: 10, y: 11 },
        finite_life: Some(20),
    });
    let mut random = Random([9, 9].into());
    let effects = step(&mut surface, &mut random);
    assert!(effects.lightning_hit);
    assert_eq!(surface.get(first).unwrap().position, lander);
    assert_eq!(random.0.len(), 0);
}

#[test]
fn lava_spreads_only_once_at_fifth_step_with_c_draw_order_and_parent_heading() {
    let mut surface = SurfaceWorld::new();
    let parent = surface.insert(lava(
        SurfacePoint {
            x: WORLD_WIDTH - 1,
            y: 20,
        },
        8,
        20,
    ));
    let mut random = Random([0, 0x1234, 0x5678, 2].into());
    let mut effects = Default::default();
    for _ in 0..5 {
        effects = step(&mut surface, &mut random);
    }
    assert_eq!(effects.spawns.len(), 1);
    let child = &effects.spawns[0];
    let angle = crate::battle::battle_types::facing_to_angle(8);
    assert_eq!(
        child.position,
        SurfacePoint {
            x: (WORLD_WIDTH - 1 + crate::battle::battle_types::cosine(angle, 4))
                .rem_euclid(WORLD_WIDTH),
            y: (20 + crate::battle::battle_types::sine(angle, 4)).clamp(0, WORLD_HEIGHT - 1),
        }
    );
    assert_eq!(
        child.hazard,
        SurfaceHazard::Lava {
            facing: 9,
            steps: 0
        }
    );
    assert_eq!(child.life_span, Some(20));
    assert_eq!(child.cue, None);
    for _ in 0..7 {
        effects = step(&mut surface, &mut random);
        assert!(effects.spawns.is_empty());
    }
    assert_eq!(random.0.len(), 0);
    assert!(surface.get(parent).is_some());
}

#[test]
fn lava_does_not_spread_on_ninety_and_clamps_vertical_edges() {
    let mut surface = SurfaceWorld::new();
    let parent = surface.insert(lava(
        SurfacePoint {
            x: 0,
            y: WORLD_HEIGHT - 1,
        },
        0,
        20,
    ));
    let mut random = Random([90].into());
    let mut effects = Default::default();
    for _ in 0..5 {
        effects = step(&mut surface, &mut random);
    }
    assert!(effects.spawns.is_empty());
    assert_eq!(random.0.len(), 0);
    assert!(surface.get(parent).is_some());

    let mut top = SurfaceWorld::new();
    top.insert(lava(SurfacePoint { x: 0, y: 0 }, 32, 20));
    let mut random = Random([0, 0, 0, 0].into());
    for _ in 0..5 {
        effects = step(&mut top, &mut random);
    }
    assert_eq!(effects.spawns[0].position.y, 0);
    assert!(effects.spawns[0].position.x < WORLD_WIDTH);
}
