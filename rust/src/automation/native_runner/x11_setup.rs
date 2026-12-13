//! Stage the inputs shared by the Linux X11 child and its controller.

use super::{
    fresh_nonce, parse_script, read_regular_file_nofollow_bounded, validate_script,
    write_bytes_atomic_noclobber, write_json_atomic, NativeAcceptancePolicy,
    NativeWindowConfigFile, NativeWindowRuntimeContract, NATIVE_WINDOW_CONFIG_SCHEMA,
};
use crate::automation::native_checkpoint::NativeCheckpointPlan;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_ROUTE_BYTES: u64 = 1024 * 1024;
pub(super) const ROUTE_FILE: &str = "x11-route.json";
pub(super) const CONFIG_FILE: &str = "native-window-proof.json";

pub(super) fn load_plan(
    route: &Path,
    runtime_contract: NativeWindowRuntimeContract,
) -> Result<(Vec<u8>, NativeCheckpointPlan), String> {
    let source = read_regular_file_nofollow_bounded(route, MAX_ROUTE_BYTES)?;
    let route_name = route.to_str().ok_or("X11 route path is not UTF-8")?;
    let script = parse_script(&source, route_name)
        .and_then(|doc| validate_script(doc, route_name))
        .map_err(|error| format!("validate X11 route: {error}"))?;
    runtime_contract.admit(&script)?;
    let plan = NativeCheckpointPlan::derive(&source, &script)?;
    if plan.linked_floors || plan.expects_quit {
        return Err(
            "X11 controller requires staged checkpoints without linked floors or expect_quit"
                .into(),
        );
    }
    Ok((source, plan))
}

pub(super) fn prepare(
    route: &Path,
    output: &Path,
    runtime_contract: NativeWindowRuntimeContract,
) -> Result<PathBuf, String> {
    if !route.is_absolute() || !output.is_absolute() {
        return Err("X11 route and output paths must be absolute".to_string());
    }
    let (source, _) = load_plan(route, runtime_contract)?;
    let config = NativeWindowConfigFile {
        schema: NATIVE_WINDOW_CONFIG_SCHEMA.to_string(),
        nonce: fresh_nonce()?,
        client_bounds: runtime_contract.expected_client_bounds,
        runtime_contract,
        // The child requires valid values in the shared wire schema. This
        // controller does not use the macOS linked-playable floors.
        acceptance_policy: NativeAcceptancePolicy {
            stable_presentation_floor: 1,
            playable_presentation_floor: 2,
            battle_frame_floor: 1,
        },
    };
    fs::create_dir(output)
        .map_err(|error| format!("create fresh X11 output {}: {error}", output.display()))?;
    let parent = output.parent().ok_or("X11 output has no parent")?;
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("sync X11 output parent {}: {error}", parent.display()))?;
    let receipts = super::x11_receipt::receipt_directory(output);
    fs::create_dir(&receipts)
        .map_err(|error| format!("create X11 receipts {}: {error}", receipts.display()))?;
    write_bytes_atomic_noclobber(&output.join(ROUTE_FILE), &source)?;
    let config_path = output.join(CONFIG_FILE);
    write_json_atomic(&config_path, &config)?;
    Ok(config_path)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::automation::native_window::NativeInventoryLimits;
    use crate::automation::NativeWindowBounds;

    pub(in crate::automation::native_runner) const ROUTE: &[u8] = br#"{"version":1,"name":"x11-test","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"one"},{"action":"finish"}]}"#;

    pub(in crate::automation::native_runner) fn contract() -> NativeWindowRuntimeContract {
        NativeWindowRuntimeContract {
            expected_input_ticks: None,
            capture_timeout_ms: 200,
            capture_kill_grace_ms: 100,
            observer_timeout_ms: 400,
            observer_kill_grace_ms: 100,
            acknowledgement_timeout_ms: 1100,
            outer_child_timeout_ms: 2000,
            outer_child_kill_grace_ms: 100,
            child_stdout_budget_bytes: 1024,
            child_stderr_budget_bytes: 1024,
            observer_response_budget_bytes: 1024,
            capture_budget_bytes: 1024,
            content_expansion_budget_bytes: 1024,
            inventory_limits: NativeInventoryLimits {
                member_count: 64,
                member_bytes: 4096,
                aggregate_bytes: 8192,
                path_bytes: 64,
                aggregate_path_bytes: 8192,
            },
            expected_client_bounds: NativeWindowBounds {
                x: 80,
                y: 48,
                width: 1280,
                height: 960,
            },
        }
    }

    #[test]
    fn stages_exact_route_and_child_config_without_overwrite() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("route.json");
        fs::write(&source, ROUTE).unwrap();
        let output = root.path().join("fresh");
        let config_path = prepare(&source, &output, contract()).unwrap();
        let config_bytes = fs::read(&config_path).unwrap();
        let config: NativeWindowConfigFile = serde_json::from_slice(&config_bytes).unwrap();
        assert_eq!(config.schema, NATIVE_WINDOW_CONFIG_SCHEMA);
        assert_eq!(config.runtime_contract, contract());
        assert_eq!(config.client_bounds, contract().expected_client_bounds);
        assert_eq!(config.nonce.len(), 64);
        assert!(config
            .nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert!(config.acceptance_policy.is_valid());
        assert_eq!(fs::read(output.join(ROUTE_FILE)).unwrap(), ROUTE);
        assert!(super::super::x11_receipt::receipt_directory(&output).is_dir());
        assert!(prepare(&source, &output, contract()).is_err());
        assert_eq!(fs::read(&config_path).unwrap(), config_bytes);
    }

    #[test]
    fn rejects_bad_contract_or_route_before_creating_output() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("route.json");
        let output = root.path().join("not-created");
        fs::write(&source, ROUTE).unwrap();
        let mut bad = contract();
        bad.capture_timeout_ms = 0;
        assert!(prepare(&source, &output, bad).is_err());
        assert!(!output.exists());
        fs::write(&source, b"{}").unwrap();
        assert!(prepare(&source, &output, contract()).is_err());
        assert!(!output.exists());
    }
}
