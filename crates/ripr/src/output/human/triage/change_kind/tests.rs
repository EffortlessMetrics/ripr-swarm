#![cfg(not(ripr_lib_test_skip = "output"))]
use super::change_kind_rank;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, ProbeFamily, SourceLocation};
use crate::output::human::triage::select_human_triage;
use crate::output::human::triage::tests::{test_finding, test_output};

const GAPS: [ExposureClass; 3] = [
    ExposureClass::WeaklyExposed,
    ExposureClass::ReachableUnrevealed,
    ExposureClass::NoStaticPath,
];
const MIDDLE: [ProbeFamily; 4] = [
    ProbeFamily::Predicate,
    ProbeFamily::ReturnValue,
    ProbeFamily::ErrorPath,
    ProbeFamily::MatchArm,
];
const EFFECTS: [ProbeFamily; 2] = [ProbeFamily::CallDeletion, ProbeFamily::SideEffect];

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
        for family in MIDDLE.iter().chain(&EFFECTS) {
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
fn a_removed_call_or_effect_follows_an_equal_gap_on_a_later_line() {
    for class in &GAPS {
        for effect in &EFFECTS {
            for family in &MIDDLE {
                let earlier = changed(1, class, effect);
                let later = changed(9, class, family);
                assert_eq!(
                    selected(vec![earlier, later]),
                    (Some(9), 1),
                    "{class:?} {effect:?} {family:?}"
                );
            }
        }
    }
}

#[test]
fn the_other_kinds_keep_line_order() {
    for first in &MIDDLE {
        for second in &MIDDLE {
            let class = ExposureClass::WeaklyExposed;
            let findings = vec![changed(9, &class, second), changed(1, &class, first)];
            assert_eq!(selected(findings).0, Some(1), "{first:?} {second:?}");
        }
    }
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
fn a_finding_that_names_no_gap_is_not_ordered_by_kind() {
    for class in [
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::Exposed,
    ] {
        for family in [ProbeFamily::FieldConstruction, ProbeFamily::SideEffect] {
            assert_eq!(
                change_kind_rank(&changed(1, &class, &family)),
                1,
                "{class:?} {family:?}"
            );
        }
    }
}
