//! Checks a complete acceptance bundle.

use super::config_snapshots::{validate_config_lifecycle, validate_retained_native_config};
use super::files::read_relative_regular_nofollow_bounded;
use super::handshake::read_native_window_state;
use super::inventory::native_acceptance_inventory;
use super::linked_build::validate_linked_build_receipt_bundle;
use super::retained::{retained_content_root, validate_retained_addons, validate_retained_input};
use super::semantic_scan::native_window_trace_semantic_snapshot;
use super::window_bundle::validate_native_window_bundle;
use super::{
    provenance, retained, NativeAcceptanceManifest, NativeRetainedInput, NativeScreenshotStage,
    NativeWindowAck, NativeWindowProofError, NativeWindowPublication, NATIVE_ACCEPTANCE_SCHEMA,
    NATIVE_WINDOW_ACK_SCHEMA,
};
use sha2::{Digest, Sha256};
use std::path::Path;

fn recording_inventory_consistency(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    validate_config_lifecycle(root, manifest.runtime_contract.inventory_limits)?;
    let maximum_byte_length = manifest.runtime_contract.inventory_limits.member_bytes;
    let retained_files =
        native_acceptance_inventory(root, manifest.runtime_contract.inventory_limits)?;
    if retained_files.is_empty() || manifest.retained_files != retained_files {
        return Err(NativeWindowProofError::Receipt);
    }
    validate_retained_native_config(
        root,
        &manifest.retained_files,
        &manifest.child.process,
        Some(manifest.window.binding.client_bounds),
        manifest.runtime_contract,
        manifest.acceptance_policy,
    )?;
    retained::verify_retained_executable(
        root,
        &manifest.executable,
        &manifest.child.process,
        maximum_byte_length,
    )?;
    let source = validate_retained_input(root, &manifest.script, maximum_byte_length)?;
    retained::verify_retained_input(root, &manifest.content_package, maximum_byte_length)?;
    validate_retained_addons(
        root,
        &manifest.command,
        &manifest.retained_files,
        maximum_byte_length,
    )?;
    retained::validate_checkpoint_plan(&source, manifest)
}

fn recorded_provenance_consistency(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    let content_parent = retained_content_root(
        root,
        &manifest.content_package,
        &manifest.retained_files,
        manifest.runtime_contract.inventory_limits.member_bytes,
    )?;
    provenance::validate_command_paths(
        &manifest.command,
        &manifest.executable,
        &manifest.script,
        &content_parent,
    )
}

fn child_terminal_publications(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    if manifest.publications.is_empty() {
        return Err(NativeWindowProofError::Receipt);
    }
    let mut previous_publication: Option<&NativeWindowPublication> = None;
    for publication in &manifest.publications {
        let state = &publication.state;
        let acknowledgement = &publication.acknowledgement;
        if !state.has_valid_schema()
            || state.nonce != manifest.child.process.nonce
            || state.pid != manifest.child.process.pid
            || !state.shown
            || state.requested_client_bounds != manifest.window.binding.client_bounds
            || state.client_bounds.width == 0
            || state.client_bounds.height == 0
            || acknowledgement.schema != NATIVE_WINDOW_ACK_SCHEMA
            || acknowledgement.nonce != state.nonce
            || acknowledgement.committed_presentation != state.committed_presentation
        {
            return Err(NativeWindowProofError::Receipt);
        }
        if let Some(previous) = previous_publication {
            if state.committed_presentation <= previous.state.committed_presentation
                || state.semantic.trace_record_count < previous.state.semantic.trace_record_count
                || state.semantic.accepted_player_inputs
                    < previous.state.semantic.accepted_player_inputs
                || state.semantic.verified_battle_frames
                    < previous.state.semantic.verified_battle_frames
            {
                return Err(NativeWindowProofError::Receipt);
            }
        }
        previous_publication = Some(publication);
    }
    Ok(())
}

fn publication_observation_correlation(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    publications_match_observations(manifest)?;
    observations_have_one_publication(manifest)?;
    screenshots_have_one_publication(manifest)?;
    playable_is_first_eligible(manifest)
}

fn publications_match_observations(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    for publication in &manifest.publications {
        let matching: Vec<_> = manifest
            .window
            .observations
            .iter()
            .filter(|observation| {
                publication.state.committed_presentation == observation.committed_presentation
            })
            .collect();
        if publication.state.committed_presentation < manifest.window.first_visible_presentation {
            if !matching.is_empty() {
                return Err(NativeWindowProofError::Receipt);
            }
        } else if matching.len() > 1
            || (matching.len() == 1
                && (publication.state.client_bounds != matching[0].binding.client_bounds
                    || publication.state.semantic != matching[0].semantic))
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    Ok(())
}

fn observations_have_one_publication(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    for observation in &manifest.window.observations {
        let matching: Vec<_> = manifest
            .publications
            .iter()
            .filter(|publication| {
                publication.state.committed_presentation == observation.committed_presentation
            })
            .collect();
        if matching.len() != 1
            || matching[0].state.client_bounds != observation.binding.client_bounds
            || matching[0].state.semantic != observation.semantic
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    Ok(())
}

fn screenshots_have_one_publication(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    for screenshot in &manifest.window.screenshots {
        let publications: Vec<_> = manifest
            .publications
            .iter()
            .filter(|publication| {
                publication.state.committed_presentation == screenshot.committed_presentation
            })
            .collect();
        if publications.len() != 1
            || publications[0].state.semantic != screenshot.post_capture_observation.semantic
            || publications[0].state.client_bounds
                != screenshot.post_capture_observation.binding.client_bounds
            || publications[0].acknowledgement.committed_presentation
                != screenshot.post_capture_observation.committed_presentation
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    Ok(())
}

fn playable_is_first_eligible(
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    if manifest
        .window
        .checkpoint_plan
        .as_ref()
        .is_some_and(|plan| !plan.linked_floors)
    {
        return Ok(());
    }
    let playable = manifest
        .window
        .screenshots
        .iter()
        .find(|screenshot| screenshot.stage == NativeScreenshotStage::Playable)
        .ok_or(NativeWindowProofError::Receipt)?;
    let first_eligible = manifest.publications.iter().find(|publication| {
        publication
            .state
            .committed_presentation
            .checked_sub(manifest.window.first_visible_presentation)
            .is_some_and(|post_visible| {
                post_visible >= manifest.acceptance_policy.playable_presentation_floor
                    && publication.state.semantic.accepted_player_inputs > 0
                    && publication.state.semantic.verified_battle_frames
                        >= manifest.acceptance_policy.battle_frame_floor
            })
    });
    if first_eligible.map(|publication| publication.state.committed_presentation)
        != Some(playable.committed_presentation)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

fn trace_recording_consistency(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<Vec<crate::automation::trace::TraceRecord>, NativeWindowProofError> {
    let bytes = read_relative_regular_nofollow_bounded(
        root,
        Path::new(&manifest.trace_path),
        manifest.runtime_contract.inventory_limits.member_bytes,
    )
    .map_err(|_| NativeWindowProofError::Receipt)?;
    if bytes.is_empty()
        || !bytes.ends_with(b"\n")
        || bytes.len() as u64 != manifest.trace_byte_length
        || format!("{:x}", Sha256::digest(&bytes)) != manifest.trace_sha256
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let records =
        super::super::native_trace::parse_committed_trace(&bytes, &manifest.publications)?;
    if records.first().map(|record| &record.kind)
        != Some(&crate::automation::trace::RecordKind::RunStart)
        || records.last().map(|record| &record.kind)
            != Some(&crate::automation::trace::RecordKind::RunEnd)
        || records
            .last()
            .and_then(|record| record.terminal_reason.as_deref())
            != Some("success")
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(records)
}

fn child_terminal_recording_state(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    let final_observation = manifest
        .window
        .observations
        .last()
        .ok_or(NativeWindowProofError::Receipt)?;
    let state = read_native_window_state(
        &root.join("automation/native-window-state.json"),
        &manifest.window.binding.process.nonce,
        manifest.window.binding.process.pid,
        manifest.window.binding.client_bounds,
    )
    .map_err(|_| NativeWindowProofError::Receipt)?;
    if state.committed_presentation < final_observation.committed_presentation
        || state.semantic.trace_record_count < final_observation.semantic.trace_record_count
        || state.semantic.accepted_player_inputs < final_observation.semantic.accepted_player_inputs
        || state.semantic.verified_battle_frames < final_observation.semantic.verified_battle_frames
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let ack_bytes = validate_retained_input(
        root,
        &NativeRetainedInput {
            relative_path: "automation/native-window-ack.json".to_string(),
            byte_length: manifest
                .retained_files
                .iter()
                .find(|file| file.relative_path == "automation/native-window-ack.json")
                .map(|file| file.byte_length)
                .ok_or(NativeWindowProofError::Receipt)?,
            sha256: manifest
                .retained_files
                .iter()
                .find(|file| file.relative_path == "automation/native-window-ack.json")
                .map(|file| file.sha256.clone())
                .ok_or(NativeWindowProofError::Receipt)?,
        },
        manifest.runtime_contract.inventory_limits.member_bytes,
    )?
    .to_owned();
    let ack: NativeWindowAck =
        serde_json::from_slice(&ack_bytes).map_err(|_| NativeWindowProofError::Receipt)?;
    if ack.schema != NATIVE_WINDOW_ACK_SCHEMA
        || ack.nonce != manifest.window.binding.process.nonce
        || ack.committed_presentation != state.committed_presentation
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let final_publication = manifest
        .publications
        .last()
        .ok_or(NativeWindowProofError::Receipt)?;
    if final_publication.state != state || final_publication.acknowledgement != ack {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

fn valid_acceptance_command_environment(manifest: &NativeAcceptanceManifest) -> bool {
    super::super::native_addons::command_addons(&manifest.command).is_ok()
        && !manifest.command[0].ends_with("/cargo")
        && !manifest.command[0].ends_with("/sh")
        && !manifest.command[0].ends_with("/bash")
        && acceptance_environment_is_valid(&manifest.environment)
}

/// The child ran with a cleared environment, so a current bundle records
/// none. A bundle sealed under SDL recorded its one audio-driver setting and
/// stays readable.
pub(super) fn acceptance_environment_is_valid(
    environment: &std::collections::BTreeMap<String, String>,
) -> bool {
    environment.is_empty()
        || (environment.len() == 1
            && environment.get("SDL_AUDIODRIVER").map(String::as_str) == Some("dummy"))
}

fn valid_acceptance_child_contract(manifest: &NativeAcceptanceManifest) -> bool {
    manifest.child.exit_code == Some(0)
        && manifest.child.signal.is_none()
        && !manifest.child.term_sent
        && !manifest.child.kill_sent
        && manifest.child.output_drained
        && manifest.child.initial_process_group_empty
        && manifest.child.config_root_removed
        && manifest.child.materialized_content_removed
        && manifest.child.process == manifest.window.binding.process
}

pub(super) fn validate_recorded_semantics(
    manifest: &NativeAcceptanceManifest,
    records: &[crate::automation::trace::TraceRecord],
) -> Result<(), NativeWindowProofError> {
    for publication in &manifest.publications {
        let count: usize = publication
            .state
            .semantic
            .trace_record_count
            .try_into()
            .map_err(|_| NativeWindowProofError::Receipt)?;
        if count > records.len()
            || native_window_trace_semantic_snapshot(&records[..count])?
                != publication.state.semantic
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    for observation in &manifest.window.observations {
        let count: usize = observation
            .semantic
            .trace_record_count
            .try_into()
            .map_err(|_| NativeWindowProofError::Receipt)?;
        if count > records.len()
            || native_window_trace_semantic_snapshot(&records[..count])? != observation.semantic
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    super::super::native_checkpoint::validate_correlations(manifest, records)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    let final_semantic = native_window_trace_semantic_snapshot(records)?;
    let final_publication = manifest
        .publications
        .last()
        .ok_or(NativeWindowProofError::Receipt)?;
    if final_semantic.accepted_player_inputs
        != final_publication.state.semantic.accepted_player_inputs
        || final_semantic.verified_battle_frames
            != final_publication.state.semantic.verified_battle_frames
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

pub fn validate_native_acceptance_bundle(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    if manifest.schema != NATIVE_ACCEPTANCE_SCHEMA
        || !manifest.passed
        || manifest.execution_identity.real_uid == 0
        || manifest.execution_identity.real_uid != manifest.execution_identity.effective_uid
        || manifest.execution_identity.real_uid != manifest.execution_identity.launchd_manager_uid
        || manifest.execution_identity.launchd_manager_name != "Aqua"
        || !valid_acceptance_command_environment(manifest)
        || manifest.trace_path != "automation/trace.jsonl"
        || !valid_acceptance_child_contract(manifest)
        || !manifest.runtime_contract.has_valid_deadline_order()
        || !manifest.acceptance_policy.is_valid()
        || manifest.acceptance_policy != manifest.window.acceptance_policy
    {
        return Err(NativeWindowProofError::Receipt);
    }
    recording_inventory_consistency(root, manifest)?;
    validate_linked_build_receipt_bundle(root, manifest)?;
    recorded_provenance_consistency(root, manifest)?;
    validate_native_window_bundle(
        root,
        &manifest.window,
        manifest.runtime_contract.inventory_limits,
    )?;
    child_terminal_publications(manifest)?;
    publication_observation_correlation(manifest)?;
    child_terminal_recording_state(root, manifest)?;
    let records = trace_recording_consistency(root, manifest)?;
    validate_recorded_semantics(manifest, &records)
}
