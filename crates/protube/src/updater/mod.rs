pub mod check;
pub mod install;
pub mod manifest;

pub use check::{
    check_for_update_background_with_store, check_for_update_from_api_base,
    check_for_update_with_options, check_for_update_with_store, check_for_update_with_timeout,
    is_candidate_upgrade,
};
pub use install::{
    install_staged_binary_with_rollback, is_official_origin_url,
    parse_missing_deps_from_doctor_json, print_manual_update_instructions,
    run_manual_source_update, run_update_cli, update_from_prebuilt_release,
    validate_checkout_safe_for_replacement, ReleaseVerification, UpdateOutcome,
};
pub use manifest::{
    cleanup_stale_updater_leftovers, current_git_sha, extract_release_notes_from_body,
    extract_semver_from_release_title, extract_short_sha_from_release, format_cache_age,
    is_allowed_update_url, manual_update_commands, normalize_release_notes, parse_semver,
    parse_sha256_for_asset, release_asset_name, release_could_be_upgrade, sha_matches,
    unix_now_secs, CachedUpdateCheck, CandidateRelease, ManifestAssetInfo, ReleaseManifest,
    UpdateCheckInfo, UpdaterCheckOptions, CURRENT_VERSION, REPO_HTTPS_URL, REPO_SLUG,
    UPDATE_CACHE_KEY,
};
