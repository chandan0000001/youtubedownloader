use std::collections::HashSet;

use protube::cli::prompts::has_unshown_upgrade;

fn sample_upgrade(
    update_available: bool,
    skipped: bool,
    version: &str,
    sha: &str,
) -> protube::updater::UpdateCheckInfo {
    protube::updater::UpdateCheckInfo {
        current_version: protube::updater::CURRENT_VERSION.to_string(),
        current_sha: "oldsha".to_string(),
        available_version: Some(version.to_string()),
        remote_sha: Some(sha.to_string()),
        commit_message: None,
        release_tag: Some("latest".to_string()),
        release_notes: vec![],
        update_available,
        skipped,
        offline: false,
        rate_limited: false,
        status_message: None,
        binary_url: None,
        sha256sums_url: None,
        manifest_url: None,
        expected_sha256: None,
        expected_size_bytes: None,
        can_self_update: false,
        manual_instructions: vec![],
        from_cache: false,
        last_checked_at: None,
        dependencies: None,
    }
}

#[test]
fn test_has_unshown_upgrade_deduplicates_and_respects_skip() {
    let mut shown = HashSet::new();
    assert!(!has_unshown_upgrade(&None, &shown));

    let no_update = Some(sample_upgrade(false, false, "0.1.4", "abc123"));
    assert!(!has_unshown_upgrade(&no_update, &shown));

    let skipped = Some(sample_upgrade(true, true, "0.1.4", "abc123"));
    assert!(!has_unshown_upgrade(&skipped, &shown));

    let ready = Some(sample_upgrade(true, false, "0.1.4", "abc123"));
    assert!(has_unshown_upgrade(&ready, &shown));
    if let Some(key) = ready.as_ref().and_then(|u| u.identity_key()) {
        shown.insert(key);
    }
    assert!(!has_unshown_upgrade(&ready, &shown));
}
