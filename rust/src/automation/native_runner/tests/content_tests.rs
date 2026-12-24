use super::*;

#[test]
fn content_discovery_requires_exactly_one_regular_package() {
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("uqm-0.8.0-content.uqm");
    fs::write(&package, b"content").unwrap();
    assert_eq!(find_content_package(root.path()).unwrap(), package);

    fs::write(root.path().join("duplicate.uqm"), b"duplicate").unwrap();
    assert!(find_content_package(root.path()).is_err());
}

#[test]
fn content_materialization_removes_partial_output_after_a_conflict() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"first").unwrap();
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"second").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[test]
fn content_materialization_rejects_the_declared_expansion_before_writing() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"too large").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[test]
fn content_materialization_rejects_parent_traversal() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("../escape.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!root.path().join("escape.txt").exists());
}

#[test]
fn content_materialization_preserves_the_retained_version_marker() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("version", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"forged\n").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();
    fs::write(content_root.join("version"), b"0.8.0\n").unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert_eq!(fs::read(content_root.join("version")).unwrap(), b"0.8.0\n");
}

#[test]
fn content_materialization_rejects_a_changed_retained_package_identity() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let (byte_length, sha256) = regular_file_identity(&package).unwrap();
    let mut expected = NativeRetainedInput {
        relative_path: "inputs/content/packages/content.uqm".to_string(),
        byte_length,
        sha256,
    };
    expected.sha256 = "0".repeat(64);
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, Some(&expected)).is_err());
    assert!(!content_root.join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_is_readable_by_the_containment_group_but_not_writable() {
    use std::os::unix::fs::PermissionsExt as _;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    let mut materialized =
        materialize_content_package(&package, &content_root, 1024, None).unwrap();
    assert_eq!(
        fs::metadata(content_root.join("data"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );
    assert_eq!(
        fs::metadata(content_root.join("data/value.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o640
    );
    materialized.cleanup().unwrap();
}

#[test]
fn content_materialization_rejects_an_oversized_archive_name() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file(
            "a".repeat(MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES + 1),
            SimpleFileOptions::default(),
        )
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(fs::read_dir(&content_root).unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn content_materialization_rejects_archive_symlinks() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .add_symlink(
            "data/link",
            "../../escape.txt",
            SimpleFileOptions::default(),
        )
        .unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_never_follows_an_existing_symlink() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();
    symlink(outside.path(), content_root.join("data")).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!outside.path().join("value.txt").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_rejects_a_symlink_content_root() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    symlink(outside.path(), &content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!outside.path().join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_cleanup_remains_bound_after_the_root_path_is_replaced() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"retained").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    let moved_root = root.path().join("retained-content-moved");
    fs::create_dir(&content_root).unwrap();
    let mut materialized =
        materialize_content_package(&package, &content_root, 1024, None).unwrap();
    fs::rename(&content_root, &moved_root).unwrap();
    symlink(outside.path(), &content_root).unwrap();

    materialized.cleanup().unwrap();
    assert!(materialized.is_removed().unwrap());
    assert!(!moved_root.join("data").exists());
    assert!(!outside.path().join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_discovery_rejects_symlinks() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target.uqm");
    fs::write(&target, b"content").unwrap();
    symlink(&target, root.path().join("alias.uqm")).unwrap();
    assert!(find_content_package(root.path()).is_err());
}
