//! Lint-policy enforcement for the workspace.
//!
//! `rust/xtask/quality-baseline.toml` (protected with `rust/xtask/`) records
//! the set of lint suppressions that may appear in Rust sources. Every
//! workspace package manifest other than the root `rust/Cargo.toml` must
//! carry exactly `[lints] workspace = true`, and no `#[allow(...)]` /
//! `#[expect(...)]` attribute may name a clippy or rust lint outside that
//! allowlist. This keeps crate manifests (which become ordinary paths) from
//! quietly weakening the workspace lint policy.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Read the `[lint_policy] allowed_lints` array from the quality baseline.
fn allowed_lints(root: &Path) -> Result<BTreeSet<String>, String> {
    let path = root.join("rust/xtask/quality-baseline.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let Some(policy) = document
        .get("lint_policy")
        .and_then(toml_edit::Item::as_table)
    else {
        return Err(format!(
            "{}: missing [lint_policy] allowed_lints",
            path.display()
        ));
    };
    let Some(array) = policy
        .get("allowed_lints")
        .and_then(toml_edit::Item::as_array)
    else {
        return Err(format!(
            "{}: [lint_policy] allowed_lints is missing or not an array",
            path.display()
        ));
    };
    let mut lints = BTreeSet::new();
    for value in array {
        let Some(name) = value.as_str() else {
            return Err(format!(
                "{}: [lint_policy] allowed_lints entries must be strings",
                path.display()
            ));
        };
        lints.insert(name.to_string());
    }
    if lints.is_empty() {
        return Err(format!(
            "{}: [lint_policy] allowed_lints is empty",
            path.display()
        ));
    }
    Ok(lints)
}

fn section_header(line: &str) -> Option<&str> {
    line.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .filter(|name| !name.is_empty())
}

/// A package manifest must carry exactly `[lints]` with `workspace = true`
/// and no other lint table.
fn check_package_lints(path: &Path, contents: &str) -> Result<(), String> {
    let mut section: Option<String> = None;
    let mut saw_lints = false;
    let mut workspace_true = false;
    for (index, raw) in contents.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let Some(name) = section_header(line) else {
                return Err(format!("{}:{}: malformed section header: {raw}", path.display(), index + 1));
            };
            if name == "lints" {
                saw_lints = true;
            } else if name.starts_with("lints.") {
                return Err(format!(
                    "{}: only `[lints] workspace = true` is allowed, found table [{name}]",
                    path.display()
                ));
            }
            section = Some(name.to_string());
            continue;
        }
        if section.as_deref() == Some("lints") {
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!(
                    "{}:{}: expected `key = value` in [lints]: {raw}",
                    path.display(),
                    index + 1
                ));
            };
            let (key, value) = (key.trim(), value.trim());
            if key == "workspace" && value == "true" {
                workspace_true = true;
            } else {
                return Err(format!(
                    "{}: [lints] may only contain `workspace = true`, found `{key} = {value}`",
                    path.display()
                ));
            }
        }
    }
    if !saw_lints || !workspace_true {
        return Err(format!(
            "{}: package must contain exactly `[lints] workspace = true`",
            path.display()
        ));
    }
    Ok(())
}

fn collect_manifests(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut manifests = Vec::new();
    let mut stack = vec![root.join("rust")];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                if name != "target" {
                    stack.push(path);
                }
            } else if name == "Cargo.toml" {
                manifests.push(path);
            }
        }
    }
    manifests.sort();
    Ok(manifests)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Strip line comments, block comments and string literals so attribute
/// scanning never mistakes sample text for real attributes.
fn strip_non_code(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => {
                for c2 in chars.by_ref() {
                    if c2 == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut depth = 1;
                while depth > 0 {
                    match chars.next() {
                        Some('/') if chars.peek() == Some(&'*') => {
                            chars.next();
                            depth += 1;
                        }
                        Some('*') if chars.peek() == Some(&'/') => {
                            chars.next();
                            depth -= 1;
                        }
                        Some('\n') => out.push('\n'),
                        Some(_) => {}
                        None => break,
                    }
                }
            }
            '"' => {
                while let Some(c2) = chars.next() {
                    match c2 {
                        '\\' => {
                            let _ = chars.next();
                        }
                        '"' => break,
                        '\n' => out.push('\n'),
                        _ => {}
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Split `allow(...)` / `expect(...)` arguments on top-level commas,
/// preserving nested delimiters so nested calls stay intact.
fn split_args(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in inner.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

fn lint_name(arg: &str) -> Option<String> {
    // A lint path: bare identifier (rust lint) or `clippy::name` /
    // `rust::name`. Anything else (`reason = "..."`) is attribute metadata.
    let arg = arg.trim();
    let (head, tail) = arg.split_once("::").unwrap_or((arg, ""));
    if head == "clippy" || head == "rust" {
        return (!tail.is_empty()).then(|| arg.to_string());
    }
    if !arg.contains([' ', '=', '"', '(', ')'])
        && !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some(arg.to_string());
    }
    None
}

fn check_attribute_text(path: &Path, source: &str, allowed: &BTreeSet<String>) -> Result<(), String> {
    let cleaned = strip_non_code(source);
    let bytes = cleaned.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(idx) = cleaned[pos..].find('#') else { break };
        let start = pos + idx;
        let mut p = start + 1;
        if bytes.get(p) == Some(&b'!') {
            p += 1;
        }
        if bytes.get(p) != Some(&b'[') {
            pos = start + 1;
            continue;
        }
        p += 1;
        let rest = &cleaned[p..];
        let kind = if rest.starts_with("allow(") {
            Some(("allow", p + 6))
        } else if rest.starts_with("expect(") {
            Some(("expect", p + 7))
        } else if rest.starts_with("cfg_attr(") {
            Some(("cfg_attr", p + 9))
        } else {
            None
        };
        let Some((kind, inner_start)) = kind else {
            pos = start + 1;
            continue;
        };
        let mut depth = 0i32;
        let mut end = None;
        for (offset, c) in cleaned[inner_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    if depth == 0 {
                        end = Some(inner_start + offset);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        let inner = &cleaned[inner_start..end];
        let lints: Vec<String> = if kind == "cfg_attr" {
            match split_args(inner)
                .get(1)
                .and_then(|arg| {
                    arg.strip_prefix("allow(")
                        .or_else(|| arg.strip_prefix("expect("))
                })
                .and_then(|rest| rest.strip_suffix(')'))
            {
                Some(list) => split_args(list)
                    .into_iter()
                    .filter_map(|a| lint_name(&a))
                    .collect(),
                None => Vec::new(),
            }
        } else {
            split_args(inner)
                .into_iter()
                .filter_map(|a| lint_name(&a))
                .collect()
        };
        for lint in lints {
            if !allowed.contains(&lint) {
                return Err(format!(
                    "{}: {kind} attribute names lint {lint}, which is not in rust/xtask/quality-baseline.toml [lint_policy] allowed_lints",
                    path.display()
                ));
            }
        }
        pos = end + 1;
    }
    Ok(())
}

pub fn check(root: &Path) -> Result<(), String> {
    let allowed = allowed_lints(root)?;
    for manifest in collect_manifests(root)? {
        if manifest == root.join("rust/Cargo.toml") {
            continue;
        }
        let contents =
            fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
        check_package_lints(&manifest, &contents)?;
    }
    let mut files = Vec::new();
    collect_rs_files(&root.join("rust"), &mut files)?;
    files.sort();
    for file in &files {
        let source = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        check_attribute_text(file, &source, &allowed)?;
    }
    Ok(())
}
