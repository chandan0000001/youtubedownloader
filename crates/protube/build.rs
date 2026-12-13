use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources/protube.rc");
    println!("cargo:rerun-if-changed=resources/protube.ico");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("resources/protube.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Windows executable resources are required");
    }
    let sha = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("GITHUB_SHA")
                .ok()
                .map(|s| s.chars().take(12).collect())
        })
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=PROTUBE_GIT_SHA={sha}");
    let head_path = std::path::Path::new("../../.git/HEAD");
    if head_path.exists() {
        println!("cargo:rerun-if-changed=../../.git/HEAD");
        if let Ok(head_content) = std::fs::read_to_string(head_path) {
            if let Some(ref_rel) = head_content.trim().strip_prefix("ref: ") {
                let ref_path = std::path::Path::new("../../.git").join(ref_rel);
                if ref_path.exists() {
                    println!("cargo:rerun-if-changed={}", ref_path.display());
                }
            }
        }
    }
    if std::path::Path::new("../../.git/packed-refs").exists() {
        println!("cargo:rerun-if-changed=../../.git/packed-refs");
    }
}
