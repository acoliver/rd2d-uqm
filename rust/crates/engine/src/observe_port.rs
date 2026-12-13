//! Ordered observation boundaries shared by modes and their host.

pub mod planet_side;

use crate::battle::Cx;
use crate::graphics::present::RestoreFact;
use crate::graphics::presented_frame::PresentedFrame;
use std::sync::atomic::{AtomicU64, Ordering};

pub mod starmap;
pub use starmap::StarMapView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputView {
    BeforeUpdate,
    Nested,
    AfterUpdate(u16),
    Active,
    PlanetSideBegin,
    MainMenuReady,
    MenuTransition { from: u8, to: u8 },
    QuitSelected,
    ReplacesIntroduction,
    Seed { domain: u32, fallback: u32 },
    PendingSpeech,
    PendingResponse { count: usize },
    ClosingSpeech,
    CommunicationCompleted,
}

/// Identity of one ship-spin dispatch, scoped to this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShipSpinInvocation {
    pub ship_index: u16,
    sequence: u64,
}

impl ShipSpinInvocation {
    pub fn new(ship_index: u16) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            ship_index,
            sequence: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn sequence(self) -> u64 {
        self.sequence
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipSpinOutcome {
    Natural,
    Cancelled,
    Interrupted,
    Unavailable,
    NotVideo,
}

impl ShipSpinOutcome {
    /// Whether the picker is restored on the player's behalf: the movie ended,
    /// or the player left it while it was playing. Shipped spins loop, so the
    /// player's exit is the ordinary way out.
    pub fn is_completed(self) -> bool {
        matches!(self, Self::Natural | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointView<'a> {
    PlanetSide(&'a planet_side::PlanetSideSnapshot),
    PlanetSideReport(bool),
    BattleReset,
    BattleAdvanced,
    InputSampled(u16),
    FlagshipDestroyed,
    ShipEscaped,
    EncounterDispatch(u32),
    DialogueDispatch(u32),
    EncounterMenu(bool),
    CommunicationResponses {
        count: usize,
        choices: &'a ResponseChoices,
    },
    ResponsesReady(bool),
    CommunicationStarted,
    CommunicationEnded,
    CommunicationReplay(bool),
    /// A nested summary page has been drawn and can accept paging input.
    CommunicationSummary(bool),
    GameOptions(bool),
    PlanetMenu(usize),
    StarbaseMenu(bool),
    ShipPicker(bool),
    ShipPickerCursor {
        x: i16,
        y: i16,
    },
    StarMap(Option<StarMapView>),
    Devices(&'a DeviceObservation),
    Solar(Option<&'a crate::world::generation::SolarSnapshot>),
    Won,
    PresentationStarted,
    PresentationCancelled,
    PresentationCompleted,
    ShipSpinStarted(ShipSpinInvocation),
    ShipSpinPlaying(ShipSpinInvocation),
    ShipSpinPickerRestored(ShipSpinInvocation),
    ShipSpinTerminal {
        invocation: ShipSpinInvocation,
        outcome: ShipSpinOutcome,
    },
    /// The picker closed and this dispatch no longer owns restore delivery.
    ShipSpinPickerRetired(ShipSpinInvocation),
    CreditsStarted,
    CreditsReady,
    CreditsCompleted,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Injected {
    pub stop: bool,
    pub seed: Option<u32>,
    pub planet_side: Option<planet_side::TripAdmission>,
    pub comm_response: Option<usize>,
}

pub struct Presented {
    pub frame: Option<PresentedFrame>,
    pub stop: bool,
    /// The renderer that showed the frame.
    pub renderer: crate::graphics::renderer::Renderer,
}

/// Setup operations lent synchronously by the admitted frame, not stored by observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerSetup {
    pub ready: bool,
    pub disconnected: bool,
}

pub trait InputSetup {
    fn configure_fleet(&mut self, ships: [[u8; 7]; 2], cyborg: bool) -> Result<(), String>;
    fn connect_peer(
        &mut self,
        remote_player: u16,
        server: bool,
        port: u16,
        observer: &mut dyn Observer,
    ) -> Result<Option<u16>, String>;
    fn peer_setup(&self, remote_player: u16) -> Option<PeerSetup>;
    fn poll_peer(&mut self, observer: &mut dyn Observer);
    /// Lend the admitted frame's context to a synchronous observation effect.
    fn with_context(&mut self, operation: &mut dyn FnMut(&mut Cx<'_>));
}

/// Observation boundaries. Admission and simulation checkpoints receive the
/// supplied context; observers copy what they record and retain no borrow.
pub trait Observer {
    fn input_admitted(&mut self, view: &InputView, cx: &mut Cx<'_>) -> Injected;
    fn input_admitted_with_setup(
        &mut self,
        view: &InputView,
        setup: &mut dyn InputSetup,
    ) -> Injected {
        let mut injected = Injected::default();
        setup.with_context(&mut |cx| injected = self.input_admitted(view, cx));
        injected
    }
    /// Opt in to restore-frame evidence for this picker dispatch.
    fn capture_ship_spin_restore(&self, _invocation: ShipSpinInvocation) -> bool {
        false
    }
    fn battle_diagnostics(&self) -> bool {
        false
    }
    fn battle_tick(&mut self, _tick: &crate::observe::battle::BattleTick) {}
    fn replacement_gate(&mut self, _gate: &crate::observe::battle::ReplacementGate) {}
    /// A completed simulation step whose state the observer may record.
    fn simulation(&mut self, _cx: &Cx<'_>, _boundary: &str) {}
    fn checkpoint(&mut self, view: &CheckpointView<'_>);
    /// Observe a ship-spin boundary while its frame can still be presented.
    fn ship_spin_frame(
        &mut self,
        view: &CheckpointView<'_>,
        _renderer: &crate::graphics::renderer::Renderer,
    ) {
        self.checkpoint(view);
    }
    fn presented(&mut self, presented: &mut Presented);
    /// Restore delivery evidence does not signal a committed present.
    fn restore_fact(&mut self, _fact: RestoreFact) {}
}

pub struct ObservationIo<'a> {
    pub observer: &'a mut dyn Observer,
}

#[derive(Default)]
pub struct Unobserved;

impl Observer for Unobserved {
    fn input_admitted(&mut self, _: &InputView, _: &mut Cx<'_>) -> Injected {
        Injected::default()
    }

    fn checkpoint(&mut self, _: &CheckpointView<'_>) {}

    fn presented(&mut self, _: &mut Presented) {}
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeviceObservation {
    pub in_orbit: bool,
    pub pc_menu: bool,
    pub list: Option<Vec<u8>>,
    pub selected: usize,
    /// Successful invocation published by the device owner, with actual state effects.
    pub activation: Option<(u64, u8, String, bool)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_context<R>(body: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        let mut game = crate::Game::new();
        let mut battle = crate::battle::Battle::new();
        body(&mut Cx::new(&mut battle, &mut game.world, &mut game.kernel))
    }

    #[test]
    fn ship_spin_completes_on_natural_end_or_player_exit_only() {
        for (outcome, completed) in [
            (ShipSpinOutcome::Natural, true),
            (ShipSpinOutcome::Cancelled, true),
            (ShipSpinOutcome::Interrupted, false),
            (ShipSpinOutcome::Unavailable, false),
            (ShipSpinOutcome::NotVideo, false),
        ] {
            assert_eq!(outcome.is_completed(), completed, "{outcome:?}");
        }
    }

    #[test]
    fn unobserved_boundaries_do_not_inject_or_stop() {
        let mut observer = Unobserved;
        let io = ObservationIo {
            observer: &mut observer,
        };
        with_context(|cx| {
            assert_eq!(
                io.observer.input_admitted(&InputView::BeforeUpdate, cx),
                Injected::default()
            );
            io.observer.simulation(cx, "battle");
        });
        io.observer.checkpoint(&CheckpointView::BattleAdvanced);
        let mut presented = Presented {
            frame: None,
            stop: false,
            renderer: crate::graphics::renderer::Renderer::new(),
        };
        io.observer.presented(&mut presented);
        assert!(!presented.stop);
    }

    #[test]
    fn setup_admission_lends_the_invoking_observer_synchronously() {
        struct Observed {
            nested: usize,
        }
        impl Observer for Observed {
            fn input_admitted(&mut self, _: &InputView, _: &mut Cx<'_>) -> Injected {
                self.nested += 1;
                Injected::default()
            }
            fn input_admitted_with_setup(
                &mut self,
                _: &InputView,
                setup: &mut dyn InputSetup,
            ) -> Injected {
                setup.configure_fleet([[3; 7]; 2], true).unwrap();
                setup.connect_peer(1, true, 2020, self).unwrap();
                Injected {
                    stop: false,
                    seed: Some(self.nested as u32),
                    planet_side: None,
                    comm_response: None,
                }
            }
            fn checkpoint(&mut self, _: &CheckpointView<'_>) {}
            fn presented(&mut self, _: &mut Presented) {}
        }
        struct Setup<'a> {
            effects: &'a mut Vec<&'static str>,
        }
        impl InputSetup for Setup<'_> {
            fn configure_fleet(&mut self, ships: [[u8; 7]; 2], cyborg: bool) -> Result<(), String> {
                assert_eq!(ships, [[3; 7]; 2]);
                assert!(cyborg);
                self.effects.push("configure");
                Ok(())
            }
            fn connect_peer(
                &mut self,
                player: u16,
                server: bool,
                port: u16,
                observer: &mut dyn Observer,
            ) -> Result<Option<u16>, String> {
                assert_eq!((player, server, port), (1, true, 2020));
                self.effects.push("connect");
                let io = ObservationIo { observer };
                with_context(|cx| {
                    assert_eq!(
                        io.observer.input_admitted(&InputView::Nested, cx),
                        Injected::default()
                    )
                });
                self.effects.push("connected");
                Ok(Some(port))
            }
            fn peer_setup(&self, _: u16) -> Option<PeerSetup> {
                None
            }
            fn poll_peer(&mut self, _: &mut dyn Observer) {
                panic!("unexpected peer poll")
            }
            fn with_context(&mut self, operation: &mut dyn FnMut(&mut Cx<'_>)) {
                with_context(|cx| operation(cx))
            }
        }
        let mut observer = Observed { nested: 0 };
        let mut effects = Vec::new();
        let result = observer.input_admitted_with_setup(
            &InputView::BeforeUpdate,
            &mut Setup {
                effects: &mut effects,
            },
        );
        assert_eq!(
            result,
            Injected {
                stop: false,
                seed: Some(1),
                planet_side: None,
                comm_response: None,
            }
        );
        assert_eq!(observer.nested, 1);
        assert_eq!(effects, ["configure", "connect", "connected"]);
    }
}

/// Callable phrase names copied at a conversation's observation boundary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResponseChoices(pub Vec<Option<String>>);

impl ResponseChoices {
    pub fn index(&self, phrase: &str) -> Result<usize, String> {
        let mut matches = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, name)| (name.as_deref() == Some(phrase)).then_some(i));
        match (matches.next(), matches.next()) {
            (Some(i), None) => Ok(i),
            (None, _) => Err(format!("response_not_offered:phrase={phrase}")),
            _ => Err(format!("response_ambiguous:phrase={phrase}")),
        }
    }
}
