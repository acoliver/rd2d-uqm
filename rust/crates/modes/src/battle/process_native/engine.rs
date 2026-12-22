use super::invoke_element::invoke_element;
use super::*;
use uqm_engine::battle::{Cx, ElementId, QueueContext};
use uqm_engine::graphics::context::ContextLease;

fn damage(cx: &mut Cx<'_>, id: ElementId) {
    let amount = cx.element(id).hits as i16;
    cx.damage(id, amount);
}

fn preprocess(cx: &mut Cx<'_>, e: ElementId) {
    if cx.elements()[e].state.life == 0 {
        if cx.elements()[e].parent != uqm_engine::battle::Parent::None {
            cx.untarget(e);
        }
        cx.element_mut(e).flags |= DISAPPEARING as u16;
        if let Some(death) = cx.elements()[e].state.death {
            invoke_element(cx, death, e);
        }
    }
    let mut flags = cx.elements()[e].state.flags;
    if flags & DISAPPEARING as u16 == 0 {
        if flags & APPEARING as u16 != 0 {
            cx.copy_current_to_next(e);
            if colliding(cx.element(e).flags) {
                cx.init_intersect_start(e);
                cx.init_intersect_end(e);
                cx.refresh_intersect_frame(e);
            }
            if flags & PLAYER_SHIP as u16 != 0 {
                flags &= !(APPEARING as u16);
            }
        }
        if let Some(pre) = cx.elements()[e].state.pre {
            if flags & APPEARING as u16 == 0 {
                invoke_element(cx, pre, e);
                flags = cx.elements()[e].state.flags;
                if flags & CHANGING as u16 != 0 && colliding(cx.element(e).flags) {
                    cx.refresh_intersect_frame(e);
                }
            }
        }
        if flags & IGNORE_VELOCITY as u16 == 0 {
            let (velocity_x, velocity_y) = (cx.element_mut(e).velocity).get_next_components(1);
            let (dx, dy) = (velocity_x as i16, velocity_y as i16);
            if dx != 0 || dy != 0 {
                flags |= CHANGING as u16;
                cx.element_mut(e).next.location.x =
                    cx.elements()[e].state.next.location.x.wrapping_add(dx);
                cx.element_mut(e).next.location.y =
                    cx.elements()[e].state.next.location.y.wrapping_add(dy);
            }
        }
        if colliding(cx.element(e).flags) {
            cx.init_intersect_end(e);
        }
        if flags & FINITE_LIFE as u16 != 0 {
            cx.element_mut(e).life = cx.elements()[e].state.life.wrapping_sub(1);
        }
    }
    cx.element_mut(e).flags = (flags & !((POST_PROCESS | COLLISION) as u16)) | PRE_PROCESS as u16;
}
fn collide_native(cx: &mut Cx<'_>, a: ElementId, b: ElementId) {
    let mut left = cx.element(a);
    let mut right = cx.element(b);
    let masses = [left.mass, right.mass];
    let locations = [
        (left.current.location, left.next.location),
        (right.current.location, right.next.location),
    ];
    let (scalar, angles) = collision_motion::impulse(
        &mut collision_motion::Motion {
            flags: &mut left.flags,
            velocity: &mut left.velocity,
        },
        &mut collision_motion::Motion {
            flags: &mut right.flags,
            velocity: &mut right.velocity,
        },
        locations,
        masses,
    );
    cx.element_mut(a).flags = left.flags;
    cx.element_mut(a).velocity = left.velocity;
    cx.element_mut(b).flags = right.flags;
    cx.element_mut(b).velocity = right.velocity;
    let total = i16::from(masses[0]) + i16::from(masses[1]);
    for (e, mass, angle) in [(a, masses[0], angles[0]), (b, masses[1], angles[1])] {
        if !collision_motion::movable(mass) {
            continue;
        }
        if cx.element(e).flags & PLAYER_SHIP as u16 != 0 {
            let ship = cx.owner(e);
            cx.ship_state_mut(ship).status &= !((SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) as u16);
        }
        let mut state = cx.element(e);
        let mut waits = (state.turn, state.thrust);
        collision_motion::respond(
            &mut collision_motion::Motion {
                flags: &mut state.flags,
                velocity: &mut state.velocity,
            },
            mass,
            total,
            angle,
            scalar,
            &mut waits,
        );
        cx.element_mut(e).flags = state.flags;
        cx.element_mut(e).velocity = state.velocity;
        cx.element_mut(e).turn = waits.0;
        cx.element_mut(e).thrust = waits.1;
    }
}

/// # Safety
/// Elements must belong to the initialized display queue on the game thread,
/// with live collision images and callbacks on every solid element.
fn align_contact_frame(
    cx: &mut Cx<'_>,
    id: ElementId,
    current: &uqm_engine::battle::frames::FrameSelection,
    next: &uqm_engine::battle::frames::FrameSelection,
) {
    if cx.frame_number(current.view()) != cx.frame_number(next.view()) {
        cx.set_frame(id, true, cx.equivalent_frame(next.view(), current.view()));
    } else if next != current {
        cx.copy_current_image_to_next(id);
        if cx.element(id).life > NORMAL_LIFE as u16 {
            cx.element_mut(id).life = NORMAL_LIFE as u16;
        }
    }
}

/// Whether contact search left an element in a collision this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    Clear,
    Collided,
}

impl Contact {
    fn of(flags: u16) -> Self {
        if flags & COLLISION_BIT != 0 {
            Self::Collided
        } else {
            Self::Clear
        }
    }
}

pub fn process_collisions(
    cx: &mut Cx<'_>,
    mut next_test: Option<ElementId>,
    el: ElementId,
    min_time: u16,
    process_flags: u16,
) -> Contact {
    while let Some(test) = next_test {
        if cx.elements()[test].state.flags & process_flags == 0 {
            preprocess(cx, test);
        }
        // A death callback can retire every element owned by its ship,
        // including the active projectile, and clear their callbacks.
        if !colliding(cx.element(el).flags) {
            cx.element_mut(el).flags |= COLLISION as u16;
            return Contact::Collided;
        }
        next_test = cx.elements().succ(test);
        if test == el {
            continue;
        }
        if collision_eligible(
            cx.elements()[test].state.flags,
            cx.elements()[el].state.flags,
            cx.elements()[test].parent == cx.elements()[el].parent,
            cx.elements()[test].state.mass,
            cx.elements()[el].state.mass,
        ) {
            let mut state_flags = cx.elements()[el].state.flags;
            let mut test_state_flags = cx.elements()[test].state.flags;
            let finite_life = FINITE_LIFE as u16;
            let mut time_value;
            if (state_flags | test_state_flags) & finite_life != 0
                && (((state_flags & APPEARING as u16 != 0) && cx.elements()[el].state.life > 1)
                    || ((test_state_flags & APPEARING as u16 != 0)
                        && cx.elements()[test].state.life > 1))
            {
                time_value = 0;
            } else {
                loop {
                    time_value = cx.intersect_elements(el, test, min_time);
                    if time_value != 1 || (state_flags | test_state_flags) & finite_life != 0 {
                        break;
                    }
                    if state_flags & COLLISION_BIT != 0 {
                        cx.init_intersect_end(test);
                        cx.set_intersect_origin(
                            test,
                            cx.elements()[test].intersect_control.end_point,
                        );
                        time_value = cx.intersect_elements(el, test, 1);
                        cx.init_intersect_start(test);
                    }
                    if time_value == 1 {
                        let cur = cx.elements()[el].state.current.image.frame.clone();
                        let next = cx.elements()[el].state.next.image.frame.clone();
                        let tcur = cx.elements()[test].state.current.image.frame.clone();
                        let tnext = cx.elements()[test].state.next.image.frame.clone();
                        if next == cur && tnext == tcur {
                            if test_state_flags & APPEARING as u16 != 0 {
                                damage(cx, test);
                                if cx.elements()[test].parent != uqm_engine::battle::Parent::None {
                                    cx.untarget(test);
                                }
                                cx.element_mut(test).flags |= (COLLISION | DISAPPEARING) as u16;
                                if let Some(death) = cx.elements()[test].state.death {
                                    invoke_element(cx, death, test);
                                }
                            }
                            if state_flags & APPEARING as u16 != 0 {
                                damage(cx, el);
                                if cx.elements()[el].parent != uqm_engine::battle::Parent::None {
                                    cx.untarget(el);
                                }
                                cx.element_mut(el).flags |= (COLLISION | DISAPPEARING) as u16;
                                if let Some(death) = cx.elements()[el].state.death {
                                    invoke_element(cx, death, el);
                                }
                                return Contact::Collided;
                            }
                            time_value = 0;
                        } else {
                            align_contact_frame(cx, el, &cur, &next);
                            align_contact_frame(cx, test, &tcur, &tnext);
                            cx.init_intersect_start(el);
                            cx.init_intersect_end(el);
                            cx.refresh_intersect_frame(el);
                            if state_flags & PLAYER_SHIP as u16 != 0 {
                                let owner = cx.owner(el);
                                let frame = &cx.elements()[el].state.next.image.frame;
                                cx.ship_state_mut(owner).facing = cx.frame_number(frame.view());
                            }
                            cx.init_intersect_start(test);
                            cx.init_intersect_end(test);
                            cx.refresh_intersect_frame(test);
                            if test_state_flags & PLAYER_SHIP as u16 != 0 {
                                let owner = cx.owner(test);
                                let frame = &cx.elements()[test].state.next.image.frame;
                                cx.ship_state_mut(owner).facing = cx.frame_number(frame.view());
                            }
                        }
                    }
                    if time_value == 0 {
                        cx.init_intersect_end(el);
                        cx.init_intersect_end(test);
                        break;
                    }
                }
            }
            if time_value > 0 {
                let mut save = cx.elements()[el].intersect_control.end_point;
                let mut test_save = cx.elements()[test].intersect_control.end_point;
                cx.init_intersect_end(el);
                cx.init_intersect_end(test);
                let collided = time_value == 1
                    || ((state_flags & COLLISION_BIT != 0
                        || process_collisions(cx, next_test, el, time_value - 1, process_flags)
                            == Contact::Clear)
                        && (test_state_flags & COLLISION_BIT != 0
                            || process_collisions(
                                cx,
                                if cx.elements()[test].state.flags & APPEARING as u16 == 0 {
                                    cx.elements().succ(el)
                                } else {
                                    cx.elements().head()
                                },
                                test,
                                time_value - 1,
                                process_flags,
                            ) == Contact::Clear));
                if collided {
                    state_flags = cx.elements()[el].state.flags;
                    test_state_flags = cx.elements()[test].state.flags;
                    super::invoke_collision::invoke_pair(
                        cx,
                        el,
                        &mut save,
                        test,
                        &mut test_save,
                        test_state_flags & PLAYER_SHIP as u16 != 0,
                    );
                    if cx.elements()[test].state.flags & COLLISION_BIT != 0
                        && test_state_flags & COLLISION_BIT == 0
                    {
                        cx.set_intersect_origin(test, test_save);
                        cx.element_mut(test).next.location.x = test_save.x << ONE_SHIFT;
                        cx.element_mut(test).next.location.y = test_save.y << ONE_SHIFT;
                        cx.init_intersect_end(test);
                    }
                    if cx.elements()[el].state.flags & COLLISION_BIT != 0 {
                        if state_flags & COLLISION_BIT == 0 {
                            cx.set_intersect_origin(el, save);
                            cx.element_mut(el).next.location.x = save.x << ONE_SHIFT;
                            cx.element_mut(el).next.location.y = save.y << ONE_SHIFT;
                            cx.init_intersect_end(el);
                            if state_flags & finite_life == 0 && test_state_flags & finite_life == 0
                            {
                                collide_native(cx, el, test);
                                process_collisions(
                                    cx,
                                    cx.elements().head(),
                                    el,
                                    MAX_TIME_VALUE as u16,
                                    process_flags,
                                );
                                process_collisions(
                                    cx,
                                    cx.elements().head(),
                                    test,
                                    MAX_TIME_VALUE as u16,
                                    process_flags,
                                );
                            }
                        }
                        return Contact::Collided;
                    }
                    if !colliding(cx.element(el).flags) {
                        cx.element_mut(el).flags |= COLLISION_BIT;
                        return Contact::Collided;
                    }
                }
            }
        }
    }
    Contact::of(cx.elements()[el].state.flags)
}

fn view_dimensions(cx: &Cx<'_>) -> (i32, i32) {
    let (w, h) = cx.screen_dimensions();
    (width(w), height(h))
}

fn preprocess_queue(cx: &mut Cx<'_>, scale: i32) -> (queue_view::CameraBounds, i16) {
    let active_sides = u16::from(cx.b.counters[0] != 0) + u16::from(cx.b.counters[1] != 0);
    let mut bounds = queue_view::CameraBounds::new(scale == SCALE_STEP, view_dimensions(cx));
    let mut handle = cx.elements().head();
    while let Some(e) = handle {
        if cx.elements()[e].state.flags & PRE_PROCESS_BIT == 0 {
            preprocess(cx, e);
        }
        let next = cx.elements().succ(e);
        if colliding(cx.element(e).flags) && cx.elements()[e].state.flags & COLLISION_BIT == 0 {
            process_collisions(cx, next, e, MAX_TIME_VALUE as u16, PRE_PROCESS_BIT);
        }
        if cx.elements()[e].state.flags & PLAYER_SHIP as u16 != 0 {
            bounds.include(
                cx.elements()[e].state.next.location,
                cx.elements()[e].state.player,
                active_sides,
                &queue_view::ViewConfig {
                    limit: cx.b.max_zoom_out,
                    zoom: cx.b.zoom_out,
                    step: scale == SCALE_STEP,
                    activity: cx.world.activity() as u8,
                    dimensions: view_dimensions(cx),
                },
            );
        }
        handle = next;
    }
    let minimum = bounds.finish(cx.b.max_zoom_out, cx.b.zoom_out, scale == SCALE_STEP);
    (bounds, minimum)
}

fn postprocess(cx: &mut Cx<'_>, e: ElementId) {
    if let Some(post) = cx.elements()[e].state.post {
        invoke_element(cx, post, e);
    }
    cx.copy_next_to_current(e);
    if colliding(cx.element(e).flags) {
        cx.init_intersect_start(e);
        cx.init_intersect_end(e);
    }
    cx.element_mut(e).flags = (cx.elements()[e].state.flags
        & !((PRE_PROCESS | CHANGING | APPEARING) as u16))
        | POST_PROCESS_BIT;
}

fn calc_view_engine(
    cx: &mut Cx<'_>,
    next_reduction: i16,
    scroll: (i16, i16),
    ships_alive: u16,
    scale: i32,
) -> ViewState {
    let (dx, dy) = scroll;
    let state = if cx.b.zoom_out == next_reduction {
        if dx == 0 && dy == 0 && !cx.world.in_hqspace() {
            ViewState::Stable
        } else {
            ViewState::Scroll
        }
    } else {
        let (w, h) = view_dimensions(cx);
        let (new_origin, reduction) = view_origin(
            cx.b.zoom_out,
            next_reduction,
            ships_alive,
            scale == SCALE_STEP,
            w,
            h,
        );
        cx.kernel.space_origin = new_origin;
        cx.b.zoom_out = reduction;
        ViewState::Change
    };
    if (cx.world.activity() as u8) <= IN_HYPERSPACE as u8 {
        move_galaxy(cx, state as u32, dx, dy, scale);
    }
    state
}

pub fn init_display_list(cx: &mut Cx<'_>, step_zoom: bool) {
    if step_zoom {
        cx.b.zoom_out = (MAX_VIS_REDUCTION + 1) as i16;
        cx.b.max_zoom_out = MAX_VIS_REDUCTION as i16;
    } else {
        cx.b.zoom_out = (MAX_ZOOM_OUT + (1 << ZOOM_SHIFT)) as i16;
        cx.b.max_zoom_out = MAX_ZOOM_OUT as i16;
    }
    cx.reset_elements();
    cx.reset_display();
}

fn retire(cx: &mut Cx<'_>, id: ElementId) {
    crate::battle::sounds::engine::unlink(cx, id);
    cx.dispose(id);
}

fn postprocess_queue(
    cx: &mut Cx<'_>,
    view_state: ViewState,
    mut scroll_x: i16,
    mut scroll_y: i16,
    scale_mode: i32,
) {
    let reduction = if scale_mode == SCALE_STEP {
        (i32::from(cx.b.zoom_out) + ONE_SHIFT as i32) as i16
    } else {
        (i32::from(cx.b.zoom_out) << ONE_SHIFT) as i16
    };
    let mut handle = cx.elements().head();
    while let Some(e) = handle {
        let mut flags = cx.elements()[e].state.flags;
        let (delta_x, delta_y, next_handle);
        if flags & PRE_PROCESS_BIT != 0 {
            if flags & COLLISION_BIT == 0 {
                cx.element_mut(e).flags &= !(DEFY_PHYSICS as u16);
            } else {
                cx.element_mut(e).flags &= !COLLISION_BIT;
            }
            (delta_x, delta_y) = if flags & POST_PROCESS_BIT != 0 {
                (0, 0)
            } else {
                (scroll_x, scroll_y)
            };
        } else {
            let mut pending = handle;
            while let Some(post) = pending {
                if cx.elements()[post].state.flags & PRE_PROCESS_BIT == 0 {
                    preprocess(cx, post);
                }
                let next = cx.elements().succ(post);
                if colliding(cx.element(post).flags)
                    && cx.elements()[post].state.flags & COLLISION_BIT == 0
                {
                    process_collisions(
                        cx,
                        cx.elements().head(),
                        post,
                        MAX_TIME_VALUE as u16,
                        PRE_PROCESS_BIT | POST_PROCESS_BIT,
                    );
                }
                pending = next;
            }
            scroll_x = 0;
            scroll_y = 0;
            delta_x = 0;
            delta_y = 0;
            flags = cx.elements()[e].state.flags;
        }
        if flags & DISAPPEARING as u16 != 0 {
            next_handle = cx.elements().succ(e);
            retire(cx, e);
        } else {
            let index = cx.elements()[e].prim_index;
            let kind = cx.display_primitive(index).kind;
            if view_state != ViewState::Stable || flags & CHANGE_BITS != 0 {
                let projection = queue_view::Projection {
                    dimensions: {
                        let (w, h) = cx.screen_dimensions();
                        (width(w), height(h))
                    },
                    origin: cx.kernel.space_origin,
                    reduction,
                    step: scale_mode == SCALE_STEP,
                };
                let next;
                if kind == LINE_PRIMITIVE {
                    let (location, first, second) = projection.line(
                        cx.elements()[e].state.current.location,
                        cx.elements()[e].state.next.location,
                        (delta_x, delta_y),
                    );
                    next = location;
                    let line = Line { first, second };
                    cx.display_primitive(index).set_line(line);
                } else {
                    next =
                        projection.scroll(cx.elements()[e].state.next.location, (delta_x, delta_y));
                    cx.display_primitive(index)
                        .set_point(projection.display(next));
                    if kind == STAMP_PRIMITIVE || kind == STAMPFILL_PRIMITIVE {
                        if view_state == ViewState::Change || flags & CHANGE_BITS != 0 {
                            let (index, scale) = if scale_mode == SCALE_STEP {
                                (cx.b.zoom_out as u16, GSCALE_IDENTITY as u16)
                            } else {
                                calc_zoom_stuff(cx.b.zoom_out)
                            };
                            let image = &cx.elements()[e].state.next.image;
                            let frame = cx.equivalent_frame(
                                image.frames.view(usize::from(index)),
                                image.frame.view(),
                            );
                            cx.set_frame(e, true, frame);
                            if scale_mode == SCALE_TRILINEAR
                                && index < 2
                                && scale != GSCALE_IDENTITY as u16
                            {
                                let image = &cx.elements()[e].state.next.image;
                                let frame = image.frame.clone();
                                let mmframe = cx.equivalent_frame(
                                    image.frames.view(usize::from(index) + 1),
                                    frame.view(),
                                );
                                if !frame.is_absent() && !mmframe.is_absent() {
                                    cx.set_mipmap(frame.view(), mmframe.view());
                                }
                            }
                        }
                        cx.project_display_stamp(e, projection.display(next));
                    }
                }
                cx.element_mut(e).next.location = next;
            }
            postprocess(cx, e);
            if kind < EMPTY_PRIMITIVE {
                cx.append_display(cx.elements()[e].prim_index);
            }
            next_handle = cx.elements().succ(e);
        }
        handle = next_handle;
    }
}

/// Simulation phase: status queue preprocess/collisions, view advance and
/// postprocess. RunningBattle follows this with the space pass.
pub(in crate::battle) fn update_queue(cx: &mut Cx<'_>) {
    use uqm_engine::threading::loop_timing::measure;

    cx.b.queue_context = QueueContext::Status;
    let scale = cx.kernel.configuration.preferences().melee_scale;
    let (bounds, minimum) = measure("battle.queue_preprocess", || preprocess_queue(cx, scale));
    let (state, sx, sy) = measure("battle.queue_view", || {
        let (w, h) = view_dimensions(cx);
        let (mut sx, mut sy) = view_scroll(bounds.origin, bounds.ships_alive, w, h);
        if (sx != 0 || sy != 0) && cx.world.in_hqspace() {
            cx.move_hyperspace(&mut sx, &mut sy);
        }
        let state = calc_view_engine(cx, minimum, (sx, sy), bounds.ships_alive, scale);
        (state, sx, sy)
    });
    measure("battle.queue_postprocess", || {
        postprocess_queue(cx, state, sx, sy, scale);
    });
    if cx.kernel.configuration.preferences().stereo_sfx != 0 {
        measure("battle.queue_sound_positions", || {
            crate::battle::sounds::engine::update_positions(cx);
        });
    }
}

pub(in crate::battle) fn draw_queue(cx: &mut Cx<'_>, clear: bool) {
    cx.b.queue_context = QueueContext::Space;
    let space = ContextLease::require(&cx.kernel.renderer, cx.kernel.space_context);
    let activity = cx.world.activity();
    if activity as u8 == SUPER_MELEE as u8 || activity & (CHECK_ABORT | CHECK_LOAD) == 0 {
        if draw_frame(&mut cx.b.nth_frame) {
            if clear {
                space.clear();
            }
            let mode = cx.kernel.configuration.preferences().melee_scale;
            let scale = queue_view::render_scale(mode, cx.b.zoom_out);
            space.draw_primitives(&mut cx.display_batch(), scale);
        }
    } else {
        cx.kernel.sounds.silence();
    }
    crate::battle::sounds::engine::flush_sounds(cx);
    cx.clear_display_order();
}

#[cfg(test)]
mod tick_tests;
