#![cfg(not(ripr_lib_test_skip = "output"))]
//! RIPR-SPEC-0122 / #8139: Hidden rows share finding-location presentation.

use super::render;
use super::tests::{bounded_output_with_findings, sample_finding};
use crate::domain::{SourceCurrentness, SourceLocation};
use std::path::PathBuf;

/// The text under `Hidden:`. A removal-only run also lists its removed lines
/// above Hidden (#15617), so row counts for the Hidden list read this part.
fn hidden_section(rendered: &str) -> &str {
    rendered
        .split_once("\nHidden:\n")
        .map_or("", |(_, hidden)| hidden)
}

fn assert_locations(root: PathBuf, currentness: SourceCurrentness) {
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(root.join(format!("src/f{index}.rs")), 7 + index, 1);
            finding.source_currentness = currentness;
            finding
        })
        .collect();
    let mut output = bounded_output_with_findings(findings);
    output.root = root;
    assert_eq!(output.findings.len(), 3);
    let rendered = render(&output);
    let selected = currentness == SourceCurrentness::CandidateCurrent;
    assert_eq!(
        rendered.contains("  File: ./src/f0.rs:7\n"),
        selected,
        "{rendered}"
    );
    assert!(rendered.contains("\nHidden:\n"), "{rendered}");
    let removed = currentness == SourceCurrentness::BaseDeleted;
    // #20589: the `Removed code` block names all three lines, so Hidden does
    // not list them again.
    for index in (usize::from(selected)..3).filter(|_| !removed) {
        // Other gaps on current code name only the place and class (#21212).
        let detail = if selected {
            ""
        } else {
            "; kind: predicate; reason: missing strong oracle"
        };
        assert!(
            rendered.contains(&format!(
                "    - ./src/f{index}.rs:{} (weak){detail}\n",
                7 + index
            )),
            "{rendered}"
        );
    }
    assert!(
        rendered.contains("Summary: 3 changed behaviors checked: "),
        "{rendered}"
    );
    // Count the Hidden rows only: a removal-only run also lists its removed
    // lines above Hidden, with the same location presentation (#15617).
    let hidden = hidden_section(&rendered);
    assert_eq!(
        hidden.matches("    - ./src/").count(),
        if removed {
            0
        } else {
            3 - usize::from(selected)
        },
        "{rendered}"
    );
    assert_eq!(
        rendered.matches("    - ./src/").count() - hidden.matches("    - ./src/").count(),
        if removed { 3 } else { 0 },
        "{rendered}"
    );
    assert!(rendered.contains(
        "\n  More: rerun with --format human-full (full evidence) or --format json (machine data)\n"
    ));
}

#[test]
fn absolute_root_selected() -> std::io::Result<()> {
    assert_locations(
        std::env::current_dir()?.join("location-root"),
        SourceCurrentness::CandidateCurrent,
    );
    Ok(())
}

#[test]
fn absolute_root_without_selection() -> std::io::Result<()> {
    for currentness in [
        SourceCurrentness::BaseDeleted,
        SourceCurrentness::UnresolvedSubject,
    ] {
        assert_locations(std::env::current_dir()?.join("location-root"), currentness);
    }
    Ok(())
}

#[test]
fn relative_subdirectory_root_selected() {
    assert_locations("nested/root".into(), SourceCurrentness::CandidateCurrent);
}

#[test]
fn relative_subdirectory_root_without_selection() {
    for currentness in [
        SourceCurrentness::BaseDeleted,
        SourceCurrentness::UnresolvedSubject,
    ] {
        assert_locations("nested/root".into(), currentness);
    }
}

#[test]
fn dot_root_keeps_existing_locations() {
    for currentness in [
        SourceCurrentness::CandidateCurrent,
        SourceCurrentness::BaseDeleted,
        SourceCurrentness::UnresolvedSubject,
    ] {
        assert_locations(".".into(), currentness);
    }
}

#[test]
fn outside_parent_escape_and_unrooted_paths_keep_their_spelling() -> std::io::Result<()> {
    let root = std::env::current_dir()?.join("location-root");
    let files = [
        root.with_file_name("outside.rs"),
        root.join("../escaped.rs"),
        PathBuf::from("src/relative.rs"),
    ];
    let findings = files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location = SourceLocation::new(file, 7, 1);
            finding.source_currentness = SourceCurrentness::BaseDeleted;
            finding
        })
        .collect();
    let mut output = bounded_output_with_findings(findings);
    output.root = root;
    let rendered = render(&output);
    assert!(
        rendered
            .contains("State: every finding left is on removed code, so ripr suggests no new test"),
        "{rendered}"
    );
    for file in files {
        assert!(
            rendered.contains(&format!(
                "    - {} (current line 7) ",
                crate::output::path::display_path(&file)
            )),
            "{rendered}"
        );
    }
    Ok(())
}

#[test]
fn path_encoding_and_terminal_escaping_are_preserved() {
    let root = PathBuf::from("nested/root");
    let mut finding = sample_finding();
    finding.probe.location = SourceLocation::new(root.join("src/percent%name\u{1b}.rs"), 7, 1);
    finding.source_currentness = SourceCurrentness::UnresolvedSubject;
    let mut output = bounded_output_with_findings(vec![finding]);
    output.root = root;
    let rendered = render(&output);
    assert!(
        rendered.contains("    - ./src/percent%25name\\u{1b}.rs:7 (weak); kind: predicate; reason: missing strong oracle\n"),
        "{rendered}"
    );
    assert!(!rendered.contains('\u{1b}'), "{rendered}");
}

#[test]
fn location_change_keeps_the_twenty_row_cap_and_continuation() {
    let root = PathBuf::from("nested/root");
    let findings = (0..23)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(root.join(format!("src/f{index:02}.rs")), index + 1, 1);
            finding.source_currentness = SourceCurrentness::BaseDeleted;
            finding
        })
        .collect();
    let mut output = bounded_output_with_findings(findings);
    output.root = root;
    let rendered = render(&output);
    assert!(
        rendered.contains("All 23 finding(s) are base-side evidence"),
        "{rendered}"
    );
    assert_eq!(
        hidden_section(&rendered).matches("    - ./src/").count(),
        20,
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "    - ./src/f00.rs:1 (weak); kind: predicate; reason: missing strong oracle\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "    - ./src/f19.rs:20 (weak); kind: predicate; reason: missing strong oracle\n"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("    - ./src/f20.rs:"), "{rendered}");
    assert!(rendered.contains("    - … and 3 more omitted finding(s): 3 weak. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.\n"), "{rendered}");
}

/// #9373 items 2 and 3: hidden rows tell the three unknown classes apart and
/// the digest glosses each listed class once, in plain words.
fn render_with_classes(classes: &[crate::domain::ExposureClass]) -> String {
    let root = PathBuf::from("location-root");
    let findings = classes
        .iter()
        .enumerate()
        .map(|(index, class)| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.class = class.clone();
            finding.probe.location =
                SourceLocation::new(root.join(format!("src/f{index}.rs")), 7 + index, 1);
            // Unresolved currentness: a short removal-only run lists its
            // lines above Hidden instead.
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding
        })
        .collect();
    let mut output = bounded_output_with_findings(findings);
    output.root = root;
    render(&output)
}

#[test]
fn hidden_class_reach_wording_is_independent_of_finding_reach() {
    use crate::domain::{CALLEE_ONLY_REACH_PREFIX, ExposureClass, StageState};
    for (class, gloss) in [
        (
            ExposureClass::WeaklyExposed,
            "    weak = linked to a test, with only weak evidence of a check",
        ),
        (
            ExposureClass::ReachableUnrevealed,
            "    unrevealed = linked to a test, with no apparent check",
        ),
    ] {
        for (state, summary) in [
            (StageState::Yes, "A test calls the changed owner"),
            (StageState::Unknown, "Reach is unknown"),
            (StageState::Yes, CALLEE_ONLY_REACH_PREFIX),
        ] {
            let mut finding = sample_finding();
            finding.class = class.clone();
            // Unresolved currentness puts the row in Hidden without also
            // sending it through the removed-code renderer.
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding.ripr.reach.state = state;
            finding.ripr.reach.summary = summary.to_string();
            let output = bounded_output_with_findings(vec![finding]);
            let rendered = render(&output);
            let hidden = hidden_section(&rendered);
            assert!(hidden.contains("  Hidden classes:\n"), "{rendered}");
            assert!(
                hidden.lines().any(|line| line == gloss),
                "{summary}: {hidden}"
            );
        }
    }
}

#[test]
fn hidden_rows_distinguish_unknown_classes_and_gloss_each_once() {
    use crate::domain::ExposureClass as C;
    let rendered =
        render_with_classes(&[C::InfectionUnknown, C::PropagationUnknown, C::StaticUnknown]);
    for stage in [
        "(unknown: infection unclear",
        "(unknown: propagation unclear",
        "(unknown: static analysis limited",
    ] {
        assert_eq!(rendered.matches(stage).count(), 1, "{rendered}");
    }
    assert!(rendered.contains("\n  Hidden classes:\n"), "{rendered}");
    assert_eq!(
        rendered
            .matches("    unknown: infection unclear = ")
            .count(),
        1,
        "{rendered}"
    );
    assert!(!rendered.contains("    weak = "), "{rendered}");
}

#[test]
fn hidden_classes_gloss_only_listed_classes() {
    use crate::domain::ExposureClass as C;
    let rendered = render_with_classes(&[C::WeaklyExposed, C::WeaklyExposed]);
    assert!(
        rendered.contains("    weak = linked to a test, with only weak evidence of a check\n"),
        "{rendered}"
    );
    assert_eq!(rendered.matches("    weak = ").count(), 1, "{rendered}");
    assert!(!rendered.contains("unknown:"), "{rendered}");
    assert!(!rendered.contains("no path ="), "{rendered}");
}

#[test]
fn identical_hidden_rows_collapse_with_a_repeat_count() {
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding
        })
        .collect();
    let rendered = render(&bounded_output_with_findings(findings));
    assert_eq!(
        hidden_section(&rendered).matches("    - ").count(),
        1,
        "{rendered}"
    );
    assert!(
        rendered.contains("reason: missing strong oracle (x3)\n"),
        "{rendered}"
    );
}

#[test]
fn distinct_or_non_consecutive_hidden_rows_stay_separate() {
    let findings = [0usize, 1, 0]
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(PathBuf::from(format!("src/f{file}.rs")), 7, 1);
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding
        })
        .collect();
    let rendered = render(&bounded_output_with_findings(findings));
    assert_eq!(
        hidden_section(&rendered).matches("    - ").count(),
        3,
        "{rendered}"
    );
    assert!(!rendered.contains(" (x"), "{rendered}");
}

#[test]
fn hidden_rows_state_a_long_shared_reason_once() {
    // #14308 item 3: rows that differ only by file repeated a long limit
    // sentence on every row. The first row states it; later rows point up.
    const LONG: &str = "An integration test may reach this change through a crate public API ripr cannot fully trace";
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(PathBuf::from(format!("src/f{index}.rs")), 7, 1);
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding.missing = vec![LONG.to_string()];
            finding
        })
        .collect();
    let rendered = render(&bounded_output_with_findings(findings));
    assert_eq!(
        hidden_section(&rendered).matches("    - ").count(),
        3,
        "{rendered}"
    );
    assert_eq!(rendered.matches(LONG).count(), 1, "{rendered}");
    assert_eq!(
        rendered.matches("; reason: same as above\n").count(),
        2,
        "{rendered}"
    );
    let stated = rendered.find(LONG).unwrap_or(usize::MAX);
    let pointer = rendered.find("same as above").unwrap_or(0);
    assert!(
        stated < pointer,
        "the reason must be stated first: {rendered}"
    );
}

#[test]
fn hidden_rows_keep_a_short_shared_reason_on_every_row() {
    // A short reason costs about as much as the pointer, so it stays whole.
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(PathBuf::from(format!("src/f{index}.rs")), 7, 1);
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding
        })
        .collect();
    let rendered = render(&bounded_output_with_findings(findings));
    assert_eq!(
        rendered
            .matches("; reason: missing strong oracle\n")
            .count(),
        3,
        "{rendered}"
    );
    assert!(!rendered.contains("same as above"), "{rendered}");
}

#[test]
fn hidden_rows_restate_a_long_reason_after_a_different_reason() {
    // "same as above" points only at the row printed just above: A, B, A states
    // A again on the third row instead of pointing past B.
    const LONG_A: &str = "An integration test may reach this change through a crate public API ripr cannot fully trace";
    const LONG_B: &str =
        "A macro expansion hides the changed expression from the static probe ripr runs here";
    let findings = [LONG_A, LONG_B, LONG_A]
        .iter()
        .enumerate()
        .map(|(index, reason)| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location =
                SourceLocation::new(PathBuf::from(format!("src/f{index}.rs")), 7, 1);
            finding.source_currentness = SourceCurrentness::UnresolvedSubject;
            finding.missing = vec![(*reason).to_string()];
            finding
        })
        .collect();
    let rendered = render(&bounded_output_with_findings(findings));
    let hidden = hidden_section(&rendered);
    assert_eq!(hidden.matches("    - ").count(), 3, "{rendered}");
    assert_eq!(rendered.matches(LONG_A).count(), 2, "{rendered}");
    assert_eq!(rendered.matches(LONG_B).count(), 1, "{rendered}");
    assert!(!rendered.contains("same as above"), "{rendered}");
}
