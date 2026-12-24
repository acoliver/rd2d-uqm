//! Final trace and teardown receipt of a run.

use super::*;

impl AutomationObserver {
    /// Finalize the automation run after production subsystem teardown.
    ///
    /// In inactive mode this preserves the game result. Active mode durably
    /// publishes the ordered trace and teardown receipt before returning the
    /// terminal-aware process status. Evidence failures are fatal.
    pub fn finalize(&self, game_result: i32) -> Result<i32, String> {
        self.run.close()?;
        self.retire_restore_observation();
        // Clear any pending fixture request before runtime finalization:
        // the single fixture is one-shot per script, so an unconsumed queue
        // must never leak into another script.
        self.planet_side_fixtures.lock().clear();

        let terminal = {
            let mut inner = self.inner.lock();
            self.reject_unobserved_player_input(&mut inner);
            if self.terminal_class().is_none() {
                self.settle_exit_without_terminal(&mut inner);
            }
            inner.save_capture = None;
            inner.armed_capture_label = None;
            self.ui.take_response_request();
            self.write_terminal_trace(&inner);
            self.terminal_class()
        };

        let status = active_automation_status(terminal, game_result)?;
        if let Some(journal) = &self.parity {
            journal
                .lock()
                .flush()
                .map_err(|error| format!("cannot finalize parity journal: {error}"))?;
        }
        self.publish_final_trace()?;
        if let Some(report) = uqm_engine::threading::loop_timing::take_presentation_source_report()?
        {
            crate::automation::artifact::write_durable(
                &self.output_root,
                "presentation-source",
                "log",
                report.as_bytes(),
            )
            .map_err(|error| format!("cannot publish presentation source report: {error}"))?;
        }
        self.publish_teardown(terminal, game_result, status)?;
        Ok(status)
    }

    pub(super) fn publish_final_trace(&self) -> Result<(), String> {
        if self.native_trace.is_some() {
            self.write_native_trace(true)
                .map_err(|error| format!("cannot finalize native trace: {error}"))?;
            #[cfg(feature = "debug-process")]
            crate::automation::native_window::publish_final_native_window_presentation(self)?;
        } else {
            let mut trace = Vec::new();
            self.run
                .commit
                .publish_all(&mut trace)
                .map_err(|error| format!("cannot publish ordered automation trace: {error}"))?;
            crate::automation::artifact::write_durable(&self.output_root, "trace", "jsonl", &trace)
                .map_err(|error| format!("cannot durably publish automation trace: {error}"))?;
        }

        Ok(())
    }

    pub(super) fn publish_teardown(
        &self,
        terminal: Option<TerminalClass>,
        game_result: i32,
        status: i32,
    ) -> Result<(), String> {
        let teardown = crate::automation::lifecycle::TeardownReceipt {
            schema: "uqm-teardown-v1".into(),
            terminal,
            game_status: game_result,
            process_status: status,
            runtime_finalized: true,
            runtime_deactivated: true,
            callbacks_quiescent: true,
            trace_durable: true,
        };
        crate::automation::lifecycle::write_teardown_receipt(&self.output_root, &teardown)
            .map_err(|error| format!("cannot durably publish teardown receipt: {error}"))?;

        Ok(())
    }
}
