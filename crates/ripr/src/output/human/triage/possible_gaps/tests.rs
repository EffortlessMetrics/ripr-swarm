#![cfg(not(ripr_lib_test_skip = "output"))]
use super::super::tests::test_finding;
use super::{block, split};
use crate::domain::{ExposureClass, Finding, SourceCurrentness};
use std::path::{Path, PathBuf};

fn finding(id: &str, file: &str, line: usize, class: ExposureClass) -> Finding {
    let mut finding = test_finding(id);
    finding.probe.location.file = PathBuf::from(file);
    finding.probe.location.line = line;
    finding.class = class;
    finding.source_currentness = SourceCurrentness::CandidateCurrent;
    finding
}

fn old(id: &str, line: usize) -> Finding {
    let mut finding = finding(id, "src/c.rs", line, ExposureClass::WeaklyExposed);
    finding.source_currentness = SourceCurrentness::BaseDeleted;
    finding
}

fn text(scope: &[Finding]) -> String {
    let refs: Vec<&Finding> = scope.iter().collect();
    block(Path::new("."), scope, &refs, true).text
}

fn text_with_all(scope: &[Finding], all: &[Finding]) -> String {
    let refs: Vec<&Finding> = scope.iter().collect();
    block(Path::new("."), all, &refs, true).text
}

#[test]
fn possible_gaps_share_a_row_per_file_and_class_and_the_rest_is_counted() {
    let findings = [
        finding("u1", "src/a.rs", 3, ExposureClass::StaticUnknown),
        finding("w1", "src/a.rs", 9, ExposureClass::WeaklyExposed),
        finding("w2", "src/a.rs", 4, ExposureClass::WeaklyExposed),
        finding("w3", "src/a.rs", 5, ExposureClass::WeaklyExposed),
        finding("n1", "src/b.rs", 5, ExposureClass::NoStaticPath),
        finding("r1", "src/b.rs", 6, ExposureClass::ReachableUnrevealed),
        finding("u2", "src/a.rs", 9, ExposureClass::InfectionUnknown),
        finding("e1", "src/c.rs", 7, ExposureClass::Exposed),
        old("o1", 12),
    ];
    let text = text(&findings);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 6, "{text}");
    // #21212: the line no test path reaches leads, as in `Start here`.
    assert!(lines[0].ends_with("src/b.rs:5 (no path)"), "{text}");
    assert!(lines[1].ends_with("src/b.rs:6 (unrevealed)"), "{text}");
    assert!(lines[2].ends_with("src/a.rs:4-5 (weak)"), "{text}");
    // #22376: `u2` shares line 9, so that row names its finding.
    assert!(lines[3].ends_with("src/a.rs:9 (weak); id: w1"), "{text}");
    assert!(lines[4].contains("FILE:LINE"), "{text}");
    assert_eq!(
        lines[5],
        "  Not listed: 2 ripr could not judge, 1 the tests appear to notice, 1 in old code (not an edit target)"
    );
}

/// The sixth file is not dropped silently, and a run with no other possible
/// gap prints only the count.
#[test]
fn gaps_past_the_fifth_row_are_counted() {
    let findings: Vec<Finding> = (1..=6)
        .flat_map(|n| {
            let file = format!("src/f{n}.rs");
            [
                finding(&format!("{n}a"), &file, 1, ExposureClass::WeaklyExposed),
                finding(&format!("{n}b"), &file, 8, ExposureClass::WeaklyExposed),
            ]
        })
        .collect();
    let gaps = text(&findings);
    assert_eq!(gaps.matches("    - ").count(), 5, "{gaps}");
    assert!(
        gaps.ends_with("  Not listed: 2 more possible gaps\n"),
        "{gaps}"
    );
    assert_eq!(
        text(&[finding("u", "src/a.rs", 3, ExposureClass::StaticUnknown)]),
        "  Not listed: 1 ripr could not judge\n"
    );
}

#[test]
fn old_code_alone_and_a_row_with_a_command_id_keep_their_rows() {
    let only_old = [old("o1", 3), old("o2", 4)];
    let omitted: Vec<&Finding> = only_old.iter().collect();
    let (kept, compact) = split(&omitted, |_| false);
    assert_eq!((kept.len(), compact.len()), (2, 0));

    let current = [
        finding("routed", "src/a.rs", 3, ExposureClass::WeaklyExposed),
        finding("other", "src/a.rs", 4, ExposureClass::WeaklyExposed),
    ];
    let omitted: Vec<&Finding> = only_old.iter().chain(&current).collect();
    let (kept, compact) = split(&omitted, |finding| finding.id == "routed");
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept.first().map(|finding| finding.id.as_str()),
        Some("routed")
    );
    assert_eq!(compact.len(), 3);
}

/// Twelve separate line runs are all named; a thirteenth gives the covering
/// span and how many lines it stands for.
#[test]
fn a_row_with_many_separate_lines_gives_the_span_and_the_count() {
    let findings: Vec<Finding> = (1..=13)
        .map(|n| {
            finding(
                &format!("w{n}"),
                "src/a.rs",
                n * 3,
                ExposureClass::WeaklyExposed,
            )
        })
        .collect();
    let named = text(&findings[..12]);
    assert!(
        named.contains("src/a.rs:3, 6, 9, 12, 15, 18, 21, 24, 27, 30, 33, 36 (weak)\n"),
        "{named}"
    );
    let spanned = text(&findings);
    assert!(
        spanned.contains("src/a.rs:3-39 (13 distinct lines) (weak)\n"),
        "{spanned}"
    );
}

#[test]
fn unique_line_hidden_row_stays_file_line_only() {
    let hidden = [finding(
        "w1",
        "src/only.rs",
        4,
        ExposureClass::WeaklyExposed,
    )];
    let shown = text(&hidden);
    assert!(shown.contains("src/only.rs:4 (weak)\n"), "{shown}");
    assert!(
        !shown.contains("; id:"),
        "a unique line needs no finding id: {shown}"
    );
}

#[test]
fn shared_line_hidden_row_prints_finding_id() {
    let on_line = finding("hidden", "src/lib.rs", 2, ExposureClass::NoStaticPath);
    let sibling = finding("visible", "src/lib.rs", 2, ExposureClass::NoStaticPath);
    let all = [on_line, sibling];
    let shown = text_with_all(std::slice::from_ref(&all[0]), &all);
    assert!(shown.contains("; id: hidden\n"), "{shown}");
    assert!(
        shown.contains("FILE:LINE in place of the finding id"),
        "{shown}"
    );
}

#[test]
fn multiple_hidden_rows_on_the_same_line_each_print_an_id() {
    let first = finding("h1", "src/lib.rs", 2, ExposureClass::WeaklyExposed);
    let second = finding("h2", "src/lib.rs", 2, ExposureClass::NoStaticPath);
    let sibling = finding("shown", "src/lib.rs", 2, ExposureClass::ReachableUnrevealed);
    let scope = [first.clone(), second.clone()];
    let all = [first, second, sibling];
    let shown = text_with_all(&scope, &all);
    assert!(shown.contains("; id: h1\n"), "{shown}");
    assert!(shown.contains("; id: h2\n"), "{shown}");
}

#[test]
fn hidden_row_sharing_a_line_with_a_visible_finding_prints_id() {
    let hidden = finding("hidden", "src/lib.rs", 2, ExposureClass::NoStaticPath);
    let visible = finding("visible", "src/lib.rs", 2, ExposureClass::WeaklyExposed);
    let all = [hidden, visible];
    let shown = text_with_all(std::slice::from_ref(&all[0]), &all);
    assert!(shown.contains("; id: hidden\n"), "{shown}");
}

#[test]
fn five_row_cap_applies_after_ambiguous_rows_split() {
    let mut scope = Vec::new();
    let mut all = Vec::new();
    for n in 1..=6u8 {
        let id = format!("h{n}");
        let hidden = finding(&id, "src/a.rs", n as usize, ExposureClass::WeaklyExposed);
        let visible = finding(
            &format!("v{n}"),
            "src/a.rs",
            n as usize,
            ExposureClass::WeaklyExposed,
        );
        scope.push(hidden.clone());
        all.push(hidden);
        all.push(visible);
    }
    let shown = text_with_all(&scope, &all);
    assert_eq!(shown.matches("    - ").count(), 5, "{shown}");
    assert!(shown.contains("1 more possible gap"), "{shown}");
}
