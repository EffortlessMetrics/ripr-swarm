#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{removal_only_rows, removal_only_safe_action_line};
use crate::domain::{ExposureClass, Finding, SourceCurrentness};

fn removed(class: ExposureClass) -> Finding {
    let mut finding = super::super::tests::test_finding("removed");
    finding.class = class;
    finding.source_currentness = SourceCurrentness::BaseDeleted;
    finding
}

#[test]
fn removed_lines_name_their_static_evidence() {
    let weak = removed(ExposureClass::WeaklyExposed);
    let unclear = removed(ExposureClass::PropagationUnknown);
    let no_path = removed(ExposureClass::NoStaticPath);
    let line = removal_only_safe_action_line(&[&weak, &unclear, &no_path, &unclear], "--format");
    assert_eq!(
        line.as_deref(),
        Some(
            "  Safe next action: the diff removes code, so ripr suggests no new test; still check the removal: a test that appears to check removed behavior may need updating, and removed behavior no test checks deserves a manual look. Static evidence on the removed code: 1 partly noticed, 1 no test path, 2 unclear. Rerun with --format human-full for the evidence on each removed line\n"
        )
    );
}

#[test]
fn a_moved_line_keeps_the_earlier_wording() {
    let weak = removed(ExposureClass::WeaklyExposed);
    let mut moved = removed(ExposureClass::NoStaticPath);
    moved.source_currentness = SourceCurrentness::MovedOrRenamed;
    assert_eq!(
        removal_only_safe_action_line(&[&weak, &moved], "--format"),
        None
    );
}

#[test]
fn unresolved_or_empty_sets_keep_the_earlier_wording() {
    let mut unresolved: Finding = removed(ExposureClass::Exposed);
    unresolved.source_currentness = SourceCurrentness::UnresolvedSubject;
    assert_eq!(
        removal_only_safe_action_line(&[&unresolved], "--format"),
        None
    );
    assert_eq!(removal_only_safe_action_line(&[], "--format"), None);
}

fn removed_at(line: usize, code: &str, class: ExposureClass) -> Finding {
    let mut finding = removed(class);
    finding.probe.location.line = line;
    finding.probe.expression = code.to_string();
    finding
}

#[test]
fn removed_rows_name_the_code_and_what_tests_show() {
    // Both removed lines project onto current line 2; the old lines differ.
    let mut guard = removed_at(2, "if percent < 0:", ExposureClass::WeaklyExposed);
    guard.base_line = Some(14);
    let mut raise = removed_at(
        2,
        "raise ValueError(\"negative\")",
        ExposureClass::ReachableUnrevealed,
    );
    raise.base_line = Some(15);
    let unclear = removed_at(9, "", ExposureClass::StaticUnknown);
    let rows = removal_only_rows(
        std::path::Path::new("."),
        &[&guard, &raise, &unclear],
        "--format",
    );
    let (rows, all_listed) = rows.map_or((None, false), |(rows, all)| (Some(rows), all));
    assert!(all_listed, "three rows fit the block");
    assert_eq!(
        rows.as_deref(),
        Some(
            "  Removed code (static evidence on the old lines, not a test result):\n    - src/lib.rs (old line 14) `if percent < 0:` (kind: unclear): linked to a test, with only weak evidence of a check\n    - src/lib.rs (old line 15) `raise ValueError(\"negative\")` (kind: unclear): linked to a test, with no apparent check\n    - src/lib.rs (current line 9) (kind: unclear): ripr could not tell whether a test checks it (analysis limited, not a verdict)\n"
        )
    );
}

/// #15335: `base_line` is additive on the serialized finding. It is left
/// out when absent, so an artifact written before the field existed and
/// one written now for a candidate-side finding read back the same.
#[test]
fn base_line_is_omitted_when_absent_and_reads_back() -> Result<(), serde_json::Error> {
    let mut finding = removed(ExposureClass::WeaklyExposed);
    let absent = serde_json::to_value(&finding)?;
    assert!(absent.get("base_line").is_none(), "{absent}");
    assert_eq!(serde_json::from_value::<Finding>(absent)?, finding);

    finding.base_line = Some(15);
    let present = serde_json::to_value(&finding)?;
    assert_eq!(present["base_line"], 15, "{present}");
    assert_eq!(serde_json::from_value::<Finding>(present)?, finding);
    Ok(())
}

#[test]
fn removed_row_reach_wording_is_independent_of_finding_reach() {
    use crate::domain::{CALLEE_ONLY_REACH_PREFIX, StageState};
    for (class, gloss) in [
        (
            ExposureClass::WeaklyExposed,
            "linked to a test, with only weak evidence of a check",
        ),
        (
            ExposureClass::ReachableUnrevealed,
            "linked to a test, with no apparent check",
        ),
    ] {
        for (state, summary) in [
            (StageState::Yes, "A test calls the changed owner"),
            (StageState::Unknown, "Reach is unknown"),
            (StageState::Yes, CALLEE_ONLY_REACH_PREFIX),
        ] {
            let mut finding = removed_at(2, "removed()", class.clone());
            finding.ripr.reach.state = state;
            finding.ripr.reach.summary = summary.to_string();
            let rows = removal_only_rows(std::path::Path::new("."), &[&finding], "--format");
            assert!(
                rows.is_some_and(
                    |(rows, _)| rows.ends_with(&format!("`removed()` (kind: unclear): {gloss}\n"))
                ),
                "{class:?}, {summary}"
            );
        }
    }
}

#[test]
fn removed_rows_are_bounded_and_drop_repeats() {
    let findings: Vec<Finding> = (1..=5)
        .map(|line| removed_at(line, "total = 0", ExposureClass::NoStaticPath))
        .collect();
    let mut refs: Vec<&Finding> = findings.iter().collect();
    // The same line, code and class twice is one row.
    refs.extend(findings.first());
    let (rows, all_listed) =
        removal_only_rows(std::path::Path::new("."), &refs, "--format").unwrap_or_default();
    assert!(!all_listed, "two lines are named only as a count");
    assert_eq!(
        rows.matches("`total = 0` (kind: unclear): no test path was found")
            .count(),
        3
    );
    assert!(
        rows.ends_with("    - 2 more: rerun with --format human-full\n"),
        "{rows}"
    );
}

#[test]
fn rows_are_withheld_from_every_mix_that_is_not_removal_only() {
    let weak = removed(ExposureClass::WeaklyExposed);
    let mut moved = removed(ExposureClass::NoStaticPath);
    moved.source_currentness = SourceCurrentness::MovedOrRenamed;
    let mut unresolved = removed(ExposureClass::Exposed);
    unresolved.source_currentness = SourceCurrentness::UnresolvedSubject;
    let root = std::path::Path::new(".");
    assert_eq!(removal_only_rows(root, &[&weak, &moved], "--format"), None);
    assert_eq!(removal_only_rows(root, &[&unresolved], "--format"), None);
    assert_eq!(removal_only_rows(root, &[], "--format"), None);
}

/// #20827: the removal broke a test, so that test is the thing to name.
#[test]
fn a_test_that_still_calls_the_removed_function_is_the_next_action() {
    let mut finding = removed(ExposureClass::NoStaticPath);
    let call = "`tax` was removed, but the test `taxed` (tests/t.rs:3) still calls it; update or delete that call";
    finding.missing.insert(0, call.to_string());
    let plain = removed(ExposureClass::NoStaticPath);
    assert_eq!(
        removal_only_safe_action_line(&[&plain, &finding, &finding], "--format"),
        Some(format!("  Safe next action: {call}\n"))
    );
    let rows = removal_only_rows(std::path::Path::new("."), &[&finding], "--format");
    assert!(
        rows.as_ref()
            .is_some_and(|(rows, _)| rows.contains(call) && !rows.contains("no test path")),
        "{rows:?}"
    );
}
