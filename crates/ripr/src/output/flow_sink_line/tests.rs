#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::domain::{FlowSinkFact, FlowSinkKind};

fn sink(kind: FlowSinkKind, text: &str) -> FlowSinkFact {
    FlowSinkFact {
        kind,
        text: text.to_string(),
        line: 3,
        owner: None,
    }
}

#[test]
fn distinct_text_keeps_label_text_tail() {
    let line = flow_sink_evidence_line(&sink(FlowSinkKind::ReturnValue, "amount - 10"));
    assert_eq!(
        line,
        "local flow reaches returned value: amount - 10 (line 3)"
    );
}

#[test]
fn text_restating_label_collapses_duplication() {
    let line = flow_sink_evidence_line(&sink(FlowSinkKind::Unknown, "unknown sink"));
    assert_eq!(line, "local flow reaches unknown sink (line 3)");
    assert!(!line.contains("unknown sink: unknown sink"));
}

#[test]
fn unknown_kind_carries_a_meaning_gloss() {
    // #8744: the label names the producer's failure to classify, not a
    // property of the code; the human surfaces append this meaning.
    assert_eq!(
        flow_sink_kind_meaning(&FlowSinkKind::Unknown),
        Some(
            "ripr could not classify where the changed value ends up; \
                 propagation confidence is limited"
        )
    );
    assert_eq!(flow_sink_kind_meaning(&FlowSinkKind::ReturnValue), None);
}
