use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

// Cargo metadata includes target-specific and optional build dependencies.
const NATIVE_REGISTRY: &[&str] = &[
    "android-activity", // winit's Android GameActivity and text input glue
    "blake3",           // Real Disunity's optimized hash kernels
    "objc-sys",         // objc2's optional Objective-C exception bridge
    "oboe-sys",         // Android audio
    "wayland-backend",  // Wayland client and server logging shims
];
const BUILD_TOOLS: &[&str] = &["cc", "cmake", "bindgen", "cxx-build"];

#[derive(Deserialize)]
pub struct Metadata {
    pub packages: Vec<Package>,
    pub workspace_members: Vec<String>,
}
#[derive(Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub manifest_path: PathBuf,
    pub dependencies: Vec<Dependency>,
    pub targets: Vec<Target>,
    pub source: Option<String>,
    pub links: Option<String>,
}
#[derive(Deserialize)]
pub struct Dependency {
    pub name: String,
    pub kind: Option<String>,
    pub path: Option<PathBuf>,
}
#[derive(Deserialize)]
pub struct Target {
    pub kind: Vec<String>,
    pub src_path: PathBuf,
}

pub fn metadata(root: &Path) -> Result<Metadata, String> {
    let output = crate::quality::tool::output(
        Command::new(super::cargo())
            .current_dir(root.join("rust"))
            .args([
                "metadata",
                "--locked",
                "--all-features",
                "--format-version",
                "1",
            ]),
    )?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}
fn document(path: &Path) -> Result<toml_edit::DocumentMut, String> {
    fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .parse()
        .map_err(|e| format!("{}: {e}", path.display()))
}
fn forbidden_tables(doc: &toml_edit::DocumentMut) -> Result<(), String> {
    for key in ["patch", "replace", "source"] {
        if doc.contains_key(key) {
            return Err(format!("forbidden [{key}] table"));
        }
    }
    Ok(())
}
fn inspect_package(
    package: &Package,
    members: &BTreeSet<PathBuf>,
    rust: &Path,
    vendor: &Path,
    first_party: bool,
) -> Result<(), String> {
    if first_party {
        if package.links.is_some() {
            return Err(format!("{} declares links", package.name));
        }
        let manifest = document(&package.manifest_path)?;
        forbidden_tables(&manifest)?;
        if manifest["package"]["publish"].as_bool() != Some(false)
            || manifest["package"]["version"]
                .get("workspace")
                .and_then(toml_edit::Item::as_bool)
                != Some(true)
        {
            return Err(format!(
                "{} must inherit workspace version and set publish=false",
                package.name
            ));
        }
        for dependency in &package.dependencies {
            if BUILD_TOOLS.contains(&dependency.name.as_str()) {
                return Err(format!(
                    "{} directly depends on {}",
                    package.name, dependency.name
                ));
            }
            if let Some(path) = &dependency.path {
                // The pinned Real Disunity snapshot under vendor/ is a
                // third-party tree consumed through path
                // dependencies; it is not a workspace member.
                if path.starts_with(vendor) {
                    continue;
                }
                if !members.contains(&path.join("Cargo.toml")) {
                    return Err(format!("non-workspace path dependency {}", path.display()));
                }
            }
        }
        inspect_build_scripts(package, rust)?;
    } else if package
        .source
        .as_deref()
        .is_some_and(|s| s.starts_with("registry+"))
        && package.dependencies.iter().any(|d| {
            d.kind.as_deref() == Some("build")
                && ["cc", "cmake", "cxx-build"].contains(&d.name.as_str())
        })
        && !NATIVE_REGISTRY.contains(&package.name.as_str())
        && !["cmake", "cc"].contains(&package.name.as_str())
    {
        return Err(format!("unreviewed native registry crate {}", package.name));
    }
    Ok(())
}

fn inspect_build_scripts(package: &Package, rust: &Path) -> Result<(), String> {
    for target in &package.targets {
        if target.kind.iter().any(|k| k == "custom-build") {
            let path = target
                .src_path
                .strip_prefix(rust)
                .map_err(|e| e.to_string())?
                .to_string_lossy();
            return Err(format!("unapproved build script {path}"));
        }
    }
    Ok(())
}

/// Every tracked file. The hub extract is not a git checkout; fall back to a
/// filesystem walk so the policy still runs there.
fn tracked_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths: Vec<PathBuf> = Vec::new();
    match crate::quality::tool::output(
        Command::new("git")
            .current_dir(root)
            .args(["ls-files", "-z"]),
    ) {
        Ok(output) if output.status.success() => {
            for name in output.stdout.split(|b| *b == 0).filter(|b| !b.is_empty()) {
                let name = std::str::from_utf8(name).map_err(|e| e.to_string())?;
                paths.push(root.join(name));
            }
        }
        Ok(_) if std::env::var("HN_COMMIT").is_ok() => collect_files(root, &mut paths)?,
        Ok(output) => {
            return Err(format!(
                "git ls-files failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Err(_) if std::env::var("HN_COMMIT").is_ok() => collect_files(root, &mut paths)?,
        Err(error) => return Err(error),
    }
    Ok(paths)
}

fn check_manifest_locations(
    paths: Vec<PathBuf>,
    manifests: &BTreeSet<PathBuf>,
    vendor: &Path,
) -> Result<(), String> {
    for path in paths {
        if path.file_name().is_some_and(|n| n == "Cargo.toml") && !manifests.contains(&path) {
            // The pinned Real Disunity snapshot under vendor/ is a third-party
            // tree, not a workspace member; its manifests are read through the
            // rd2d path dependencies, not governed by this policy.
            if !path.starts_with(vendor) {
                return Err(format!(
                    "tracked manifest outside workspace: {}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

pub fn check(root: &Path) -> Result<(), String> {
    let rust = root.join("rust");
    let metadata = metadata(root)?;
    let ids: BTreeSet<_> = metadata.workspace_members.iter().collect();
    let manifests: BTreeSet<_> = metadata
        .packages
        .iter()
        .filter(|p| ids.contains(&p.id))
        .map(|p| p.manifest_path.clone())
        .collect();
    forbidden_tables(&document(&rust.join("Cargo.toml"))?)?;
    for path in [
        rust.join(".cargo/config.toml"),
        rust.join(".cargo/config"),
        root.join(".cargo/config.toml"),
        root.join(".cargo/config"),
    ] {
        if path.exists() {
            forbidden_tables(&document(&path)?)?;
        }
    }
    let vendor = root.join("vendor");
    check_manifest_locations(tracked_files(root)?, &manifests, &vendor)?;
    for package in &metadata.packages {
        inspect_package(
            package,
            &manifests,
            &rust,
            &vendor,
            ids.contains(&package.id),
        )?;
    }
    println!(
        "deps: {} workspace packages, {} resolved packages, native registry allowlist: {}",
        manifests.len(),
        metadata.packages.len(),
        NATIVE_REGISTRY.join(", ")
    );
    Ok(())
}

/// Lists the files of the gate's extracted copy, which has no Git index.
///
/// The runner keeps its temporary directory in the root of that copy, and
/// tests running at the same time delete folders from it during the walk.
pub(super) fn collect_files(root: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
    let runner_temporary = root.join(".hn-runner-tmp");
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in
            fs::read_dir(&directory).map_err(|error| format!("{}: {error}", directory.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            if file_type.is_file() {
                paths.push(path);
            } else if file_type.is_dir()
                && path != runner_temporary
                && !path
                    .file_name()
                    .is_some_and(|name| name == ".git" || name == "target")
            {
                pending.push(path);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_file_walk_keeps_nested_runner_named_directories() {
        let root = super::super::tool::fixture_directory();
        let runner = root.path().join(".hn-runner-tmp");
        let nested = root.path().join("nested/.hn-runner-tmp");
        fs::create_dir_all(&runner).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::write(runner.join("Cargo.toml"), "[package]\n").unwrap();
        fs::write(nested.join("Cargo.toml"), "[package]\n").unwrap();

        let mut paths = Vec::new();
        collect_files(root.path(), &mut paths).unwrap();

        assert!(!paths.contains(&runner.join("Cargo.toml")));
        assert!(paths.contains(&nested.join("Cargo.toml")));
    }
    #[test]
    fn patches_replacements_and_source_overrides_fail_even_if_empty() {
        for table in ["patch", "replace", "source"] {
            assert!(forbidden_tables(&format!("[{table}]\n").parse().unwrap()).is_err());
        }
        assert!(forbidden_tables(&"[dependencies]\nserde = \"1\"".parse().unwrap()).is_ok());
    }
    #[test]
    fn native_registry_compilers_need_review_but_transitive_build_tools_are_allowed() {
        let mut p = Package {
            id: "x".into(),
            name: "unreviewed-sys".into(),
            manifest_path: "external/Cargo.toml".into(),
            dependencies: vec![Dependency {
                name: "cc".into(),
                kind: Some("build".into()),
                path: None,
            }],
            targets: vec![],
            source: Some("registry+crates.io".into()),
            links: None,
        };
        assert!(inspect_package(
            &p,
            &BTreeSet::new(),
            Path::new("rust"),
            Path::new("vendor"),
            false
        )
        .is_err());
        p.name = "oboe-sys".into();
        assert!(inspect_package(
            &p,
            &BTreeSet::new(),
            Path::new("rust"),
            Path::new("vendor"),
            false
        )
        .is_ok());
        p.name = "cmake".into();
        assert!(inspect_package(
            &p,
            &BTreeSet::new(),
            Path::new("rust"),
            Path::new("vendor"),
            false
        )
        .is_ok());
    }
    #[test]
    fn workspace_dependency_policy_passes_current_tree() {
        check(&crate::cli::repository_root().unwrap()).unwrap();
    }

    #[test]
    fn first_party_manifests_dependencies_and_build_scripts_are_checked() {
        let root = super::super::tool::fixture_directory();
        let manifest = root.path().join("Cargo.toml");
        let valid = "[package]\nname=\"fixture\"\nversion.workspace=true\npublish=false\n";
        fs::write(&manifest, valid).unwrap();
        let members = BTreeSet::from([manifest.clone()]);
        let mut package = Package {
            id: "fixture".into(),
            name: "fixture".into(),
            manifest_path: manifest.clone(),
            dependencies: vec![],
            targets: vec![],
            source: None,
            links: None,
        };
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_ok()
        );
        package.links = Some("native".into());
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
        package.links = None;
        fs::write(&manifest, "[package]\nversion=\"0.0.0\"\npublish=false\n").unwrap();
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
        fs::write(&manifest, valid).unwrap();
        for name in BUILD_TOOLS {
            package.dependencies = vec![Dependency {
                name: (*name).into(),
                kind: Some("build".into()),
                path: None,
            }];
            assert!(
                inspect_package(&package, &members, root.path(), Path::new("vendor"), true)
                    .is_err()
            );
        }
        package.dependencies = vec![Dependency {
            name: "member".into(),
            kind: None,
            path: Some(root.path().join("outside")),
        }];
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
        package.dependencies[0].path = Some(root.path().to_owned());
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_ok()
        );
        package.targets = vec![Target {
            kind: vec!["custom-build".into()],
            src_path: root.path().join("build.rs"),
        }];
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
        package.dependencies = vec![
            Dependency {
                name: "sdl2".into(),
                kind: None,
                path: None,
            },
            Dependency {
                name: "pkg-config".into(),
                kind: Some("build".into()),
                path: None,
            },
        ];
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
        package.targets[0].src_path = root.path().join("unapproved.rs");
        assert!(
            inspect_package(&package, &members, root.path(), Path::new("vendor"), true).is_err()
        );
    }
}
