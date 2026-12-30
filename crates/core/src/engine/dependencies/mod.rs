pub mod detect;
pub mod install;
pub mod plan;
mod types;

pub use detect::{
    check, current_process_is_elevated, detect_platform_profile, evaluate_dependencies,
    extract_version_token, extract_ytdlp_ejs_version, parse_os_release, platform_from_parts,
    refresh_process_path, resolve_executable_in_path, supports_prebuilt_binary, version_at_least,
    PathResolution,
};
pub use install::{
    build_report, execute_auto_setup_with, missing_for_source_from, require_for_source,
};
pub use plan::{build_setup_plan, compute_dependencies_fingerprint, format_shell_display};
pub use types::{
    acquire_setup_lock, default_setup_lock_path, is_setup_lock_active, CommandFuture,
    CommandRunner, Dependency, DependencyReport, DependencyRequirementsMeta, DependencyState,
    PackageManager, PlatformProfile, ProbeFuture, ProbeOutcome, SetupCommand,
    SetupExecutionContext, SetupPlan, SetupProcessLock, SystemCommandRunner, MIN_DENO_VERSION,
    MIN_FFMPEG_VERSION, MIN_FFPROBE_VERSION, MIN_GALLERY_DL_VERSION, MIN_YTDLP_VERSION,
};
