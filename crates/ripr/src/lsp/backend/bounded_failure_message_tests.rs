#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::{analysis_failure_shown_message, bounded_failure_message};

/// A workspace that is not a Git work tree: the shown warning must keep
/// the remedy (the editor workspace, the no-history pilot command)
/// within the 240-character bound, and carry no root: a redacted root is
/// the literal `<path>`, or a fragment of a path with spaces.
#[test]
fn non_git_workspace_warning_keeps_the_remedy_inside_the_bound() -> Result<(), String> {
    let root = crate::lsp::tests::unique_lsp_test_root("non-git-remedy")?;
    let deep = root
        .path()
        .join("a long folder name with spaces ".repeat(6))
        .join("another long folder name");
    // The refusal only formats the path, so the long root is never created:
    // on Windows it would pass MAX_PATH and fail with "path not found".
    // The production builder of the non-Git refusal; a non-Git temp root
    // is not constructible here because unit-test temp roots sit inside
    // the checkout's own work tree.
    let error = crate::core_error::CoreError::repository_root_unusable(
        crate::analysis::not_a_work_tree_message(&deep),
    );
    // The LSP failure carries the editor remedy (#16964), like
    // `workspace_analysis_error_diagnostics`.
    let shown = analysis_failure_shown_message(&crate::analysis::editor_root_remedies(
        &error.with_context("workspace analysis failed").to_string(),
    ));
    assert!(shown.contains("is not inside a Git work tree"), "{shown}");
    for remedy in [
        "Open a folder inside a Git repository as the editor workspace",
        "`ripr pilot --root .` works without Git history",
    ] {
        assert!(shown.contains(remedy), "remedy {remedy:?} cut: {shown}");
    }
    assert!(!shown.contains("--root <path>"), "{shown}");
    assert!(
        !shown.contains("Root:") && !shown.contains("long folder name"),
        "{shown}"
    );
    assert!(
        shown.chars().count() <= super::super::component_outcome::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "{shown}"
    );
    Ok(())
}

/// The shortest root and a multibyte root go through the same
/// composition: the remedy survives and the bound counts scalars.
#[test]
fn non_git_workspace_warning_keeps_the_remedy_for_short_and_multibyte_roots() {
    let long_multibyte = format!("/{}", "é ".repeat(200));
    for root in ["/", long_multibyte.as_str()] {
        let error = crate::core_error::CoreError::repository_root_unusable(
            crate::analysis::not_a_work_tree_message(std::path::Path::new(root)),
        );
        let shown = analysis_failure_shown_message(&crate::analysis::editor_root_remedies(
            &error.with_context("workspace analysis failed").to_string(),
        ));
        for remedy in [
            "Open a folder inside a Git repository as the editor workspace",
            "`ripr pilot --root .` works without Git history",
        ] {
            assert!(shown.contains(remedy), "remedy {remedy:?} cut: {shown}");
        }
        assert!(
            shown.chars().count()
                <= super::super::component_outcome::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
            "{shown}"
        );
    }
}

/// Negative control: a short failure is shown whole and unchanged.
#[test]
fn short_analysis_failure_warning_is_unchanged() {
    assert_eq!(
        analysis_failure_shown_message("workspace analysis failed: Cargo.toml not found"),
        "ripr analysis failed: workspace analysis failed: Cargo.toml not found"
    );
}

/// #8584: `ripr/analysisStatus` copies `AnalysisFailure.message`, which
/// is bounded here. The wrapper must keep the truncation marker inside
/// the 240-character summary bound and still redact path tokens.
#[test]
fn analysis_status_failure_message_marks_truncation_inside_the_bound() {
    let message = format!("cargo config error: {}", "x".repeat(400));
    let bounded = bounded_failure_message(&message);
    assert!(
        bounded.ends_with('…'),
        "truncated analysisStatus text must carry a marker: {bounded}"
    );
    assert_eq!(
        bounded.chars().count(),
        super::super::component_outcome::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "the marker must stay inside the published bound: {bounded}"
    );
    assert_eq!(
        bounded,
        super::super::component_outcome::bounded_message(&message)
    );
}

#[test]
fn analysis_status_failure_message_redacts_paths_before_the_cut() {
    let message = format!(
        "failed reading {} {}",
        "/tmp/ripr-secret-config.toml",
        "x".repeat(400)
    );
    let bounded = bounded_failure_message(&message);
    assert!(bounded.contains("<path>"), "{bounded}");
    assert!(
        !bounded.contains("/tmp/ripr-secret-config.toml"),
        "redaction must cover the remaining summary: {bounded}"
    );
    assert!(bounded.ends_with('…'), "{bounded}");
    assert_eq!(
        bounded.chars().count(),
        super::super::component_outcome::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "{bounded}"
    );
}

/// A closing root sentence is dropped before redaction, so the editor never
/// shows `Root: `<path>`.`; other redacted paths keep their placeholder.
#[test]
fn client_visible_text_drops_the_redacted_root_sentence() {
    for root in ["/home/u/project", "/home/u/my project"] {
        let message = crate::analysis::not_a_work_tree_message(std::path::Path::new(root));
        let shown = bounded_failure_message(&crate::analysis::editor_root_remedies(&message));
        assert!(!shown.contains("<path>"), "{shown}");
        assert!(!shown.contains("Root:"), "{shown}");
        assert!(shown.ends_with("works without Git history."), "{shown}");
    }
    assert_eq!(
        bounded_failure_message("cannot read `/tmp/x`."),
        "cannot read `<path>`."
    );
}

/// The marker reason for an invalid `ripr.toml` comes from the loader's own
/// error and carries neither the path nor the file's source excerpt.
#[test]
fn ripr_toml_marker_reason_is_source_free() -> Result<(), String> {
    let root = crate::lsp::tests::unique_lsp_test_root("marker-bad-config")?;
    std::fs::write(
        root.path().join("ripr.toml"),
        "[languages\nenabled = [\"rust\"] # CANARY\n",
    )
    .map_err(|err| err.to_string())?;
    let error = match crate::config::load_for_root(root.path()) {
        Ok(_) => return Err("the malformed ripr.toml must be refused".to_string()),
        Err(error) => error,
    };
    let reason =
        super::ripr_toml_marker_error(&error).ok_or_else(|| format!("no reason for {error}"))?;
    assert_eq!(
        reason,
        "TOML parse error at line 1, column 11; unclosed table, expected `]`"
    );
    // A semantic refusal carries no `invalid ripr.toml:` header.
    std::fs::write(
        root.path().join("ripr.toml"),
        "[languages]\nenabled = [\"cobol\"]\n",
    )
    .map_err(|err| err.to_string())?;
    let error = match crate::config::load_for_root(root.path()) {
        Ok(_) => return Err("the unknown language must be refused".to_string()),
        Err(error) => error,
    };
    let reason =
        super::ripr_toml_marker_error(&error).ok_or_else(|| format!("no reason for {error}"))?;
    assert!(
        reason.starts_with("languages.enabled lists unknown language `cobol`"),
        "{reason}"
    );
    assert_eq!(super::ripr_toml_marker_error("session state torn"), None);
    Ok(())
}
