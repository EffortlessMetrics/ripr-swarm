#![cfg(not(ripr_lib_test_skip = "output"))]
use super::is_changed_field_gap;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, ProbeFamily, SourceLocation};
use crate::output::human::triage::select_human_triage;
use crate::output::human::triage::tests::{test_finding, test_output};

const GAPS: [ExposureClass; 3] = [
    ExposureClass::WeaklyExposed,
    ExposureClass::ReachableUnrevealed,
    ExposureClass::NoStaticPath,
];
const OTHER_KINDS: [ProbeFamily; 7] = [
    ProbeFamily::Predicate,
    ProbeFamily::ReturnValue,
    ProbeFamily::ErrorPath,
    ProbeFamily::MatchArm,
    ProbeFamily::CallDeletion,
    ProbeFamily::SideEffect,
    ProbeFamily::StaticUnknown,
];

fn changed(line: usize, class: &ExposureClass, family: &ProbeFamily) -> Finding {
    let mut finding = test_finding(&format!("finding:{line}"));
    finding.probe.location = SourceLocation::new("src/lib.rs", line, 1);
    finding.probe.family = family.clone();
    finding.class = class.clone();
    finding
}

/// The selected line, and how many findings the run still counts.
fn selected(findings: Vec<Finding>) -> (Option<usize>, usize) {
    let output = test_output(findings);
    let triage = select_human_triage(&output, &RiprConfig::default());
    let line = triage.selected.map(|finding| finding.probe.location.line);
    (line, triage.omitted.len())
}

#[test]
fn a_changed_field_leads_an_equal_gap_on_an_earlier_line() {
    for class in &GAPS {
        for family in &OTHER_KINDS {
            let earlier = changed(1, class, family);
            let field = changed(9, class, &ProbeFamily::FieldConstruction);
            // The other gap is still in the run, behind the lead.
            assert_eq!(
                selected(vec![earlier, field]),
                (Some(9), 1),
                "{class:?} {family:?}"
            );
        }
    }
}

#[test]
fn the_other_kinds_keep_line_order() {
    for first in &OTHER_KINDS {
        for second in &OTHER_KINDS {
            let class = ExposureClass::WeaklyExposed;
            let findings = vec![changed(9, &class, second), changed(1, &class, first)];
            assert_eq!(selected(findings).0, Some(1), "{first:?} {second:?}");
        }
    }
}

/// The rule picks the line. Of two findings on that line the first one still
/// leads, so a line does not lose its test stub to the field inside it.
#[test]
fn the_first_finding_of_the_chosen_line_leads() {
    let class = ExposureClass::WeaklyExposed;
    let elsewhere = changed(1, &class, &ProbeFamily::Predicate);
    let mut whole_line = changed(9, &class, &ProbeFamily::ErrorPath);
    whole_line.id = "finding:whole-line".to_string();
    let field = changed(9, &class, &ProbeFamily::FieldConstruction);
    let output = test_output(vec![elsewhere, whole_line, field]);
    let triage = select_human_triage(&output, &RiprConfig::default());
    assert_eq!(
        triage.selected.map(|finding| finding.id.as_str()),
        Some("finding:whole-line")
    );
}

/// The kind only breaks a tie: a finding that is stronger on an earlier key
/// keeps its lead over a changed field.
#[test]
fn an_earlier_key_beats_the_kind_of_change() {
    let mut surer = changed(1, &ExposureClass::WeaklyExposed, &ProbeFamily::SideEffect);
    let field = changed(
        9,
        &ExposureClass::WeaklyExposed,
        &ProbeFamily::FieldConstruction,
    );
    surer.confidence = field.confidence + 0.1;
    assert_eq!(selected(vec![surer, field]).0, Some(1));
}

#[test]
fn only_a_possible_gap_counts_as_a_changed_field_gap() {
    let field = |class: &ExposureClass| changed(1, class, &ProbeFamily::FieldConstruction);
    for class in &GAPS {
        assert!(is_changed_field_gap(&field(class)), "{class:?}");
    }
    for class in [
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::Exposed,
    ] {
        assert!(!is_changed_field_gap(&field(&class)), "{class:?}");
    }
}
