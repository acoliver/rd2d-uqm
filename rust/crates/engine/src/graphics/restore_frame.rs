//! Opt-in binding between one invocation and its executed screen copies.
use super::canvas::{Canvas, PixelFormat, PixelRect};
use super::committed_frame::CommittedFrame;
use super::dcq::Screen;
use super::state::{SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::host::{Layer, PresentFrame, RestoreArmed};
use crate::observe_port::ShipSpinInvocation;
use std::sync::atomic::{AtomicU64, Ordering};

const FULL: PixelRect = PixelRect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT);
const RGB_MASK: u32 = 0xffff_ff00;

/// An opaque key for one restore, including the original dispatch for a ship spin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreInvocation(RestoreIdentity);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreIdentity {
    Scratch(u64),
    ShipSpin(ShipSpinInvocation),
}

impl RestoreInvocation {
    pub(super) fn for_ship_spin(spin: ShipSpinInvocation) -> Self {
        Self(RestoreIdentity::ShipSpin(spin))
    }

    pub fn ship_spin(self) -> Option<ShipSpinInvocation> {
        match self.0 {
            RestoreIdentity::Scratch(_) => None,
            RestoreIdentity::ShipSpin(invocation) => Some(invocation),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CopyDirection {
    Save,
    Restore,
}

/// Invocation-bound copy payload. Constructed by the opt-in context operations.
pub struct InvocationCopy {
    pub(super) rect: super::geometry::Rect,
    pub(super) id: RestoreInvocation,
    pub(super) direction: CopyDirection,
}

pub(super) struct InvocationState {
    id: RestoreInvocation,
    phase: Phase,
    finished: bool,
}

enum Phase {
    AwaitingSave,
    Saved(Box<[u32]>),
    Restored(Box<[u32]>),
    Rejected,
    Spent { restored: bool },
}

impl InvocationState {
    pub(super) fn begin() -> (RestoreInvocation, Self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        #[allow(deprecated)] // fetch_update also supports the older toolchains.
        let id = RestoreInvocation(RestoreIdentity::Scratch(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .unwrap_or_else(|_| panic!("restore invocation IDs exhausted")),
        ));
        Self::with_id(id)
    }

    pub(super) fn for_ship_spin(spin: ShipSpinInvocation) -> (RestoreInvocation, Self) {
        Self::with_id(RestoreInvocation::for_ship_spin(spin))
    }

    fn with_id(id: RestoreInvocation) -> (RestoreInvocation, Self) {
        (
            id,
            Self {
                id,
                phase: Phase::AwaitingSave,
                finished: false,
            },
        )
    }

    pub(super) fn owns(&self, id: RestoreInvocation) -> bool {
        self.id == id
    }

    pub(super) fn restored(&self, id: RestoreInvocation) -> bool {
        self.owns(id)
            && matches!(
                self.phase,
                Phase::Restored(_) | Phase::Spent { restored: true }
            )
    }

    pub(super) fn finish(&mut self, id: RestoreInvocation) -> bool {
        if !self.owns(id) || self.finished {
            return false;
        }
        self.finished = true;
        true
    }

    pub(super) fn take_finished_restore(&mut self) -> Option<(RestoreInvocation, Box<[u32]>)> {
        if !self.finished || matches!(self.phase, Phase::Spent { .. }) {
            return None;
        }
        let previous = std::mem::replace(&mut self.phase, Phase::Spent { restored: false });
        if let Phase::Restored(rgb) = previous {
            self.phase = Phase::Spent { restored: true };
            Some((self.id, rgb))
        } else {
            None
        }
    }

    pub(super) fn observe_copy(
        &mut self,
        id: RestoreInvocation,
        direction: CopyDirection,
        coverage: PixelRect,
        from: &Canvas,
        to: &Canvas,
    ) {
        if !self.owns(id) || matches!(self.phase, Phase::Spent { .. }) {
            return;
        }
        let previous = std::mem::replace(&mut self.phase, Phase::Rejected);
        if coverage != FULL {
            return;
        }
        self.phase = match (direction, previous) {
            (CopyDirection::Save, Phase::AwaitingSave) => {
                let rgb: Box<[_]> = from.words().iter().map(|word| word & RGB_MASK).collect();
                if matches_rgb(to, &rgb) {
                    Phase::Saved(rgb)
                } else {
                    Phase::Rejected
                }
            }
            // `from` is the unchanged source of the blit; `to` is post-copy Main.
            (CopyDirection::Restore, Phase::Saved(rgb))
                if matches_rgb(from, &rgb) && matches_rgb(to, &rgb) =>
            {
                Phase::Restored(rgb)
            }
            _ => Phase::Rejected,
        };
    }
}

fn matches_rgb(canvas: &Canvas, rgb: &[u32]) -> bool {
    canvas.format() == PixelFormat::Rgbx
        && canvas.width() == SCREEN_WIDTH
        && canvas.height() == SCREEN_HEIGHT
        && canvas.words().len() == rgb.len()
        && canvas
            .words()
            .iter()
            .zip(rgb)
            .all(|(word, saved)| word & RGB_MASK == *saved)
}

/// The exact immutable engine frame submitted to the normal Display entrypoint.
/// This is not a readback or confirmation that a device presented it.
pub struct RestoreFrameCandidate {
    invocation: RestoreInvocation,
    frame: CommittedFrame,
    armed: Option<RestoreArmed>,
}

impl RestoreFrameCandidate {
    pub(super) fn new(
        invocation: RestoreInvocation,
        frame: CommittedFrame,
        armed: Option<RestoreArmed>,
    ) -> Self {
        Self {
            invocation,
            frame,
            armed,
        }
    }

    pub fn invocation(&self) -> RestoreInvocation {
        self.invocation
    }

    /// The marker returned for this frame's acquisition, if the display armed it.
    pub fn armed(&self) -> Option<RestoreArmed> {
        self.armed
    }

    pub fn main(&self) -> &Canvas {
        self.frame.main()
    }
}

pub(super) fn matches_restore_view(view: &PresentFrame<'_>, original: &[u32]) -> bool {
    view.fade == 255
        && view.transition == 255
        && matches!(
            view.layers.as_slice(),
            [Layer::Screen { screen, canvas, alpha: 255, rect: None }]
                if *screen == Screen::Main as i32 && matches_rgb(canvas, original)
        )
}
