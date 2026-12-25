//! Starbase animation and flagship piece drawing.

use super::gfx::{Align, ContextId, FontId, FrameId, Gfx, Point, Rect, Rgba, Stamp, TextDraw};
use super::ids::{
    DRIVE_SIDE, DRIVE_TOP, EMPTY_SLOT, FUSION_THRUSTER, JET_SIDE, JET_TOP, MODULE_SIDE, MODULE_TOP,
    NUM_MODULES, NUM_MODULE_SLOTS, SAFE_X, SAFE_Y, SHIP_PIECE_OFFSET, STARBASE_STRING_BASE,
    TURNING_JETS,
};
use super::starbase_menu::StarbaseState;
use uqm_engine::time::counter_abi::ONE_SECOND;

const HIGHLIGHT_YELLOW: Rgba = Rgba::rgb15(0x1F, 0x1F, 0x0A);

const fn text_at(x: i32, y: i32, align: Align, text: String) -> TextDraw {
    TextDraw {
        baseline: Point {
            x: x as i16,
            y: y as i16,
        },
        align,
        text,
    }
}

/// `DrawBaseStateStrings`. `old` of `None` is the C `(STARBASE_STATE)~0`
/// of the first draw: every entry but the highlighted one is drawn, and the
/// loop leaves the old state at `DEPART_BASE`, which is then drawn too.
pub fn draw_base_state_strings<G: Gfx + ?Sized>(
    g: &G,
    old: Option<StarbaseState>,
    new: StarbaseState,
) {
    g.set_context(ContextId::Screen);
    g.set_font(FontId::StarCon);
    g.set_fg_color(Rgba::BLACK);

    let x = 73 - 4 + i32::from(SAFE_X);
    let row_y = |state: StarbaseState| {
        106 + 28 + (i32::from(SAFE_Y) + 4) + (23 - 4) * i32::from(state as u8)
    };
    let string =
        |state: StarbaseState| g.game_string(STARBASE_STRING_BASE + 1 + i32::from(state as u8));

    let old = match old {
        Some(state) => state,
        None => {
            for state in [
                StarbaseState::TalkCommander,
                StarbaseState::OutfitStarship,
                StarbaseState::Shipyard,
            ] {
                if state != new {
                    g.draw_text(&text_at(x, row_y(state), Align::Center, string(state)));
                }
            }
            StarbaseState::DepartBase
        }
    };

    g.draw_text(&text_at(x, row_y(old), Align::Center, string(old)));
    g.set_fg_color(HIGHLIGHT_YELLOW);
    g.draw_text(&text_at(x, row_y(new), Align::Center, string(new)));
}

/// The animation state `rotateStarbase` keeps in function statics and in
/// `MENU_STATE.flash_frame0`/`flash_rect0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StarbaseAnimation {
    next_time: u32,
    frame: FrameId,
    origin: Point,
}

/// `rotateStarbase`. `setup_frame` is the `AniFrame` argument of the first
/// call.
pub fn rotate_starbase<G: Gfx + ?Sized>(
    g: &G,
    animation: &mut StarbaseAnimation,
    setup_frame: Option<FrameId>,
    now: u32,
) {
    if let Some(frame) = setup_frame {
        animation.frame = frame;
        animation.origin = Point {
            x: SAFE_X,
            y: SAFE_Y + 4,
        };
    }

    if now >= animation.next_time || setup_frame.is_some() {
        animation.next_time = now.wrapping_add(ONE_SECOND / 20);

        g.draw_stamp(Stamp {
            origin: animation.origin,
            frame: animation.frame,
        });

        let mut next = g.inc_frame(animation.frame);
        if g.frame_index(next) == 0 {
            next = g.inc_frame(next);
        }
        animation.frame = next;
    }
}

fn piece_slot(slots: &[u8], index: usize) -> u16 {
    u16::from(slots[index])
}

fn fill(g: &(impl Gfx + ?Sized), corner: Point, width: i32, height: i32) {
    g.fill_rect(Rect {
        corner,
        width: width as i16,
        height: height as i16,
    });
}

fn shifted(point: Point, dx: i32, dy: i32) -> Point {
    Point {
        x: (i32::from(point.x) + dx) as i16,
        y: (i32::from(point.y) + dy) as i16,
    }
}

/// Frames between a module's top view and its side view.
const SIDE_VIEW_OFFSET: i16 = (NUM_MODULES as i16 - 1) + 6;

/// Where a piece is drawn. `repair` is positive when the edges around the piece
/// are blacked out and negative when the empty hull is redrawn behind it.
struct Placement {
    piece: u16,
    repair: i32,
    side: Point,
    top: Point,
}

fn place_piece(slots: &[u8; 16], mut piece: u16, slot: usize, blueprint: bool) -> Placement {
    let mut repair = 0;
    let (side, top) = if piece == FUSION_THRUSTER || piece == EMPTY_SLOT {
        (DRIVE_SIDE, DRIVE_TOP)
    } else if piece == TURNING_JETS || piece == EMPTY_SLOT + 1 {
        (JET_SIDE, JET_TOP)
    } else {
        if piece < EMPTY_SLOT + 2 {
            repair = 1;
            if piece < EMPTY_SLOT && (slot == 0 || piece_slot(slots, slot - 1) < EMPTY_SLOT) {
                repair += 1;
            }
        } else if !blueprint {
            if slot == 0 || slot >= NUM_MODULE_SLOTS - 3 {
                piece += 1;
            }
            if slot < NUM_MODULE_SLOTS - 1 && piece_slot(slots, slot + 1) < EMPTY_SLOT {
                repair = -1;
                if piece == EMPTY_SLOT + 3 || slot + 1 == NUM_MODULE_SLOTS - 3 {
                    repair -= 1;
                }
            }
        }
        (MODULE_SIDE, MODULE_TOP)
    };
    let shift = slot as i32 * i32::from(SHIP_PIECE_OFFSET);
    Placement {
        piece,
        repair,
        side: shifted(side, shift, 0),
        top: shifted(top, shift, 0),
    }
}

/// Fills the top and bottom edges of a module, and the `post` pixels at each end
/// of its left and right edges.
fn fill_edges(
    g: &(impl Gfx + ?Sized),
    origin: Point,
    (height, post): (i32, i32),
    left: bool,
    right: bool,
) {
    let width = i32::from(SHIP_PIECE_OFFSET);
    fill(g, origin, width, 1);
    fill(g, shifted(origin, 0, height - 1), width, 1);
    for (drawn, dx) in [(left, 0), (right, width)] {
        if drawn {
            fill(g, shifted(origin, dx, 0), 1, post);
            fill(g, shifted(origin, dx, height - post), 1, post);
        }
    }
}

/// Draws the top view of a piece, then its side view.
fn draw_views(g: &(impl Gfx + ?Sized), top_frame: FrameId, top: Point, side: Point) {
    g.draw_stamp(Stamp {
        origin: top,
        frame: top_frame,
    });
    g.draw_stamp(Stamp {
        origin: side,
        frame: g.rel_frame(top_frame, SIDE_VIEW_OFFSET),
    });
}

/// `DrawShipPiece`.
pub fn draw_ship_piece<G: Gfx + ?Sized>(
    g: &G,
    module_slots: &[u8; 16],
    module_frame: FrameId,
    which_piece: u16,
    which_slot: u16,
    blueprint: bool,
) {
    let offset = i32::from(SHIP_PIECE_OFFSET);
    let slot = usize::from(which_slot);
    let Placement {
        piece,
        repair,
        side,
        top,
    } = place_piece(module_slots, which_piece, slot, blueprint);
    let has_next = slot < NUM_MODULE_SLOTS - 1;

    let old_color = (repair > 0).then(|| {
        let color = g.set_fg_color(Rgba::BLACK);
        fill_edges(g, side, (23, 8), repair == 2, has_next);
        color
    });

    if blueprint {
        if let Some(color) = old_color {
            g.set_fg_color(color);
        }
        g.draw_filled_stamp(Stamp {
            origin: side,
            frame: g.abs_frame(module_frame, piece - 1),
        });
        return;
    }

    if repair < 0 {
        let modules = i32::from(NUM_MODULES);
        let index = ((modules - 1) + (6 - 2)) + (modules + 6) - (repair + 1);
        let frame = g.abs_frame(module_frame, index as u16);
        g.draw_stamp(Stamp {
            origin: side,
            frame,
        });
        g.draw_stamp(Stamp {
            origin: top,
            frame: g.rel_frame(frame, -SIDE_VIEW_OFFSET),
        });
    } else if repair > 0 {
        fill_edges(g, top, (32, 12), repair == 2, has_next);
    }

    draw_views(g, g.abs_frame(module_frame, piece), top, side);

    if which_slot == 1 && piece == EMPTY_SLOT + 2 {
        let frame = g.abs_frame(module_frame, NUM_MODULES + 5);
        draw_views(
            g,
            frame,
            shifted(top, -offset, 0),
            shifted(side, -offset, 0),
        );
    }

    if repair != 0 && has_next {
        let mut next_piece = piece_slot(module_slots, slot + 1);
        if next_piece == EMPTY_SLOT + 2 && slot + 1 >= NUM_MODULE_SLOTS - 3 {
            next_piece += 1;
        }
        let frame = g.abs_frame(module_frame, next_piece);
        draw_views(g, frame, shifted(top, offset, 0), shifted(side, offset, 0));
    }
}
