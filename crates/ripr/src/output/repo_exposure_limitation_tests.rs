#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
//! Scope and empty-inventory behavior of evidence limitations (#13624).

use super::repo_exposure::{
    GeneratedRustSkip, evidence_limitation_json_object, evidence_limitation_scope,
    render_repo_exposure_json_with_generated_skip, render_repo_exposure_md_with_generated_skip,
    render_repo_exposure_md_with_limit,
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};

fn limitation(path: Option<&str>) -> Result<AnalysisLimitation, String> {
    let base = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "restore read access")?,
    );
    match path {
        Some(path) => base.with_path(path),
        None => Ok(base),
    }
}

#[test]
fn path_limitation_scope_is_path_in_json_and_sarif_and_pass_wide_without_path() -> Result<(), String>
{
    let named = limitation(Some("src/locked"))?;
    let bare = limitation(None)?;
    assert_eq!(evidence_limitation_scope(&named), "path");
    assert_eq!(evidence_limitation_scope(&bare), "pass_wide");
    let named_json: serde_json::Value =
        serde_json::from_str(&evidence_limitation_json_object(&named, 0))
            .map_err(|error| error.to_string())?;
    assert_eq!(named_json["scope"], "path");
    assert_eq!(named_json["path"], "src/locked");
    let bare_json: serde_json::Value =
        serde_json::from_str(&evidence_limitation_json_object(&bare, 0))
            .map_err(|error| error.to_string())?;
    assert_eq!(bare_json["scope"], "pass_wide");
    assert!(bare_json.get("path").is_none());
    assert_eq!(
        super::sarif::evidence_limitation_value(&named)["scope"],
        "path"
    );
    assert_eq!(
        super::sarif::evidence_limitation_value(&bare)["scope"],
        "pass_wide"
    );
    Ok(())
}

#[test]
fn pathless_markdown_text_is_unchanged_and_path_markdown_suppresses_empty_next_step()
-> Result<(), String> {
    let bare = limitation(None)?;
    let md = render_repo_exposure_md_with_limit(&[], None, None, None, None, &[bare]);
    assert!(
        md.contains(
            "scope: pass_wide): the shared test-evidence pass failed, so the counts above are \
             not a complete inventory result and every seam carries opaque stand-in evidence."
        ),
        "{md}"
    );
    assert!(md.contains("Nothing was found to analyze"), "{md}");
    let named = limitation(Some("src/locked"))?;
    let md = render_repo_exposure_md_with_limit(&[], None, None, None, None, &[named]);
    assert!(md.contains("scope: path"), "{md}");
    assert!(!md.contains("Nothing was found to analyze"), "{md}");
    Ok(())
}

/// #16494: Markdown evidence limitations are human prose, so path-carrying
/// fields cannot split into a forged line. Structured JSON keeps the raw path.
#[test]
fn markdown_path_limitation_spells_line_breaks_in_path_detail_and_recovery() -> Result<(), String> {
    const HOSTILE_PATH: &str = "src/x\n```\necho forged\n.rs";
    const ESCAPED_PATH: &str = "src/x\\n```\\necho forged\\n.rs";

    let named = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            format!("restore read access to {HOSTILE_PATH}, then re-run"),
        )?,
    )
    .with_path(HOSTILE_PATH)?
    .with_detail(format!(
        "unchanged Rust path {HOSTILE_PATH} could not be read"
    ))?;
    let structured: serde_json::Value =
        serde_json::from_str(&evidence_limitation_json_object(&named, 0))
            .map_err(|error| error.to_string())?;
    let md = render_repo_exposure_md_with_limit(&[], None, None, None, None, &[named]);

    assert!(
        md.lines().all(|line| line != "echo forged"),
        "the path tail printed as its own line\n{md}"
    );
    assert_eq!(
        md.matches(ESCAPED_PATH).count(),
        3,
        "the path, detail and recovery must each spell the same path on one line\n{md}"
    );
    assert_eq!(structured["path"], HOSTILE_PATH);
    assert_eq!(
        structured["detail"],
        format!("unchanged Rust path {HOSTILE_PATH} could not be read")
    );
    assert_eq!(
        structured["repair_route"],
        format!("restore read access to {HOSTILE_PATH}, then re-run")
    );
    Ok(())
}

/// #16494: the bounded generated-file listing is prose even when carried in
/// a JSON detail string; the dedicated structured path array stays raw.
#[test]
fn generated_skip_detail_spells_line_breaks_in_path_listing() -> Result<(), String> {
    const HOSTILE_PATH: &str = "src/x\n```\necho forged\n.rs";
    const ESCAPED_PATH: &str = "src/x\\n```\\necho forged\\n.rs";

    let skip = GeneratedRustSkip::from_parts(
        vec![std::path::PathBuf::from(HOSTILE_PATH)],
        Vec::new(),
        Vec::new(),
    )
    .ok_or("the generated-file fixture must produce a disclosure")?;
    let json = render_repo_exposure_json_with_generated_skip(&[], None, None, None, Some(&skip));
    let structured: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let limitation = &structured["limitations"][0];
    let detail = limitation["detail"]
        .as_str()
        .ok_or("the generated-file limitation must carry a detail string")?;

    assert!(
        detail.lines().all(|line| line != "echo forged"),
        "the path tail is a line of its own in the prose detail\n{detail}"
    );
    assert!(
        detail.contains(ESCAPED_PATH),
        "the prose detail must spell the generated path on one line\n{detail}"
    );
    assert_eq!(
        limitation["skipped_files"][0], HOSTILE_PATH,
        "the structured path field keeps the raw name"
    );
    Ok(())
}

/// #16494: the Markdown parse-limit listing is prose too; a declined file's
/// line-break name stays inside that one listing line.
#[test]
fn markdown_declined_file_listing_spells_line_breaks_in_paths() -> Result<(), String> {
    const HOSTILE_PATH: &str = "src/x\n```\necho forged\n.rs";
    const ESCAPED_PATH: &str = "src/x\\n```\\necho forged\\n.rs";

    let skip = GeneratedRustSkip::from_parts(
        Vec::new(),
        Vec::new(),
        vec![crate::analysis::DeclinedRustFile {
            path: std::path::PathBuf::from(HOSTILE_PATH),
            reason: "static limit rust_source_not_utf8: invalid UTF-8".to_string(),
        }],
    )
    .ok_or("the declined-file fixture must produce a disclosure")?;
    let md = render_repo_exposure_md_with_generated_skip(&[], None, None, None, Some(&skip), &[]);
    let json = render_repo_exposure_json_with_generated_skip(&[], None, None, None, Some(&skip));
    let structured: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;

    assert!(
        md.lines().all(|line| line != "echo forged"),
        "the path tail printed as its own line\n{md}"
    );
    assert!(
        md.contains(ESCAPED_PATH),
        "the Markdown must spell the declined path on one line\n{md}"
    );
    assert_eq!(
        structured["limitations"][0]["declined_files"][0]["path"], HOSTILE_PATH,
        "the structured path field keeps the raw name"
    );
    Ok(())
}
