//! Which window a native publication claims, and how the observer holds it to
//! that claim.
//!
//! Three identities stay apart. The engine `WindowToken` is opaque and only
//! says that two events belong to one owned window. The OS identity is the id
//! the window server uses (the macOS window number, an X11 XID, a Win32
//! HWND), which is what the observer and the capture tool see. The legacy
//! `sdl_window_id` only exists in sealed SDL-era bundles and is read, never
//! written.

use super::files::is_lower_hex;
use super::{
    NativeWindowChildState, ObservedNativeWindow, COMMITTED_NATIVE_WINDOW_STATE_SCHEMA,
    COMMITTED_WINDOW_STATE_SCHEMA, NATIVE_WINDOW_STATE_SCHEMA,
};
use serde::{Deserialize, Serialize};

/// The window server's own id for the game's window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum NativeOsWindow {
    /// `NSWindow.windowNumber`, which is the CoreGraphics window number.
    MacosWindowNumber(u32),
    X11(u64),
    Win32(u64),
    /// Wayland has no global window id; capture is bound to the compositor.
    Wayland,
}

impl NativeOsWindow {
    /// The identity the display reports as a bare number on this OS. Zero
    /// means the platform did not know it, which is `None` except on Linux,
    /// where an owned window without an XID is a Wayland surface.
    #[must_use]
    pub fn from_platform_number(number: u32) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            Some(if number == 0 {
                Self::Wayland
            } else {
                Self::X11(u64::from(number))
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let id = (number != 0).then_some(number)?;
            #[cfg(target_os = "macos")]
            return Some(Self::MacosWindowNumber(id));
            #[cfg(not(target_os = "macos"))]
            return Some(Self::Win32(u64::from(id)));
        }
    }

    /// The id an observer on the same OS can compare, if the kind has one.
    #[must_use]
    pub fn observable_id(self) -> Option<u64> {
        match self {
            Self::MacosWindowNumber(id) => Some(u64::from(id)),
            Self::X11(id) | Self::Win32(id) => Some(id),
            Self::Wayland => None,
        }
    }

    fn is_valid(self) -> bool {
        self.observable_id() != Some(0)
    }
}

/// Whether a state's identity fields are the ones its schema allows.
pub(super) fn state_identity_is_valid(state: &NativeWindowChildState) -> bool {
    let has_prefix = state
        .trace_prefix
        .as_ref()
        .is_some_and(|prefix| prefix.byte_length > 0 && is_lower_hex(&prefix.sha256, 64));
    let legacy_id = state.sdl_window_id.is_some_and(|id| id != 0);
    match state.schema.as_str() {
        NATIVE_WINDOW_STATE_SCHEMA => {
            state.trace_prefix.is_none()
                && legacy_id
                && state.window_token.is_none()
                && state.os_window.is_none()
        }
        COMMITTED_WINDOW_STATE_SCHEMA => {
            has_prefix && legacy_id && state.window_token.is_none() && state.os_window.is_none()
        }
        COMMITTED_NATIVE_WINDOW_STATE_SCHEMA => {
            has_prefix
                && state.sdl_window_id.is_none()
                && state.window_token.is_some_and(|token| token != 0)
                && state.os_window.is_some_and(NativeOsWindow::is_valid)
        }
        _ => false,
    }
}

/// The OS window of the display's own window: the number the platform
/// reported, or on macOS the window server's window at the published client
/// geometry for this PID when the platform does not know its own number.
///
/// # Errors
///
/// No identity could be established, or the geometry matched several windows.
#[cfg(feature = "debug-process")]
pub(super) fn resolve_os_window(
    platform_number: u32,
    pid: u32,
    client: (i32, i32, u32, u32),
) -> Result<NativeOsWindow, String> {
    if let Some(window) = NativeOsWindow::from_platform_number(platform_number) {
        return Ok(window);
    }
    #[cfg(target_os = "macos")]
    {
        let number = uqm_platform::macos::window_number_at(pid, client).map_err(|error| {
            format!("bind the native window by PID {pid} and {client:?}: {error}")
        })?;
        Ok(NativeOsWindow::MacosWindowNumber(number))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pid, client);
        Err("the display reported no OS window identity".to_string())
    }
}

/// The window id the observer should look for: the one it is already bound
/// to, else the one the publication claims.
///
/// # Errors
///
/// A publication that claims a different window than the bound one.
pub(crate) fn expected_window_id(
    bound: Option<u64>,
    state: &NativeWindowChildState,
) -> Result<Option<u64>, String> {
    let claimed = state.os_window.and_then(NativeOsWindow::observable_id);
    match (bound, claimed) {
        (Some(bound), Some(claimed)) if bound != claimed => Err(format!(
            "native publication claims OS window {claimed} but the proof is bound to {bound}"
        )),
        (bound, claimed) => Ok(bound.or(claimed)),
    }
}

/// The OS window a publication claims must be the window the observer found.
///
/// # Errors
///
/// A claimed OS window other than the observed one.
pub(crate) fn verify_claimed_window(
    state: &NativeWindowChildState,
    observed: &ObservedNativeWindow,
) -> Result<(), String> {
    if let Some(claimed) = state.os_window {
        match claimed.observable_id() {
            Some(id) if id == observed.window_id => {}
            Some(id) => {
                return Err(format!(
                    "native publication claims OS window {id} but the observer found {}",
                    observed.window_id
                ))
            }
            None => {
                return Err(
                    "native publication claims a compositor-bound window but a window-server window was observed"
                        .to_string(),
                )
            }
        }
    }
    Ok(())
}

/// The published client rectangle must lie inside the observed window, or a
/// crop of the OS capture would not be the frame the game published.
///
/// # Errors
///
/// A client rectangle the observed window does not contain.
pub(crate) fn verify_client_crop(
    state: &NativeWindowChildState,
    observed: &ObservedNativeWindow,
) -> Result<(), String> {
    if !observed.os_bounds.contains(state.client_bounds) {
        return Err(format!(
            "observed window bounds {:?} do not contain the published client bounds {:?}",
            observed.os_bounds, state.client_bounds
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::native_window::{
        NativeTracePrefix, NativeWindowBounds, NativeWindowSemanticSnapshot,
    };

    /// Both observer checks, in the order the runner makes them.
    fn verify_state_matches_observed(
        state: &NativeWindowChildState,
        observed: &ObservedNativeWindow,
    ) -> Result<(), String> {
        verify_claimed_window(state, observed)?;
        verify_client_crop(state, observed)
    }

    fn bounds(x: i32, y: i32, width: u32, height: u32) -> NativeWindowBounds {
        NativeWindowBounds {
            x,
            y,
            width,
            height,
        }
    }

    fn v3(token: u64, os_window: NativeOsWindow) -> NativeWindowChildState {
        NativeWindowChildState {
            schema: COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string(),
            nonce: "a".repeat(64),
            pid: 42,
            sdl_window_id: None,
            window_token: Some(token),
            os_window: Some(os_window),
            committed_presentation: 3,
            shown: true,
            requested_client_bounds: bounds(80, 48, 640, 480),
            client_bounds: bounds(80, 48, 640, 480),
            semantic: NativeWindowSemanticSnapshot {
                trace_record_count: 1,
                accepted_player_inputs: 0,
                verified_battle_frames: 0,
            },
            trace_prefix: Some(NativeTracePrefix {
                byte_length: 10,
                sha256: "b".repeat(64),
            }),
        }
    }

    fn observed(window_id: u64, os_bounds: NativeWindowBounds) -> ObservedNativeWindow {
        ObservedNativeWindow {
            window_id,
            os_bounds,
            visible: true,
            minimized: false,
        }
    }

    #[test]
    fn sdl_era_publications_still_read_and_validate_under_their_original_schema() {
        let v1 = r#"{"schema":"uqm-native-window-state-v1","nonce":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","pid":9,"sdl_window_id":17,"committed_presentation":4,"shown":true,"requested_client_bounds":{"x":80,"y":48,"width":640,"height":480},"client_bounds":{"x":80,"y":48,"width":640,"height":480},"semantic":{"trace_record_count":1,"accepted_player_inputs":0,"verified_battle_frames":0}}"#;
        let state: NativeWindowChildState = serde_json::from_str(v1).unwrap();
        assert_eq!(state.sdl_window_id, Some(17));
        assert!(state_identity_is_valid(&state));
        let v2 = v1.replace("state-v1", "state-v2").replace(
            r#""semantic""#,
            &format!(
                r#""trace_prefix":{{"byte_length":10,"sha256":"{}"}},"semantic""#,
                "b".repeat(64)
            ),
        );
        let state: NativeWindowChildState = serde_json::from_str(&v2).unwrap();
        assert!(state_identity_is_valid(&state));
        assert_eq!(state.os_window, None);
    }

    #[test]
    fn a_v3_publication_round_trips_with_token_and_os_window_but_no_sdl_id() {
        let state = v3(5, NativeOsWindow::MacosWindowNumber(1234));
        assert!(state_identity_is_valid(&state));
        let text = serde_json::to_string(&state).unwrap();
        assert!(!text.contains("sdl_window_id"), "{text}");
        assert!(text.contains(r#""window_token":5"#), "{text}");
        assert!(
            text.contains(r#""os_window":{"kind":"macos_window_number","id":1234}"#),
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<NativeWindowChildState>(&text).unwrap(),
            state
        );
        let wayland = serde_json::to_string(&v3(5, NativeOsWindow::Wayland)).unwrap();
        assert!(
            wayland.contains(r#""os_window":{"kind":"wayland"}"#),
            "{wayland}"
        );
    }

    #[test]
    fn forged_or_mixed_identity_fields_are_rejected_for_every_schema() {
        let good = v3(5, NativeOsWindow::MacosWindowNumber(1234));
        let mut zero_token = good.clone();
        zero_token.window_token = Some(0);
        let mut no_token = good.clone();
        no_token.window_token = None;
        let mut no_os_window = good.clone();
        no_os_window.os_window = None;
        let mut zero_os_window = good.clone();
        zero_os_window.os_window = Some(NativeOsWindow::MacosWindowNumber(0));
        let mut zero_xid = good.clone();
        zero_xid.os_window = Some(NativeOsWindow::X11(0));
        let mut sdl_id_on_v3 = good.clone();
        sdl_id_on_v3.sdl_window_id = Some(3);
        let mut no_prefix = good.clone();
        no_prefix.trace_prefix = None;
        let mut token_on_v2 = good.clone();
        token_on_v2.schema = COMMITTED_WINDOW_STATE_SCHEMA.to_string();
        token_on_v2.sdl_window_id = Some(3);
        let mut os_window_on_v2 = token_on_v2.clone();
        os_window_on_v2.window_token = None;
        let mut os_window_on_v1 = os_window_on_v2.clone();
        os_window_on_v1.schema = NATIVE_WINDOW_STATE_SCHEMA.to_string();
        os_window_on_v1.trace_prefix = None;
        let mut zero_sdl_id = os_window_on_v1.clone();
        zero_sdl_id.os_window = None;
        zero_sdl_id.sdl_window_id = Some(0);
        for (name, forged) in [
            ("zero token", zero_token),
            ("missing token", no_token),
            ("missing os window", no_os_window),
            ("zero os window", zero_os_window),
            ("zero xid", zero_xid),
            ("sdl id on v3", sdl_id_on_v3),
            ("v3 without prefix", no_prefix),
            ("token on v2", token_on_v2),
            ("os window on v2", os_window_on_v2),
            ("os window on v1", os_window_on_v1),
            ("zero sdl id", zero_sdl_id),
        ] {
            assert!(!state_identity_is_valid(&forged), "{name} was accepted");
        }
    }

    #[test]
    fn a_publication_for_another_window_than_the_observed_one_is_rejected() {
        let client = bounds(80, 48, 640, 480);
        let state = v3(5, NativeOsWindow::MacosWindowNumber(1234));
        assert_eq!(
            verify_state_matches_observed(&state, &observed(1234, client)),
            Ok(())
        );
        let wrong = verify_state_matches_observed(&state, &observed(1235, client)).unwrap_err();
        assert!(wrong.contains("claims OS window 1234"), "{wrong}");
        let wayland = v3(5, NativeOsWindow::Wayland);
        assert!(verify_state_matches_observed(&wayland, &observed(1234, client)).is_err());
    }

    #[test]
    fn legacy_publications_claim_no_os_window_so_only_the_crop_is_checked() {
        let mut legacy = v3(5, NativeOsWindow::MacosWindowNumber(1));
        legacy.schema = COMMITTED_WINDOW_STATE_SCHEMA.to_string();
        legacy.window_token = None;
        legacy.os_window = None;
        legacy.sdl_window_id = Some(17);
        assert_eq!(
            verify_state_matches_observed(&legacy, &observed(9999, bounds(80, 48, 640, 480))),
            Ok(())
        );
    }

    #[test]
    fn a_client_rectangle_outside_the_observed_window_is_a_bad_crop() {
        let state = v3(5, NativeOsWindow::MacosWindowNumber(1234));
        for os_bounds in [
            bounds(81, 48, 640, 480),
            bounds(80, 48, 639, 480),
            bounds(80, 49, 640, 480),
            bounds(0, 0, 100, 100),
        ] {
            let error = verify_state_matches_observed(&state, &observed(1234, os_bounds))
                .expect_err("a window that cannot hold the client must fail");
            assert!(error.contains("do not contain"), "{error}");
        }
        // A frame around the client is fine: the crop is inside it.
        assert_eq!(
            verify_state_matches_observed(&state, &observed(1234, bounds(70, 20, 660, 520))),
            Ok(())
        );
    }

    #[test]
    fn the_observer_target_is_the_bound_window_or_else_the_claimed_one() {
        let state = v3(5, NativeOsWindow::MacosWindowNumber(1234));
        assert_eq!(expected_window_id(None, &state), Ok(Some(1234)));
        assert_eq!(expected_window_id(Some(1234), &state), Ok(Some(1234)));
        assert!(expected_window_id(Some(77), &state).is_err());
        let mut legacy = state.clone();
        legacy.os_window = None;
        assert_eq!(expected_window_id(Some(77), &legacy), Ok(Some(77)));
        assert_eq!(expected_window_id(None, &legacy), Ok(None));
        assert_eq!(
            expected_window_id(None, &v3(5, NativeOsWindow::Wayland)),
            Ok(None)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_platform_number_is_the_macos_window_number_and_zero_is_unknown() {
        assert_eq!(
            NativeOsWindow::from_platform_number(321),
            Some(NativeOsWindow::MacosWindowNumber(321))
        );
        assert_eq!(NativeOsWindow::from_platform_number(0), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_platform_number_is_an_xid_and_zero_is_a_wayland_surface() {
        assert_eq!(
            NativeOsWindow::from_platform_number(321),
            Some(NativeOsWindow::X11(321))
        );
        assert_eq!(
            NativeOsWindow::from_platform_number(0),
            Some(NativeOsWindow::Wayland)
        );
    }
}
