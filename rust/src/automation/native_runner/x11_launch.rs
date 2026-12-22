//! Launch a pinned game in the caller's private X11 and PulseAudio session.

#[cfg(target_os = "linux")]
use super::write_json_atomic;
use super::x11_setup::{load_plan, CONFIG_FILE, ROUTE_FILE};
use super::{relative_regular_file_identity, NativeWindowConfigFile};
use crate::automation::native_checkpoint::NativeCheckpointPlan;
use crate::automation::NATIVE_WINDOW_CONFIG_SCHEMA;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

pub(super) struct RunInputs<'a> {
    pub(super) executable: &'a Path,
    pub(super) expected_sha256: &'a str,
    pub(super) content: &'a Path,
    pub(super) config_dir: &'a Path,
    pub(super) root: &'a Path,
}

pub(super) struct PreparedLaunch {
    // `root`, `executable_sha256` and `executable_length` are read only by
    // run_with, whose only caller is the cfg(target_os = "linux") run-x11 arm
    // of the acceptance entrypoint, so they follow that gate instead of being
    // dead code elsewhere. The admission test covers the same values through
    // the pinned-hash rejection and the argv it builds.
    #[cfg(target_os = "linux")]
    root: PathBuf,
    argv: Vec<OsString>,
    #[cfg(target_os = "linux")]
    executable_sha256: String,
    #[cfg(target_os = "linux")]
    executable_length: u64,
    pub(super) plan: NativeCheckpointPlan,
    // `config` and `receipts` are handed to x11_supervise only from the
    // Linux-gated run-x11 arm.
    #[cfg(target_os = "linux")]
    pub(super) config: NativeWindowConfigFile,
    pub(super) automation: PathBuf,
    #[cfg(target_os = "linux")]
    pub(super) receipts: PathBuf,
}

impl PreparedLaunch {
    pub(super) fn admit(inputs: RunInputs<'_>) -> Result<Self, String> {
        let receipts = check_inputs(&inputs)?;
        let (executable_length, executable_sha256) =
            check_executable(inputs.executable, inputs.expected_sha256)?;
        let config_file = inputs.root.join(CONFIG_FILE);
        let config = read_staged_config(&config_file)?;
        let route = inputs.root.join(ROUTE_FILE);
        let (_, plan) = load_plan(&route, config.runtime_contract)?;
        let automation = inputs.root.join("automation");
        let argv = build_argv(&inputs, &route, &automation, &config_file, &config);
        Ok(Self {
            #[cfg(target_os = "linux")]
            root: inputs.root.to_path_buf(),
            argv,
            #[cfg(target_os = "linux")]
            executable_sha256,
            #[cfg(target_os = "linux")]
            executable_length,
            plan,
            #[cfg(target_os = "linux")]
            config,
            automation,
            #[cfg(target_os = "linux")]
            receipts,
        })
    }

    // The only caller is the cfg(target_os = "linux") run-x11 arm of the
    // acceptance entrypoint, so the field readers and this method follow that
    // gate instead of being dead code on every other platform.
    #[cfg(target_os = "linux")]
    pub(super) fn run_with(
        &self,
        supervise: impl FnOnce(&mut Child, Instant) -> Result<(), String>,
    ) -> Result<(), String> {
        for name in ["DISPLAY", "PULSE_SERVER", "PULSE_SINK"] {
            if std::env::var_os(name).is_none_or(|value| value.is_empty()) {
                return Err(format!("private X11/PulseAudio session requires {name}"));
            }
        }
        fs::create_dir(&self.automation)
            .map_err(|e| format!("reserve fresh X11 automation output: {e}"))?;
        let argv: Vec<&str> = self
            .argv
            .iter()
            .map(|arg| arg.to_str().ok_or("X11 launch argv must be UTF-8"))
            .collect::<Result<_, _>>()?;
        write_json_atomic(
            &self.root.join("x11-launch.json"),
            &serde_json::json!({
                "argv": argv,
                "executable_length": self.executable_length,
                "executable_sha256": self.executable_sha256,
                "route_sha256": self.plan.source_sha256,
                "nonce": self.config.nonce,
            }),
        )?;
        let deadline = Instant::now()
            .checked_add(Duration::from_millis(
                self.config.runtime_contract.outer_child_timeout_ms,
            ))
            .ok_or("X11 outer child deadline overflows")?;
        let mut command = Command::new(&self.argv[0]);
        command
            .args(&self.argv[1..])
            .current_dir(&self.root)
            .stdin(Stdio::null());
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"UQM_") {
                command.env_remove(name);
            }
        }
        // The private Xvfb lane drives X11 explicitly: winit is told to use
        // its X11 backend and cannot pick a Wayland compositor by accident.
        command
            .env("WINIT_UNIX_BACKEND", "x11")
            .env_remove("WAYLAND_DISPLAY");
        let mut child = command
            .spawn()
            .map_err(|e| format!("spawn pinned X11 child: {e}"))?;
        let result = write_json_atomic(
            &self.root.join("x11-child.json"),
            &serde_json::json!({
                "pid": child.id(), "nonce": self.config.nonce,
            }),
        )
        .and_then(|()| supervise(&mut child, deadline));
        let status = match child.try_wait() {
            Ok(Some(status)) => Ok(status),
            _ => {
                let _ = child.kill();
                child.wait()
            }
        }
        .map_err(|e| format!("reap X11 child: {e}"))?;
        write_json_atomic(
            &self.root.join("x11-exit.json"),
            &serde_json::json!({
                "pid": child.id(), "status": status.code(), "verified": result.is_ok() && status.success(),
                "error": result.as_ref().err(),
            }),
        )?;
        result?;
        if !status.success() {
            return Err(format!("X11 child exited unsuccessfully: {status}"));
        }
        Ok(())
    }
}

fn check_inputs(inputs: &RunInputs<'_>) -> Result<PathBuf, String> {
    for path in [
        inputs.executable,
        inputs.content,
        inputs.config_dir,
        inputs.root,
    ] {
        if !path.is_absolute() {
            return Err(format!(
                "X11 launch requires an absolute path: {}",
                path.display()
            ));
        }
    }
    for path in [inputs.content, inputs.config_dir, inputs.root] {
        if !path.is_dir() {
            return Err(format!(
                "X11 launch directory is missing: {}",
                path.display()
            ));
        }
    }
    let receipts = super::x11_receipt::receipt_directory(inputs.root);
    if fs::read_dir(&receipts)
        .map_err(|e| format!("open X11 receipt directory: {e}"))?
        .next()
        .is_some()
    {
        return Err("X11 receipt directory is not empty".into());
    }
    Ok(receipts)
}

fn check_executable(executable: &Path, expected_sha256: &str) -> Result<(u64, String), String> {
    let (executable_length, executable_sha256) = relative_regular_file_identity(executable)?;
    if executable_length == 0 || executable_sha256 != expected_sha256 {
        return Err("X11 candidate does not match its pinned executable hash".into());
    }
    Ok((executable_length, executable_sha256))
}

fn read_staged_config(config_file: &Path) -> Result<NativeWindowConfigFile, String> {
    let config: NativeWindowConfigFile = serde_json::from_slice(
        &super::read_regular_file_nofollow_bounded(config_file, 65536)?,
    )
    .map_err(|e| format!("parse X11 proof config: {e}"))?;
    if config.schema != NATIVE_WINDOW_CONFIG_SCHEMA
        || config.client_bounds != config.runtime_contract.expected_client_bounds
        || !config.acceptance_policy.is_valid()
        || config.nonce.len() != 64
        || !config
            .nonce
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("invalid staged X11 proof config".into());
    }
    Ok(config)
}

fn build_argv(
    inputs: &RunInputs<'_>,
    route: &Path,
    automation: &Path,
    config_file: &Path,
    config: &NativeWindowConfigFile,
) -> Vec<OsString> {
    let bounds = config.client_bounds;
    vec![
        inputs.executable.as_os_str().to_owned(),
        option("--configdir=", inputs.config_dir),
        option("--contentdir=", inputs.content),
        "--windowed".into(),
        format!("--res={}x{}", bounds.width, bounds.height).into(),
        "--scale=none".into(),
        "--intro=3do".into(),
        option("--automation-script=", route),
        option("--automation-output=", automation),
        option("--native-window-proof=", config_file),
    ]
}

fn option(prefix: &str, path: &Path) -> OsString {
    let mut value = OsString::from(prefix);
    value.push(path);
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::native_runner::{sha256_hex, x11_setup};

    #[test]
    fn admission_binds_prepared_route_and_candidate_without_launching() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("route.json");
        let root = dir.path().join("fresh");
        let executable = dir.path().join("candidate");
        let candidate = b"fixture candidate";
        fs::write(&executable, candidate).unwrap();
        let digest = sha256_hex(candidate);
        fs::write(&source, x11_setup::tests::ROUTE).unwrap();
        x11_setup::prepare(&source, &root, x11_setup::tests::contract()).unwrap();
        let inputs = |expected_sha256| RunInputs {
            executable: &executable,
            expected_sha256,
            content: dir.path(),
            config_dir: dir.path(),
            root: &root,
        };
        assert!(PreparedLaunch::admit(inputs("wrong hash"))
            .err()
            .unwrap()
            .contains("pinned executable"));
        let launch = PreparedLaunch::admit(inputs(&digest)).unwrap();
        assert_eq!(launch.plan.checkpoints.len(), 1);
        assert_eq!(
            launch.plan.source_sha256,
            sha256_hex(x11_setup::tests::ROUTE)
        );
        // admit() re-hashed the candidate and rejected a wrong digest above;
        // the stored executable_sha256/executable_length fields are only read
        // by the Linux-gated run_with.
        assert!(launch.argv.contains(&"--windowed".into()));
        assert!(launch.argv.contains(&"--res=1280x960".into()));
        assert!(!launch.automation.exists());
        assert!(!root.join("x11-child.json").exists());
        fs::write(root.join(ROUTE_FILE), b"{}").unwrap();
        assert!(PreparedLaunch::admit(inputs(&digest)).is_err());
    }
}
