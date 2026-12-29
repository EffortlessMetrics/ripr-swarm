#![cfg(not(ripr_lib_test_skip = "output"))]

//! #21746: untracked or unconfirmed diff-only Rust must not read as
//! "there is no test to add".

use super::*;
use crate::analysis::DiffOnlySource;
use crate::analysis::seams::SeamGripClass;
use std::path::Path;

const ALL_CLEAR: &str = "No gap was found, so there is no test to add";
const CHECK_CLOSE: &str = "Pilot ranked no gap, but it did not check";

fn render_empty(change: &PilotCurrentChange) -> (String, String) {
    let artifacts = pilot_artifacts();
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(change),
        ..pilot_context(&artifacts)
    };
    (
        render_pilot_terminal(&[], context),
        render_pilot_summary_md(&[], context),
    )
}

/// Positive control: a clean close with no diff-only caveats.
#[test]
fn clean_repo_without_diff_only_caveats_keeps_the_all_clear_close() {
    let change = PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), "")
        .with_seams_counted(&[], None);
    let (terminal, md) = render_empty(&change);
    assert!(terminal.contains(ALL_CLEAR), "{terminal}");
    assert!(!terminal.contains(CHECK_CLOSE), "{terminal}");
    assert!(!md.contains(CHECK_CLOSE), "{md}");
}

/// Untracked build scripts must not close as all-clear.
#[test]
fn untracked_build_script_points_to_check_instead_of_all_clear() {
    let change = PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), "")
        .with_untracked_diff_only_files(vec![(
            PathBuf::from("build.rs"),
            DiffOnlySource::BuildScript,
        )])
        .with_seams_counted(&[], None);
    let (terminal, md) = render_empty(&change);
    for text in [&terminal, &md] {
        assert!(!text.contains(ALL_CLEAR), "{text}");
        assert!(text.contains(CHECK_CLOSE), "{text}");
        assert!(text.contains("build.rs"), "{text}");
        assert!(text.contains("--worktree"), "{text}");
    }
}

/// Untracked automation under `xtask/` is named the same way.
#[test]
fn untracked_xtask_points_to_check_instead_of_all_clear() {
    let change = PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), "")
        .with_untracked_diff_only_files(vec![(
            PathBuf::from("xtask/src/main.rs"),
            DiffOnlySource::RepoAutomation,
        )])
        .with_seams_counted(&[], None);
    let (terminal, _) = render_empty(&change);
    assert!(!terminal.contains(ALL_CLEAR), "{terminal}");
    assert!(terminal.contains("xtask/src/main.rs"), "{terminal}");
}

/// An untracked ordinary source file is not treated as diff-only coverage.
#[test]
fn untracked_library_source_does_not_block_the_all_clear_close() {
    let change = PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), "")
        .with_seams_counted(&[], None);
    let (terminal, _) = render_empty(&change);
    assert!(terminal.contains(ALL_CLEAR), "{terminal}");
}

/// A ranked gap on analyzed source is unchanged.
#[test]
fn ranked_gap_still_renders_with_a_recommendation() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/lib.rs",
        3,
        Vec::new(),
        Vec::new(),
    );
    let change = changed("src/other.rs", 2).with_seams_counted(&[entry.clone()], None);
    let artifacts = pilot_artifacts();
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&change),
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), context);
    assert!(terminal.contains("Top recommendation:"), "{terminal}");
    assert!(!terminal.contains(ALL_CLEAR), "{terminal}");
}

/// An untracked build script beside a changed library file is not the whole change.
#[test]
fn untracked_build_script_beside_changed_lib_is_not_the_whole_change() {
    let diff = one_line_diff("src/lib.rs", 3);
    let change =
        PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), &diff)
            .with_untracked_diff_only_files(vec![(
                PathBuf::from("build.rs"),
                DiffOnlySource::BuildScript,
            )])
            .with_seams_counted(&[], None);
    let (terminal, md) = render_empty(&change);
    for text in [&terminal, &md] {
        assert!(
            !text.contains("every changed Rust line is in build.rs"),
            "{text}"
        );
        assert!(text.contains("build.rs"), "{text}");
    }
}

/// A missed diff-only lookup is reported as unknown instead of all-clear.
#[test]
fn diff_only_lookup_unconfirmed_points_to_check_instead_of_all_clear() {
    let diff = one_line_diff("src/lib.rs", 3);
    let change =
        PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), &diff)
            .with_diff_only_lookup_unconfirmed(true)
            .with_seams_counted(&[], None);
    let (terminal, md) = render_empty(&change);
    for text in [&terminal, &md] {
        assert!(!text.contains(ALL_CLEAR), "{text}");
        assert!(
            text.contains(
                "could not confirm whether your change includes Rust files pilot does not rank"
            ),
            "{text}"
        );
        assert!(text.contains("ripr check"), "{text}");
    }
}
