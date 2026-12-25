//! Player input and battle progress as recorded in the trace.

use super::{NativeWindowProofError, NativeWindowSemanticSnapshot};

pub fn native_window_trace_semantic_snapshot(
    records: &[crate::automation::trace::TraceRecord],
) -> Result<NativeWindowSemanticSnapshot, NativeWindowProofError> {
    SemanticScan::default().finish(records)
}

/// Resumable form of [`native_window_trace_semantic_snapshot`].
///
/// A snapshot depends only on the records it has already passed, apart from one
/// record of lookahead that pairs each observed player input with its accepted
/// input. The scan therefore keeps its position and counters between calls on a
/// growing trace instead of replaying every earlier record.
#[derive(Debug, Clone, Default)]
pub(crate) struct SemanticScan {
    index: usize,
    accepted_player_inputs: u64,
    verified_battle_frames: u64,
    /// Records examined over the scan's lifetime, kept across restarts.
    #[cfg(test)]
    visits: u64,
}

impl SemanticScan {
    /// Forget all progress, for a trace whose earlier records changed or a
    /// shorter prefix than the one already scanned.
    pub(crate) fn restart(&mut self) {
        *self = Self {
            #[cfg(test)]
            visits: self.visits,
            ..Self::default()
        };
    }

    #[cfg(test)]
    pub(crate) const fn visits(&self) -> u64 {
        self.visits
    }

    /// Scan every record of `records`, the whole current prefix, and return
    /// its snapshot. An observed input at the end, still waiting for its
    /// accepted input, is a receipt error exactly as in a one-shot scan.
    pub(crate) fn finish(
        &mut self,
        records: &[crate::automation::trace::TraceRecord],
    ) -> Result<NativeWindowSemanticSnapshot, NativeWindowProofError> {
        if !self.advance(records)? {
            return Err(NativeWindowProofError::Receipt);
        }
        Ok(NativeWindowSemanticSnapshot {
            trace_record_count: records
                .len()
                .try_into()
                .map_err(|_| NativeWindowProofError::Receipt)?,
            accepted_player_inputs: self.accepted_player_inputs,
            verified_battle_frames: self.verified_battle_frames,
        })
    }

    /// Scan forward through `records`. Returns false when the last record is an
    /// observed input whose accepted input is not in `records` yet; the scan
    /// then stays on that record so a longer prefix resumes there.
    pub(crate) fn advance(
        &mut self,
        records: &[crate::automation::trace::TraceRecord],
    ) -> Result<bool, NativeWindowProofError> {
        if self.index > records.len() {
            self.restart();
        }
        while let Some(record) = records.get(self.index) {
            #[cfg(test)]
            {
                self.visits += 1;
            }
            let Some(label) = record.label.as_deref() else {
                self.index += 1;
                continue;
            };
            if label.starts_with("player_input_observed:") {
                let Some(accepted) = records.get(self.index + 1) else {
                    // Fail on a malformed observed record before waiting.
                    parse_player_input_observed(record, label)?;
                    return Ok(false);
                };
                self.accept_observed_input(record, label, accepted)?;
                self.index += 2;
                continue;
            }
            if label.starts_with("player_input") {
                return Err(NativeWindowProofError::Receipt);
            }
            self.count_battle_frames(record, label)?;
            self.index += 1;
        }
        Ok(true)
    }

    fn accept_observed_input(
        &mut self,
        record: &crate::automation::trace::TraceRecord,
        label: &str,
        accepted: &crate::automation::trace::TraceRecord,
    ) -> Result<(), NativeWindowProofError> {
        let observed = parse_player_input_observed(record, label)?;
        let accepted_label = accepted
            .label
            .as_deref()
            .ok_or(NativeWindowProofError::Receipt)?;
        let (accepted_key, accepted_value) = parse_player_input(accepted, accepted_label)?;
        if observed.0 != accepted_key
            || observed.1 != accepted_value
            || observed.1 != observed.2
            || (observed.1 == 0 && observed.3 != 0)
        {
            return Err(NativeWindowProofError::Receipt);
        }
        self.accepted_player_inputs = self
            .accepted_player_inputs
            .checked_add(u64::from(observed.3))
            .ok_or(NativeWindowProofError::Receipt)?;
        Ok(())
    }

    fn count_battle_frames(
        &mut self,
        record: &crate::automation::trace::TraceRecord,
        label: &str,
    ) -> Result<(), NativeWindowProofError> {
        if label.starts_with("battle_frames_reached:") {
            let values = label
                .strip_prefix("battle_frames_reached:count=")
                .ok_or(NativeWindowProofError::Receipt)?;
            let (actual_value, minimum_value) = values
                .split_once(":minimum=")
                .ok_or(NativeWindowProofError::Receipt)?;
            let actual = actual_value
                .parse::<u64>()
                .map_err(|_| NativeWindowProofError::Receipt)?;
            let minimum = minimum_value
                .parse::<u64>()
                .map_err(|_| NativeWindowProofError::Receipt)?;
            if record.kind != crate::automation::trace::RecordKind::SemanticAssertion
                || actual.to_string() != actual_value
                || minimum.to_string() != minimum_value
                || minimum == 0
                || actual < minimum
            {
                return Err(NativeWindowProofError::Receipt);
            }
            self.verified_battle_frames = self.verified_battle_frames.max(actual);
        }
        if label.starts_with("battle_frames_verified:") {
            let value = label
                .strip_prefix("battle_frames_verified:count=")
                .ok_or(NativeWindowProofError::Receipt)?;
            let parsed = value
                .parse::<u64>()
                .map_err(|_| NativeWindowProofError::Receipt)?;
            if record.kind != crate::automation::trace::RecordKind::SemanticAssertion
                || parsed.to_string() != value
            {
                return Err(NativeWindowProofError::Receipt);
            }
            self.verified_battle_frames = self.verified_battle_frames.max(parsed);
        }
        Ok(())
    }
}

fn parse_player_input_observed<'a>(
    record: &crate::automation::trace::TraceRecord,
    label: &'a str,
) -> Result<(&'a str, u8, u8, u8), NativeWindowProofError> {
    let fields = label
        .strip_prefix("player_input_observed:key=")
        .ok_or(NativeWindowProofError::Receipt)?;
    let (key, fields) = fields
        .split_once(":intended=")
        .ok_or(NativeWindowProofError::Receipt)?;
    let (intended, fields) = fields
        .split_once(":current=")
        .ok_or(NativeWindowProofError::Receipt)?;
    let (current, pulsed) = fields
        .split_once(":pulsed=")
        .ok_or(NativeWindowProofError::Receipt)?;
    if record.kind != crate::automation::trace::RecordKind::SemanticAssertion
        || !valid_player_key(key)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok((
        key,
        parse_binary_field(intended)?,
        parse_binary_field(current)?,
        parse_binary_field(pulsed)?,
    ))
}

fn parse_player_input<'a>(
    record: &crate::automation::trace::TraceRecord,
    label: &'a str,
) -> Result<(&'a str, u8), NativeWindowProofError> {
    let fields = label
        .strip_prefix("player_input:key=")
        .ok_or(NativeWindowProofError::Receipt)?;
    let (key, value) = fields
        .split_once(":value=")
        .ok_or(NativeWindowProofError::Receipt)?;
    if record.kind != crate::automation::trace::RecordKind::SemanticAssertion
        || !valid_player_key(key)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok((key, parse_binary_field(value)?))
}

fn parse_binary_field(value: &str) -> Result<u8, NativeWindowProofError> {
    match value {
        "0" => Ok(0),
        "1" => Ok(1),
        _ => Err(NativeWindowProofError::Receipt),
    }
}

fn valid_player_key(key: &str) -> bool {
    matches!(
        key,
        "Thrust" | "Down" | "Left" | "Right" | "Weapon" | "Special" | "Escape"
    )
}
