use super::lint_policy;
use std::fs;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const ROOT_CARGO: &str = r#"[workspace]
members = ["xtask", "crates/*"]
resolver = "2"

[package]
name = "uqm"
version = "0.9.0"
edition = "2021"

[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"

[workspace.lints.clippy]
all = { level = "deny", priority = -1 }

[lints]
workspace = true
"#;

const MEMBER_CARGO: &str = r#"[package]
name = "uqm-example"
version = "0.9.0"
edition = "2021"

[lints]
workspace = true
"#;

const ALLOWLIST: &str = r#"allowed_lints = [
    "dead_code",
    "deprecated",
    "non_upper_case_globals",
    "clippy::type_complexity",
]
"#;

fn tree() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "rust/Cargo.toml", ROOT_CARGO);
    write(root, "rust/xtask/Cargo.toml", MEMBER_CARGO);
    write(root, "rust/crates/example/Cargo.toml", MEMBER_CARGO);
    write(
        root,
        "rust/xtask/quality-baseline.toml",
        &format!("layers = true\n\n[lint_policy]\n{ALLOWLIST}"),
    );
    write(root, "rust/crates/example/src/lib.rs", "#[allow(dead_code)]\nfn f() {}\n");
    directory
}

#[test]
fn lint_policy_accepts_a_matching_tree() {
    let directory = tree();
    lint_policy::check(directory.path()).unwrap();
}

#[test]
fn lint_policy_rejects_a_member_missing_workspace_lints() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/Cargo.toml",
        "[package]\nname = \"uqm-example\"\nversion = \"0.9.0\"\nedition = \"2021\"\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("crates/example/Cargo.toml"), "{error}");
}

#[test]
fn lint_policy_rejects_a_member_with_an_extra_lint_table() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/Cargo.toml",
        "[package]\nname = \"uqm-example\"\nversion = \"0.9.0\"\nedition = \"2021\"\n\n[lints]\nworkspace = true\n\n[lints.clippy]\nunwrap_used = \"allow\"\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("crates/example/Cargo.toml"), "{error}");
}

#[test]
fn lint_policy_rejects_workspace_false_in_a_member() {
    let directory = tree();
    write(
        directory.path(),
        "rust/xtask/Cargo.toml",
        "[package]\nname = \"uqm-xtask\"\nversion = \"0.9.0\"\nedition = \"2021\"\n\n[lints]\nworkspace = false\n",
    );
    assert!(lint_policy::check(directory.path()).is_err());
}

#[test]
fn lint_policy_rejects_an_unlisted_allow() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#[allow(clippy::unwrap_used)]\nfn f() {}\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("lib.rs"), "{error}");
    assert!(error.contains("clippy::unwrap_used"), "{error}");
}

#[test]
fn lint_policy_rejects_an_unlisted_expect_and_cfg_attr() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#![expect(clippy::unwrap_used)]\n#[cfg_attr(test, allow(dead_code))]\nfn f() {}\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("clippy::unwrap_used"), "{error}");
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#[cfg_attr(test, allow(clippy::unwrap_used))]\nfn f() {}\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("clippy::unwrap_used"), "{error}");
}

#[test]
fn lint_policy_accepts_listed_lints_in_every_form() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#![allow(\n    dead_code,\n    reason = \"fixture\"\n)]\n#[cfg_attr(test, allow(deprecated))]\n#[allow(clippy::type_complexity, non_upper_case_globals)]\nfn f() {}\n",
    );
    lint_policy::check(directory.path()).unwrap();
}

#[test]
fn lint_policy_ignores_attributes_in_comments_and_strings() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "// #[allow(clippy::unwrap_used)]\nconst S: &str = \"#[allow(clippy::unwrap_used)]\";\nfn f() {}\n",
    );
    lint_policy::check(directory.path()).unwrap();
}

#[test]
fn lint_policy_rejects_a_missing_allowlist() {
    let directory = tree();
    write(directory.path(), "rust/xtask/quality-baseline.toml", "layers = true\n");
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("quality-baseline.toml"), "{error}");
}

#[test]
fn lint_policy_passes_on_the_real_tree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("xtask is under rust/");
    lint_policy::check(root).unwrap();
}
