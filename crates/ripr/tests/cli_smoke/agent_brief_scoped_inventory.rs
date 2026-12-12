// #17504: `agent brief` over a file, diff or base working set reads the
// diff-scoped seam inventory, so a changed file the repo seam limit would cut
// from the complete inventory is still briefed, not replaced by fallback.
use super::{run_ripr_with_env, unique_temp_workspace};

#[test]
fn files_brief_reaches_a_file_past_the_repo_seam_limit() -> Result<(), String> {
    let root = unique_temp_workspace("brief-scoped-past-limit");
    std::fs::create_dir_all(root.join("src")).map_err(|e| format!("create src: {e}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"ripr-brief-scope-fixture\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
    .map_err(|e| format!("write Cargo.toml: {e}"))?;
    // `src/lib.rs` sorts before `src/zz.rs`, so a one-seam repo limit keeps
    // only the lib.rs seam in the complete inventory.
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod zz;\n\npub fn above_min(value: i32, min: i32) -> bool {\n    value >= min\n}\n",
    )
    .map_err(|e| format!("write src/lib.rs: {e}"))?;
    std::fs::write(
        root.join("src/zz.rs"),
        "pub fn below_max(value: i32, max: i32) -> bool {\n    value <= max\n}\n",
    )
    .map_err(|e| format!("write src/zz.rs: {e}"))?;
    let root_arg = root.display().to_string();
    let cache = root.join("ripr-cache");
    let cache_arg = cache.display().to_string();
    let output = run_ripr_with_env(
        &[
            "agent",
            "brief",
            "--root",
            &root_arg,
            "--files",
            "src/zz.rs",
            "--json",
        ],
        &[
            ("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1"),
            ("RIPR_CACHE_DIR", &cache_arg),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&root);
    if !output.status.success() {
        return Err(format!(
            "agent brief failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
        ));
    }
    let brief: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|e| format!("parse brief: {e}\n{stdout}"))?;
    let top = brief["top_seams"]
        .as_array()
        .ok_or_else(|| format!("missing top_seams: {brief}"))?;
    assert!(!top.is_empty(), "the scoped file has a seam: {brief}");
    for seam in top {
        assert_eq!(seam["file"], "src/zz.rs", "{brief}");
        assert_ne!(
            seam["why_now"]["reason"], "repo_actionable_fallback",
            "{brief}"
        );
    }
    assert!(
        !brief["warnings"]
            .to_string()
            .contains("NOT a scoped result"),
        "{brief}"
    );
    Ok(())
}
