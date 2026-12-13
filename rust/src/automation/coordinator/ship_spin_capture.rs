//! Ship-spin capture gating is independent of platform restore receipts. The
//! script captures a committed frame; the proof harness verifies the OS window.

use super::{AutomationObserver, SchedulerConfig, SchedulerEvent};
use crate::automation::{scheduler::scheduler_reduce, script::CaptureWhen};
use uqm_engine::observe::{CheckpointView, ShipSpinInvocation};

#[derive(Default)]
pub(super) struct SpinCapture {
    latest: Option<ShipSpinInvocation>,
    /// The live dispatch ended naturally or by the player's exit and its picker
    /// has not been reported restored yet.
    completed: bool,
    active: bool,
}

impl SpinCapture {
    fn observe(&mut self, view: &CheckpointView<'_>) -> Option<(CaptureWhen, ShipSpinInvocation)> {
        use CheckpointView::*;
        let (when, invocation) = match *view {
            ShipSpinStarted(invocation) => {
                if self
                    .latest
                    .is_none_or(|old| old.sequence() < invocation.sequence())
                {
                    self.latest = Some(invocation);
                    self.active = true;
                    self.completed = false;
                }
                return None;
            }
            ShipSpinPlaying(invocation) if self.active && self.latest == Some(invocation) => {
                (CaptureWhen::ShipSpinPlaying, invocation)
            }
            ShipSpinTerminal {
                invocation,
                outcome,
            } if self.active && self.latest == Some(invocation) => {
                self.active = false;
                self.completed = outcome.is_completed();
                if !self.completed {
                    return None;
                }
                (CaptureWhen::ShipSpinCompleted, invocation)
            }
            ShipSpinPickerRestored(invocation)
                if self.completed && self.latest == Some(invocation) =>
            {
                self.completed = false;
                (CaptureWhen::ShipSpinPickerRestored, invocation)
            }
            ShipSpinPickerRetired(invocation) if self.latest == Some(invocation) => {
                self.active = false;
                self.completed = false;
                return None;
            }
            _ => return None,
        };
        Some((when, invocation))
    }
}

impl AutomationObserver {
    /// Return whether the mode must commit the current frame before proceeding.
    pub(crate) fn observe_spin_capture(&self, view: &CheckpointView<'_>) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        let Some((when, invocation)) = self.spin_capture.lock().observe(view) else {
            return false;
        };
        let Some(mut inner) = self.transaction() else {
            return false;
        };
        if self.terminal_class().is_some() {
            return false;
        }
        let config = SchedulerConfig {
            actions: &self.actions,
            transitions: &self.transitions,
        };
        let next = scheduler_reduce(
            &inner.sched_state,
            &config,
            SchedulerEvent::CaptureCheckpoint(when),
        );
        if next.new_state.terminal.is_some() {
            self.capture_failure("cannot arm semantic capture");
            return false;
        }
        if next.effects.arm_capture.is_none() {
            return false;
        }
        self.write_trace_labeled(
            &inner,
            format!(
                "ship_spin_capture:{when:?}:ship_index={}:invocation={}",
                invocation.ship_index,
                invocation.sequence()
            ),
        );
        inner.sched_state = next.new_state;
        self.apply_effects(&mut inner, &next.effects, None)
    }
}

/// Only a proof harness opting in to OS capture holds the current frame. The
/// acknowledgement identifies the label and is sent after screencapture exits.
#[cfg(unix)]
pub(super) fn await_os_capture(label: &str) -> std::io::Result<()> {
    use std::{
        io::{self, Read},
        os::unix::net::UnixStream,
        time::Duration,
    };
    let Some(path) = std::env::var_os("UQM_PROOF_CAPTURE_ACK") else {
        return Ok(());
    };
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mut ack = vec![0; label.len() + 1];
    stream.read_exact(&mut ack)?;
    if ack.strip_suffix(b"\n") != Some(label.as_bytes()) {
        return Err(io::Error::other("wrong OS capture acknowledgement"));
    }
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn await_os_capture(_: &str) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{
        parse_script,
        scheduler::{ActionPhase, CaptureGeneration, SchedulerState},
        validate_script,
    };
    use uqm_engine::observe::ShipSpinOutcome;

    #[test]
    fn ship_spin_capture_routes_frame_checks_through_the_installed_observer() {
        use crate::automation::observer::Handle;
        use uqm_engine::{graphics::renderer::Renderer, observe::Observer};

        let path = "uncaptured-spin.json";
        let source = br#"{"version":1,"name":"uncaptured-spin","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"finish"}]}"#;
        let script = validate_script(parse_script(source, path).unwrap(), path).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let owner = AutomationObserver::new(
            script,
            directory.path().to_owned(),
            uqm_engine::World::new().activity_control(),
            Default::default(),
            Default::default(),
        );
        let mut observer = Handle(owner.clone());
        let renderer = Renderer::new();
        let invocation = ShipSpinInvocation::new(1);
        observer.checkpoint(&CheckpointView::ShipSpinStarted(invocation));
        observer.ship_spin_frame(&CheckpointView::ShipSpinPlaying(invocation), &renderer);
        observer.ship_spin_frame(
            &CheckpointView::ShipSpinTerminal {
                invocation,
                outcome: ShipSpinOutcome::Cancelled,
            },
            &renderer,
        );
        observer.ship_spin_frame(
            &CheckpointView::ShipSpinPickerRestored(invocation),
            &renderer,
        );
        assert_eq!(owner.terminal_class(), None);
        assert!(!directory.path().join("captures").exists());
    }

    #[test]
    fn ship_spin_capture_requires_checkpoint_instead_of_input_admission() {
        for (when, condition) in [
            ("ship_spin_playing", CaptureWhen::ShipSpinPlaying),
            ("ship_spin_completed", CaptureWhen::ShipSpinCompleted),
            (
                "ship_spin_picker_restored",
                CaptureWhen::ShipSpinPickerRestored,
            ),
        ] {
            let source = format!(
                r#"{{"version":1,"name":"spin-capture","budgets":{{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60}},"steps":[{{"action":"capture","label":"spin","when":"{when}"}},{{"action":"finish"}}]}}"#
            );
            let script = validate_script(
                parse_script(source.as_bytes(), "spin.json").unwrap(),
                "spin.json",
            )
            .unwrap();
            let config = SchedulerConfig {
                actions: script.steps(),
                transitions: &[],
            };
            let state = SchedulerState {
                step_index: 0,
                phase: ActionPhase::WaitingForInput,
                state_version: 0,
                capture_generation: CaptureGeneration(0),
                terminal: None,
            };
            let step = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
            assert!(step.effects.arm_capture.is_none());
            assert_eq!(step.new_state, state);
            let unrelated = if condition == CaptureWhen::ShipSpinPlaying {
                CaptureWhen::ShipSpinCompleted
            } else {
                CaptureWhen::ShipSpinPlaying
            };
            assert!(scheduler_reduce(
                &state,
                &config,
                SchedulerEvent::CaptureCheckpoint(unrelated)
            )
            .effects
            .is_empty());
            let armed = scheduler_reduce(
                &state,
                &config,
                SchedulerEvent::CaptureCheckpoint(condition),
            );
            assert_eq!(armed.effects.arm_capture, Some(CaptureGeneration(1)));
            assert_eq!(armed.new_state.step_index, 0);
            let captured = scheduler_reduce(
                &armed.new_state,
                &config,
                SchedulerEvent::CommittedPresent {
                    generation: CaptureGeneration(1),
                },
            );
            assert_eq!(
                captured.effects.complete_capture,
                Some(CaptureGeneration(1))
            );
            assert_eq!(captured.new_state.step_index, 1);
        }
    }

    #[test]
    fn ship_spin_capture_reports_restore_after_player_exit_or_natural_end() {
        use CheckpointView::*;
        for completed in [ShipSpinOutcome::Cancelled, ShipSpinOutcome::Natural] {
            let mut spin = SpinCapture::default();
            let stale = ShipSpinInvocation::new(1);
            let live = ShipSpinInvocation::new(1);
            spin.observe(&ShipSpinStarted(stale));
            spin.observe(&ShipSpinStarted(live));
            assert_eq!(
                spin.observe(&ShipSpinPickerRestored(live)),
                None,
                "no terminal"
            );
            assert_eq!(
                spin.observe(&ShipSpinTerminal {
                    invocation: stale,
                    outcome: completed
                }),
                None,
                "a superseded invocation cannot complete the live picker"
            );
            assert_eq!(
                spin.observe(&ShipSpinPlaying(live)),
                Some((CaptureWhen::ShipSpinPlaying, live))
            );
            assert_eq!(
                spin.observe(&ShipSpinTerminal {
                    invocation: live,
                    outcome: completed
                }),
                Some((CaptureWhen::ShipSpinCompleted, live)),
                "{completed:?}"
            );
            assert_eq!(spin.observe(&ShipSpinPickerRestored(stale)), None);
            assert_eq!(
                spin.observe(&ShipSpinPickerRestored(live)),
                Some((CaptureWhen::ShipSpinPickerRestored, live))
            );
            assert_eq!(spin.observe(&ShipSpinPickerRestored(live)), None);
        }
    }

    #[test]
    fn ship_spin_capture_ignores_restore_after_other_terminals_and_picker_exit() {
        use CheckpointView::*;
        for outcome in [
            ShipSpinOutcome::Interrupted,
            ShipSpinOutcome::Unavailable,
            ShipSpinOutcome::NotVideo,
        ] {
            let mut spin = SpinCapture::default();
            let live = ShipSpinInvocation::new(1);
            spin.observe(&ShipSpinStarted(live));
            assert_eq!(
                spin.observe(&ShipSpinTerminal {
                    invocation: live,
                    outcome
                }),
                None,
                "{outcome:?}"
            );
            assert_eq!(spin.observe(&ShipSpinPickerRestored(live)), None);
        }
        let mut spin = SpinCapture::default();
        let live = ShipSpinInvocation::new(1);
        spin.observe(&ShipSpinStarted(live));
        spin.observe(&ShipSpinTerminal {
            invocation: live,
            outcome: ShipSpinOutcome::Cancelled,
        });
        spin.observe(&ShipSpinPickerRetired(live));
        assert_eq!(
            spin.observe(&ShipSpinPickerRestored(live)),
            None,
            "picker exit before the restore report"
        );
    }
}
