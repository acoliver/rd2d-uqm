use super::lint_policy;
use std::collections::BTreeMap;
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

const ALLOWLIST: &str = r#"sites = [
    { path = "rust/crates/example/src/lib.rs", lint = "dead_code", count = 1 },
]
"#;

fn sites_for(entries: &[(&str, &str, u64)]) -> String {
    let mut out = String::from("sites = [\n");
    for (path, lint, count) in entries {
        out.push_str(&format!(
            "    {{ path = \"{path}\", lint = \"{lint}\", count = {count} }},\n"
        ));
    }
    out.push_str("]\n");
    out
}

fn baseline_with(sites: &str) -> String {
    format!("layers = true\n\n[lint_policy]\n{sites}")
}

fn tree() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(root, "rust/Cargo.toml", ROOT_CARGO);
    write(root, "rust/xtask/Cargo.toml", MEMBER_CARGO);
    write(root, "rust/crates/example/Cargo.toml", MEMBER_CARGO);
    write(
        root,
        "rust/xtask/quality-baseline.toml",
        &baseline_with(ALLOWLIST),
    );
    write(
        root,
        "rust/crates/example/src/lib.rs",
        "#[allow(dead_code)]\nfn f() {}\n",
    );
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
        "rust/xtask/quality-baseline.toml",
        &baseline_with(&sites_for(&[
            ("rust/crates/example/src/lib.rs", "dead_code", 1),
            ("rust/crates/example/src/lib.rs", "deprecated", 1),
            (
                "rust/crates/example/src/lib.rs",
                "clippy::type_complexity",
                1,
            ),
            (
                "rust/crates/example/src/lib.rs",
                "non_upper_case_globals",
                1,
            ),
        ])),
    );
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
        "rust/xtask/quality-baseline.toml",
        &baseline_with(&sites_for(&[])),
    );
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
    write(
        directory.path(),
        "rust/xtask/quality-baseline.toml",
        "layers = true\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("quality-baseline.toml"), "{error}");
}

#[test]
fn lint_policy_rejects_a_new_site_of_a_listed_lint_in_an_unlisted_file() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/other.rs",
        "#[allow(dead_code)]\nfn g() {}\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("other.rs"), "{error}");
    assert!(error.contains("dead_code"), "{error}");
}

#[test]
fn lint_policy_rejects_an_extra_occurrence_in_a_listed_file() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#[allow(dead_code)]\nfn f() {}\n#[allow(dead_code)]\nfn g() {}\n",
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(error.contains("lib.rs"), "{error}");
    assert!(error.contains("dead_code"), "{error}");
}

#[test]
fn lint_policy_rejects_a_stale_higher_count() {
    let directory = tree();
    write(
        directory.path(),
        "rust/xtask/quality-baseline.toml",
        &baseline_with(&sites_for(&[(
            "rust/crates/example/src/lib.rs",
            "dead_code",
            2,
        )])),
    );
    let error = lint_policy::check(directory.path()).unwrap_err();
    assert!(
        error.contains("stale") || error.contains("count"),
        "{error}"
    );
}

#[test]
fn lint_policy_counts_allow_and_cfg_attr_as_separate_occurrences() {
    let directory = tree();
    write(
        directory.path(),
        "rust/crates/example/src/lib.rs",
        "#[allow(dead_code)]\n#[cfg_attr(test, allow(dead_code))]\nfn f() {}\n",
    );
    assert!(lint_policy::check(directory.path()).is_err());
}

#[test]
fn lint_policy_rejects_duplicate_and_zero_count_site_entries() {
    let directory = tree();
    write(
        directory.path(),
        "rust/xtask/quality-baseline.toml",
        &baseline_with(&sites_for(&[
            ("rust/crates/example/src/lib.rs", "dead_code", 1),
            ("rust/crates/example/src/lib.rs", "dead_code", 1),
        ])),
    );
    assert!(lint_policy::check(directory.path()).is_err());
    let directory = tree();
    write(
        directory.path(),
        "rust/xtask/quality-baseline.toml",
        &baseline_with(&sites_for(&[(
            "rust/crates/example/src/lib.rs",
            "dead_code",
            0,
        )])),
    );
    assert!(lint_policy::check(directory.path()).is_err());
}

fn baseline_error(baseline: &str) -> String {
    let directory = tree();
    let rel = "rust/xtask/quality-baseline.toml";
    write(directory.path(), rel, baseline);
    let error = lint_policy::check(directory.path()).unwrap_err();
    let prefix = format!("{}: ", directory.path().join(rel).display());
    error.strip_prefix(&prefix).expect(&error).to_string()
}

#[test]
fn lint_policy_reports_each_malformed_inventory() {
    for (sites, expected) in [
        ("", "[lint_policy] sites is missing or not an array"),
        (
            "sites = 1",
            "[lint_policy] sites is missing or not an array",
        ),
        (
            "sites = [1]",
            "[lint_policy] sites entries must be inline tables",
        ),
        ("sites = [{ path = 1 }]", "site path must be a string"),
        ("sites = [{ lint = 1 }]", "site lint must be a string"),
        (
            "sites = [{ count = \"1\" }]",
            "site count must be an integer",
        ),
        (
            "sites = [{ count = -1 }]",
            "site count must be non-negative",
        ),
        ("sites = [{ count = 0 }]", "site count must be at least 1"),
        (
            "sites = [{ extra = 1 }]",
            "unknown key extra in [lint_policy] site",
        ),
        (
            "sites = [{ lint = \"b\", count = 1 }]",
            "[lint_policy] site is missing path, lint or count",
        ),
        (
            "sites = [{ path = \"a\", count = 1 }]",
            "[lint_policy] site is missing path, lint or count",
        ),
        (
            "sites = [{ path = \"a\", lint = \"b\" }]",
            "[lint_policy] site is missing path, lint or count",
        ),
        (
            "sites = [{ path = \"\", lint = \"b\", count = 1 }]",
            "[lint_policy] site path and lint must not be empty",
        ),
        (
            "sites = [{ path = \"a\", lint = \"\", count = 1 }]",
            "[lint_policy] site path and lint must not be empty",
        ),
        (
            "sites = [{ path = \"a\", lint = \"b\", count = 1 }, { path = \"a\", lint = \"b\", count = 2 }]",
            "duplicate [lint_policy] site for a b",
        ),
    ] {
        let error = baseline_error(&baseline_with(sites));
        assert_eq!(error, expected, "{sites}");
    }
    assert_eq!(
        baseline_error("layers = true\n"),
        "missing [lint_policy] sites"
    );
}

#[test]
fn lint_policy_rejects_a_duplicate_site_key() {
    let error = baseline_error(&baseline_with("sites = [{ path = \"a\", path = \"b\" }]"));
    assert!(error.contains("duplicate key"), "{error}");
}

#[test]
fn lint_policy_strips_nested_block_comments() {
    assert_eq!(
        lint_policy::strip_non_code("a /* x /* y */ z */ b / c"),
        "a  b / c"
    );
}

#[test]
fn lint_policy_strips_a_string_with_an_escaped_quote() {
    assert_eq!(
        lint_policy::strip_non_code("a = \"x \\\" y\"; b"),
        "a = ; b"
    );
}

#[test]
fn lint_policy_keeps_newlines_of_stripped_text() {
    for (source, expected) in [
        ("a // c\nb /* d\ne */ f \"g\nh\" i\n", "a \nb \n f \n i\n"),
        ("a // unterminated", "a "),
        ("a /* unterminated\n", "a \n"),
        ("a \"unterminated\n", "a \n"),
        ("a \"escaped\\\nnewline\" b", "a  b"),
    ] {
        assert_eq!(lint_policy::strip_non_code(source), expected, "{source:?}");
    }
}

#[test]
fn lint_policy_counts_every_attribute_form() {
    let source = "#![allow(a)]\n#[allow(b, reason = \"r\")]\n#![expect(clippy::c)]\n\
        #[expect(d)]\n#![cfg_attr(test, allow(e))]\n\
        #[cfg_attr(all(test, unix), expect(rust::f, a))]\n\
        #[cfg_attr(test, derive(Debug))]\n#[derive(Clone)]\n# [allow(g)]\n\
        #[allow(unterminated\n";
    let expected: BTreeMap<String, u64> = [("a", 2), ("b", 1), ("clippy::c", 1), ("d", 1)]
        .into_iter()
        .chain([("e", 1), ("rust::f", 1)])
        .map(|(lint, count)| (lint.to_string(), count))
        .collect();
    assert_eq!(lint_policy::count_attribute_lints(source), expected);
}

#[test]
fn lint_policy_passes_on_the_real_tree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("xtask is under rust/");
    lint_policy::check(root).unwrap();
}
