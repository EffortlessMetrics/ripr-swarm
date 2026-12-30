#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{CONDITION, FIELD, OTHER, change_kind_rank};
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, ProbeFamily, SourceLocation};
use crate::output::human::triage::select_human_triage;
use crate::output::human::triage::tests::{test_finding, test_output};

const GAPS: [ExposureClass; 3] = [
    ExposureClass::WeaklyExposed,
    ExposureClass::ReachableUnrevealed,
    ExposureClass::NoStaticPath,
];
const OTHER_KINDS: [ProbeFamily; 6] = [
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
fn a_condition_leads_then_a_field_then_the_rest() {
    let condition = ProbeFamily::Predicate;
    let field = ProbeFamily::FieldConstruction;
    for class in &GAPS {
        assert_eq!(
            selected(vec![
                changed(1, class, &field),
                changed(9, class, &condition)
            ]),
            (Some(9), 1),
            "{class:?}"
        );
        for other in &OTHER_KINDS {
            for leading in [&condition, &field] {
                // The other gap is still in the run, behind the lead.
                assert_eq!(
                    selected(vec![changed(1, class, other), changed(9, class, leading)]),
                    (Some(9), 1),
                    "{class:?} {other:?} {leading:?}"
                );
            }
        }
    }
}

/// #22802 review: a moved boundary is the first test to write, a new label is
/// close to the last.
#[test]
fn a_changed_label_gains_nothing() {
    let field = |before: Option<&str>, after: &str| {
        let mut finding = changed(
            1,
            &ExposureClass::NoStaticPath,
            &ProbeFamily::FieldConstruction,
        );
        finding.probe.before = before.map(str::to_string);
        finding.probe.after = Some(after.to_string());
        change_kind_rank(&finding)
    };
    for (before, after) in [
        (Some("title: \"Old\","), "title: \"New\","),
        (
            Some("title: \"Old\".to_string(),"),
            "title: \"New\".into(),",
        ),
        (Some("row.title = \"Old\";"), "row.title = \"New\";"),
        // A preview language carries no old line.
        (None, "title: 'New',"),
        (None, "title: `New`,"),
        (None, "\"title\": \"New\","),
    ] {
        assert_eq!(field(before, after), OTHER, "{after}");
    }
    for (before, after) in [
        (Some("limit: 10,"), "limit: 20,"),
        (Some("title: name,"), "title: \"New\","),
        (Some("title: \"Old\","), "title: name,"),
        (None, "title: `New ${name}`,"),
        (None, "title: \"New \" + name + \"!\","),
        (None, "title,"),
        (None, "return { status: \"ready\", label };"),
    ] {
        assert_eq!(field(before, after), FIELD, "{after}");
    }
}

/// The Python preview reads a dictionary entry as a condition.
#[test]
fn a_python_dictionary_label_is_no_condition() {
    let rank = |line: &str| {
        let mut finding = changed(1, &ExposureClass::NoStaticPath, &ProbeFamily::Predicate);
        finding.probe.after = Some(line.to_string());
        change_kind_rank(&finding)
    };
    assert_eq!(rank("\"title\": \"New\","), OTHER);
    assert_eq!(rank("if mode == \"new\":"), CONDITION);
    assert_eq!(rank("if n >= 10:"), CONDITION);
}

/// #22802 review: a comparison with a text is a condition, whatever its operator.
#[test]
fn a_comparison_with_a_text_is_no_label() {
    for operator in ["==", "!=", "<=", ">=", "===", "!==", "<", ">"] {
        let line = |text: &str| format!("mode {operator} \"{text}\"");
        let mut finding = changed(1, &ExposureClass::NoStaticPath, &ProbeFamily::Predicate);
        finding.probe.before = Some(line("old"));
        finding.probe.after = Some(line("new"));
        assert_eq!(change_kind_rank(&finding), CONDITION, "{operator}");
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
    let elsewhere = changed(1, &class, &ProbeFamily::ReturnValue);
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
fn only_a_possible_gap_has_a_kind() {
    let rank =
        |class: &ExposureClass, family: &ProbeFamily| change_kind_rank(&changed(1, class, family));
    for class in &GAPS {
        assert_eq!(rank(class, &ProbeFamily::Predicate), CONDITION, "{class:?}");
        assert_eq!(
            rank(class, &ProbeFamily::FieldConstruction),
            FIELD,
            "{class:?}"
        );
    }
    for class in [
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::Exposed,
    ] {
        for family in [ProbeFamily::Predicate, ProbeFamily::FieldConstruction] {
            assert_eq!(rank(&class, &family), OTHER, "{class:?} {family:?}");
        }
    }
}
