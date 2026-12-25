//! What the running game records about each committed presentation.

#[cfg(feature = "debug-process")]
use super::handshake::{active_native_window_config, publish_native_window_state};
#[cfg(feature = "debug-process")]
use super::{
    identity, NativeWindowBounds, NativeWindowChildState, NativeWindowSemanticSnapshot,
    COMMITTED_NATIVE_WINDOW_STATE_SCHEMA,
};

#[cfg(feature = "debug-process")]
pub(crate) fn record_native_window_presentation(
    observer: &crate::automation::AutomationObserver,
    renderer: &uqm_engine::graphics::renderer::Renderer,
    committed_presentation: u64,
    boundary: bool,
) -> Result<(), String> {
    let Some(config) = active_native_window_config() else {
        return Ok(());
    };
    let Some((token, platform_window_number, (x, y, width, height))) =
        renderer.native_window(committed_presentation == 1)
    else {
        return Err("graphics state is unavailable for native-window proof".to_string());
    };
    let pid = std::process::id();
    let os_window =
        identity::resolve_os_window(platform_window_number, pid, (x, y, width, height))?;
    let (trace_record_count, accepted_player_inputs, verified_battle_frames) =
        observer.native_window_semantic_snapshot();
    let state = NativeWindowChildState {
        schema: COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string(),
        nonce: config.nonce.clone(),
        pid,
        sdl_window_id: None,
        window_token: Some(token.0),
        os_window: Some(os_window),
        committed_presentation,
        shown: true,
        requested_client_bounds: config.client_bounds,
        client_bounds: NativeWindowBounds {
            x,
            y,
            width,
            height,
        },
        semantic: NativeWindowSemanticSnapshot {
            trace_record_count,
            accepted_player_inputs,
            verified_battle_frames,
        },
        trace_prefix: Some(
            observer
                .native_trace_prefix()
                .ok_or("native trace journal is missing")?,
        ),
    };
    if boundary {
        publish_native_window_state(&state)?;
        *observer.pending_native_presentation.lock() = None;
    } else {
        *observer.pending_native_presentation.lock() = Some(state);
    }
    Ok(())
}

/// The frame a native-window proof captures for a held presentation: the
/// display's output-sized readback of the same committed generation, in place
/// of the logical frame, so the reference has the size of the OS capture it is
/// compared with. A display that has no output readback keeps its own frame
/// (the exact comparison with the OS capture then fails on size). A readback
/// that does not belong to the captured generation gets no frame, so the
/// capture fails visibly instead of comparing against the wrong pixels.
#[cfg(feature = "debug-process")]
pub(crate) fn native_proof_reference_frame(
    renderer: &uqm_engine::graphics::renderer::Renderer,
    frame: Option<uqm_engine::graphics::presented_frame::PresentedFrame>,
) -> Option<uqm_engine::graphics::presented_frame::PresentedFrame> {
    if active_native_window_config().is_none() {
        return frame;
    }
    let frame = frame?;
    let Some(readback) = renderer.read_back_output() else {
        return Some(frame);
    };
    match super::super::native_capture::held_reference_frame(&frame, readback) {
        Ok(reference) => Some(reference),
        Err(error) => {
            uqm_engine::logging::diagnostic(&format!(
                "NATIVE_PROOF: output readback rejected: {error}"
            ));
            None
        }
    }
}

#[cfg(feature = "debug-process")]
pub(crate) fn publish_final_native_window_presentation(
    observer: &crate::automation::AutomationObserver,
) -> Result<(), String> {
    // Graphics teardown has already happened. Publish the exact last recorded
    // frame, rather than querying a destroyed window or inventing a new frame.
    if let Some(state) = observer.pending_native_presentation.lock().take() {
        publish_native_window_state(&state)?;
    }
    Ok(())
}
