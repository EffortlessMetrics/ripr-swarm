#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]
use super::super::{ArmSelection, PatternHead, input_head, judge_alternative, pattern_head};

fn judge(pattern: &str, input: &str) -> ArmSelection {
    judge_alternative(&pattern_head(pattern), &input_head(input))
}

#[test]
fn a_literal_payload_selects_only_the_equal_input() {
    assert_eq!(judge("Some(0)", "Some(0)"), ArmSelection::Selects);
    assert_eq!(judge("Some(0)", "Some(1)"), ArmSelection::SelectsOther);
    assert_eq!(judge("Some(0)", "None"), ArmSelection::SelectsOther);
    assert_eq!(judge("Pair(1, _)", "Pair(1, 9)"), ArmSelection::Selects);
    assert_eq!(
        judge("Pair(1, _)", "Pair(2, 9)"),
        ArmSelection::SelectsOther
    );
    assert_eq!(judge("Tag('a', v)", "Tag('a', 'z')"), ArmSelection::Selects);
}

#[test]
fn an_unreadable_payload_stays_unknown() {
    // A computed, cast or bound input payload may hold any value.
    assert_eq!(judge("Some(0)", "Some(n)"), ArmSelection::Unknown);
    assert_eq!(judge("Some(0)", "Some(0u16 as u8)"), ArmSelection::Unknown);
    // A literal of another kind, a different arity, a rest, a nested
    // variant, a range or a constant path refuses.
    assert_eq!(judge("Some(0)", "Some('0')"), ArmSelection::Unknown);
    assert_eq!(judge("Pair(1, _)", "Pair(1)"), ArmSelection::Unknown);
    assert_eq!(judge("Pair(1, ..)", "Pair(1, 2)"), ArmSelection::Unknown);
    assert_eq!(judge("Some(None)", "Some(None)"), ArmSelection::Unknown);
    assert_eq!(judge("Some(0..=3)", "Some(1)"), ArmSelection::Unknown);
    assert_eq!(judge("Some(limits::MAX)", "Some(1)"), ArmSelection::Unknown);
    // A struct payload is not read positionally.
    assert_eq!(
        judge("Point { x: 0, y }", "Point { x: 0, y: 1 }"),
        ArmSelection::Unknown
    );
}

#[test]
fn a_payload_free_pattern_keeps_its_reading() {
    assert!(matches!(
        pattern_head("Some(v)"),
        PatternHead::Variant {
            irrefutable: true,
            literals: None,
            ..
        }
    ));
    assert_eq!(judge("Some(_)", "Some(n)"), ArmSelection::Selects);
}
