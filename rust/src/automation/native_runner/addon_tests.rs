use super::*;

#[test]
fn addons_install_from_retained_bytes_without_the_source_tree() {
    use crate::automation::native_artifacts::{ArtifactBudget, SharedSnapshot};
    let temporary = tempfile::tempdir().unwrap();
    let suite = temporary.path();
    let scenario = suite.join("scenarios/0000");
    fs::create_dir_all(&scenario).unwrap();
    let addons = vec!["3dovideo".to_string()];
    let members = crate::automation::native_addons::members(&addons).unwrap();
    let mut snapshot = SharedSnapshot::create(
        &suite.join("shared"),
        ArtifactBudget::new(NativeInventoryLimits {
            member_count: 1000,
            member_bytes: 64 * 1024 * 1024,
            aggregate_bytes: 256 * 1024 * 1024,
            path_bytes: 4096,
            aggregate_path_bytes: 1024 * 1024,
        }),
    )
    .unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for member in &members {
        let relative = member
            .relative_path
            .strip_prefix("inputs/content/")
            .unwrap();
        let bytes = fs::read(source.join("sc2/content").join(relative)).unwrap();
        crate::automation::native_addons::verify(member, &bytes).unwrap();
        snapshot.insert(&member.relative_path, &bytes).unwrap();
    }
    snapshot.seal().unwrap();
    let names = members
        .iter()
        .map(|member| member.relative_path.clone())
        .collect::<Vec<_>>();
    let references = snapshot.references(&names).unwrap();
    crate::automation::native_addons::install(
        &scenario,
        Some(&references),
        &addons,
        64 * 1024 * 1024,
    )
    .unwrap();
    drop(snapshot);
    fs::remove_dir_all(suite.join("shared")).unwrap();
    for member in &members {
        let bytes = fs::read(scenario.join(&member.relative_path)).unwrap();
        crate::automation::native_addons::verify(member, &bytes).unwrap();
    }
    assert!(crate::automation::native_addons::install(&scenario, None, &addons, 1024).is_err());
    crate::automation::native_addons::install(&scenario, None, &[], 1024).unwrap();
}
