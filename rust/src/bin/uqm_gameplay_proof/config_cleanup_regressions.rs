#[cfg(test)]
mod config_cleanup_regressions {
    use super::*;

    #[test]
    fn retention_failure_still_removes_owned_mutable_config() {
        let fixture = tests::fixture();
        let mut evidence = tests::pending_config(&fixture);
        fs::write(evidence.config_root.join("settings.cfg"), b"retain me").unwrap();
        let error = finalize_config_with(
            &mut evidence,
            |_, _| Err("retention injected".into()),
            |path| fs::remove_dir_all(path),
        )
        .unwrap_err();
        assert!(!evidence.config_root.exists());
        assert!(error.detail.contains("retention injected"));
        assert!(error.detail.contains("mutable config was removed"));
    }

    #[test]
    fn retention_and_removal_failures_are_both_reported() {
        let fixture = tests::fixture();
        let mut evidence = tests::pending_config(&fixture);
        fs::write(evidence.config_root.join("settings.cfg"), b"retain me").unwrap();
        let error = finalize_config_with(
            &mut evidence,
            |_, _| Err("retention injected".into()),
            |_| Err(std::io::Error::other("cleanup injected")),
        )
        .unwrap_err();
        assert!(error.detail.contains("retention injected"));
        assert!(error.detail.contains("cleanup injected"));
        assert!(evidence.config_root.exists());
    }
}
