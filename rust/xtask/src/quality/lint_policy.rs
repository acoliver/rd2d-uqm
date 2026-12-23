//! Lint-policy enforcement for the workspace.
//!
//! `rust/xtask/quality-baseline.toml` (protected with `rust/xtask/`) records
//! a per-site inventory of lint suppressions that may appear in Rust
//! sources. Every workspace package manifest other than the root
//! `rust/Cargo.toml` must carry exactly `[lints] workspace = true`, and
//! every `#[allow(...)]` / `#[expect(...)]` suppression must match the
//! inventory exactly. This keeps crate manifests (which become ordinary paths) from
//! quietly weakening the workspace lint policy.

use std::collections::BTreeMap;
use std::fs;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::str::Chars;

/// Read the `[lint_policy] sites` inventory: inline tables with
/// `path`, `lint` and `count` keys, keyed by (relative path, lint).
fn allowed_sites(root: &Path) -> Result<BTreeMap<(String, String), u64>, String> {
    let path = root.join("rust/xtask/quality-baseline.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    parse_sites(&document).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse_sites(
    document: &toml_edit::DocumentMut,
) -> Result<BTreeMap<(String, String), u64>, String> {
    let policy = document
        .get("lint_policy")
        .and_then(toml_edit::Item::as_table)
        .ok_or("missing [lint_policy] sites")?;
    let array = policy
        .get("sites")
        .and_then(toml_edit::Item::as_array)
        .ok_or("[lint_policy] sites is missing or not an array")?;
    let mut sites = BTreeMap::new();
    for value in array {
        let table = value
            .as_inline_table()
            .ok_or("[lint_policy] sites entries must be inline tables")?;
        let (path, lint, count) = parse_site(table)?;
        if sites.insert((path.clone(), lint.clone()), count).is_some() {
            return Err(format!("duplicate [lint_policy] site for {path} {lint}"));
        }
    }
    Ok(sites)
}

fn parse_site(table: &toml_edit::InlineTable) -> Result<(String, String, u64), String> {
    let mut path = None;
    let mut lint = None;
    let mut count = None;
    for (key, value) in table {
        match key {
            "path" => set_once(&mut path, key, || site_string(key, value))?,
            "lint" => set_once(&mut lint, key, || site_string(key, value))?,
            "count" => set_once(&mut count, key, || site_count(value))?,
            _ => return Err(format!("unknown key {key} in [lint_policy] site")),
        }
    }
    let (Some(path), Some(lint), Some(count)) = (path, lint, count) else {
        return Err("[lint_policy] site is missing path, lint or count".to_string());
    };
    if path.is_empty() || lint.is_empty() {
        return Err("[lint_policy] site path and lint must not be empty".to_string());
    }
    Ok((path, lint, count))
}

fn set_once<T>(
    slot: &mut Option<T>,
    key: &str,
    parse: impl FnOnce() -> Result<T, String>,
) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate {key} in [lint_policy] site"));
    }
    *slot = Some(parse()?);
    Ok(())
}

fn site_string(key: &str, value: &toml_edit::Value) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("site {key} must be a string"))
}

fn site_count(value: &toml_edit::Value) -> Result<u64, String> {
    let count = value.as_integer().ok_or("site count must be an integer")?;
    let count = u64::try_from(count).map_err(|_| "site count must be non-negative")?;
    if count == 0 {
        return Err("site count must be at least 1".to_string());
    }
    Ok(count)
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
                return Err(format!(
                    "{}:{}: malformed section header: {raw}",
                    path.display(),
                    index + 1
                ));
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
            // Generated and build output (tempdir fixtures under target/,
            // extracted archives) is not source: never scan it, and never
            // fail on files another process is deleting from it.
            if entry.file_name() == "target" {
                continue;
            }
            collect_rs_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Strip line comments, block comments and string literals so attribute
/// scanning never mistakes sample text for real attributes.
pub(super) fn strip_non_code(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => skip_line_comment(&mut chars, &mut out),
            '/' if chars.peek() == Some(&'*') => skip_block_comment(&mut chars, &mut out),
            '"' => skip_string_literal(&mut chars, &mut out),
            _ => out.push(c),
        }
    }
    out
}

// The skippers consume the rest of a comment or string, copying only its
// newlines to `out`.

fn skip_line_comment(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
    if chars.any(|c| c == '\n') {
        out.push('\n');
    }
}

/// Starts at the `*` of the opening `/*`; block comments nest.
fn skip_block_comment(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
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

fn skip_string_literal(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let _ = chars.next();
            }
            '"' => break,
            '\n' => out.push('\n'),
            _ => {}
        }
    }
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
        && arg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some(arg.to_string());
    }
    None
}

pub(super) fn count_attribute_lints(source: &str) -> BTreeMap<String, u64> {
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let cleaned = strip_non_code(source);
    let mut pos = 0usize;
    while let Some(idx) = cleaned[pos..].find('#') {
        let start = pos + idx;
        let Some((name, inner_start)) = attribute_opening(&cleaned, start) else {
            pos = start + 1;
            continue;
        };
        let Some(end) = closing_paren(&cleaned, inner_start) else {
            break;
        };
        for lint in attribute_lints(name, &cleaned[inner_start..end]) {
            *counts.entry(lint).or_default() += 1;
        }
        pos = end + 1;
    }
    counts
}

/// Recognize `#[name(` or `#![name(` at `hash` for the attributes that can
/// suppress lints, returning the name and where its arguments begin.
fn attribute_opening(code: &str, hash: usize) -> Option<(&'static str, usize)> {
    let after_hash = &code[hash + 1..];
    let rest = after_hash
        .strip_prefix('!')
        .unwrap_or(after_hash)
        .strip_prefix('[')?;
    let name = ["allow", "expect", "cfg_attr"].into_iter().find(|name| {
        rest.strip_prefix(name)
            .is_some_and(|tail| tail.starts_with('('))
    })?;
    Some((name, code.len() - rest.len() + name.len() + 1))
}

/// Find the `)` that closes the parenthesis opened just before `from`.
fn closing_paren(code: &str, from: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (offset, c) in code[from..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(from + offset),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The lints suppressed by the arguments of an `allow`, `expect` or
/// `cfg_attr` attribute.
fn attribute_lints(name: &str, inner: &str) -> Vec<String> {
    if name != "cfg_attr" {
        return listed_lints(inner);
    }
    split_args(inner)
        .get(1)
        .and_then(|arg| {
            arg.strip_prefix("allow(")
                .or_else(|| arg.strip_prefix("expect("))
        })
        .and_then(|rest| rest.strip_suffix(')'))
        .map(listed_lints)
        .unwrap_or_default()
}

fn listed_lints(list: &str) -> Vec<String> {
    split_args(list)
        .iter()
        .filter_map(|arg| lint_name(arg))
        .collect()
}

fn rel_path(root: &Path, file: &Path) -> Result<String, String> {
    file.strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .map_err(|_| format!("{}: not under {}", file.display(), root.display()))
}

fn check_suppression_inventory(
    root: &Path,
    files: &[PathBuf],
    allowed: &BTreeMap<(String, String), u64>,
) -> Result<(), String> {
    let mut actual: BTreeMap<(String, String), u64> = BTreeMap::new();
    for file in files {
        let source = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let rel = rel_path(root, file)?;
        for (lint, count) in count_attribute_lints(&source) {
            *actual.entry((rel.clone(), lint)).or_default() += count;
        }
    }
    for ((rel, lint), count) in &actual {
        match allowed.get(&(rel.clone(), lint.clone())) {
            None => {
                return Err(format!(
                    "{rel}: suppression of {lint} is not in rust/xtask/quality-baseline.toml [lint_policy] sites"
                ));
            }
            Some(want) if count > want => {
                return Err(format!(
                    "{rel}: {count} suppressions of {lint}, inventory allows {want}"
                ));
            }
            _ => {}
        }
    }
    for ((rel, lint), want) in allowed {
        let got = actual
            .get(&(rel.clone(), lint.clone()))
            .copied()
            .unwrap_or(0);
        if got < *want {
            return Err(format!(
                "{rel}: stale [lint_policy] sites entry for {lint}: inventory count {want}, actual count {got}"
            ));
        }
    }
    Ok(())
}

pub fn check(root: &Path) -> Result<(), String> {
    let allowed = allowed_sites(root)?;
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
    check_suppression_inventory(root, &files, &allowed)?;
    Ok(())
}
