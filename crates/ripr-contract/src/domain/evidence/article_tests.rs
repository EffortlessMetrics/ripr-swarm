use super::{OracleKind, indefinite_article};

#[test]
fn vowel_initial_oracle_kinds_take_an() {
    // Closed set: every vowel-sound-initial member must keep taking "an"
    // so the narrative templates below stay grammatical. "unknown" starts
    // with a vowel letter; "whole_object_equality" is spelled with a vowel
    // letter but pronounced with a consonant 'w' and takes "a".
    for kind in [
        OracleKind::ExactValue,
        OracleKind::ExactErrorVariant,
        OracleKind::Unknown,
    ] {
        assert_eq!(indefinite_article(kind.as_str()), "an", "{kind:?}");
    }
}

#[test]
fn consonant_initial_oracle_kinds_take_a() {
    for kind in [
        OracleKind::WholeObjectEquality,
        OracleKind::Snapshot,
        OracleKind::RelationalCheck,
        OracleKind::BroadError,
        OracleKind::SmokeOnly,
        OracleKind::MockExpectation,
        OracleKind::GuardedResultMatch,
    ] {
        assert_eq!(indefinite_article(kind.as_str()), "a", "{kind:?}");
    }
}

#[test]
fn article_skips_leading_non_alphanumerics() {
    assert_eq!(indefinite_article("`exact_value`"), "an");
    assert_eq!(indefinite_article("`snapshot`"), "a");
    assert_eq!(indefinite_article(""), "a");
}
