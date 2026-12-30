use super::*;

fn entry(kind: &str, strength: &str, reason: &str) -> TestEvidenceEntry {
    TestEvidenceEntry {
        test_name: "test_foo".to_string(),
        file: "src/lib.rs".to_string(),
        line: 10,
        oracle_kind: kind.to_string(),
        oracle_strength: strength.to_string(),
        relation_reason: reason.to_string(),
        relation_confidence: "high".to_string(),
        assertion_shape: "exact value assertion".to_string(),
        exact_assertion_text: None,
        test_target_identity: Some("fixture".to_string()),
        has_test_target: true,
    }
}

#[test]
fn fingerprint_stable_under_reordering() {
    let a = vec![
        entry("exact_value", "strong", "direct_owner_call"),
        entry("broad_error", "weak", "same_test_file"),
    ];
    let b = vec![
        entry("broad_error", "weak", "same_test_file"),
        entry("exact_value", "strong", "direct_owner_call"),
    ];
    assert_eq!(
        TestEvidenceSummary::compute_fingerprint(&a),
        TestEvidenceSummary::compute_fingerprint(&b),
    );
}

#[test]
fn fingerprint_stable_under_duplicate_profiles() {
    let single = vec![entry("exact_value", "strong", "direct_owner_call")];
    let duplicate = vec![
        entry("exact_value", "strong", "direct_owner_call"),
        entry("exact_value", "strong", "direct_owner_call"),
    ];
    assert_eq!(
        TestEvidenceSummary::compute_fingerprint(&single),
        TestEvidenceSummary::compute_fingerprint(&duplicate),
    );
}

#[test]
fn fingerprint_changes_when_assertion_narrows() {
    let broad = vec![entry("broad_error", "weak", "direct_owner_call")];
    let exact = vec![entry("exact_value", "strong", "direct_owner_call")];
    assert_ne!(
        TestEvidenceSummary::compute_fingerprint(&broad),
        TestEvidenceSummary::compute_fingerprint(&exact),
    );
}

#[test]
fn fingerprint_stable_under_name_change() {
    let a = vec![entry("exact_value", "strong", "direct_owner_call")];
    let mut b = entry("exact_value", "strong", "direct_owner_call");
    b.test_name = "different_name".to_string();
    assert_eq!(
        TestEvidenceSummary::compute_fingerprint(&a),
        TestEvidenceSummary::compute_fingerprint(&[b]),
    );
}

#[test]
fn strongest_oracle_picks_highest_rank() {
    let entries = vec![
        entry("broad_error", "weak", "direct_owner_call"),
        entry("exact_value", "strong", "direct_owner_call"),
        entry("smoke_only", "smoke", "same_test_file"),
    ];
    assert_eq!(
        TestEvidenceSummary::strongest_oracle_from(&entries),
        "strong"
    );
}

#[test]
fn strongest_oracle_preserves_unknown_over_none() {
    let entries = vec![
        entry("unknown", "none", "same_test_file"),
        entry("unknown", "unknown", "same_test_file"),
    ];
    assert_eq!(
        TestEvidenceSummary::strongest_oracle_from(&entries),
        "unknown"
    );
}

#[test]
fn strongest_oracle_none_when_empty() {
    assert_eq!(TestEvidenceSummary::strongest_oracle_from(&[]), "none");
}

#[test]
fn empty_entries_produce_empty_fingerprint() {
    assert_eq!(TestEvidenceSummary::compute_fingerprint(&[]), "fp:");
}

#[test]
fn from_parts_orders_entries_and_tracks_missing_identity() {
    let weak = entry("broad_error", "weak", "direct_owner_call");
    let strong = entry("exact_value", "strong", "direct_owner_call");
    let summary = TestEvidenceSummary::from_parts(
        "gap:boundary",
        vec![weak, strong],
        &[
            " amount   == threshold ".to_string(),
            "amount == threshold".to_string(),
            "   ".to_string(),
        ],
    );

    assert_eq!(summary.related_tests[0].oracle_strength, "strong");
    assert_eq!(summary.strongest_oracle, "strong");
    assert_eq!(summary.missing_discriminator_count, 1);
    assert!(summary.fingerprint.ends_with("missing:amount == threshold"));
}

#[test]
fn resolving_missing_discriminator_changes_fingerprint() {
    let entries = vec![entry("exact_value", "strong", "direct_owner_call")];
    let before = TestEvidenceSummary::from_parts(
        "gap:boundary",
        entries.clone(),
        &["amount == threshold".to_string()],
    );
    let after = TestEvidenceSummary::from_parts("gap:boundary", entries, &[]);

    assert_ne!(before.fingerprint, after.fingerprint);
}

#[test]
fn literal_whitespace_changes_fingerprint_without_changing_entry_profile() {
    let compact = TestEvidenceSummary::from_parts(
        "gap:string",
        Vec::new(),
        &[r#"actual == "a b""#.to_string()],
    );
    let spaced = TestEvidenceSummary::from_parts(
        "gap:string",
        Vec::new(),
        &[r#"actual == "a  b""#.to_string()],
    );

    assert_ne!(compact.fingerprint, spaced.fingerprint);
}

#[test]
fn delimiter_partition_changes_fingerprint() {
    let left = TestEvidenceSummary::from_parts(
        "gap:delimiter",
        Vec::new(),
        &["a;b".to_string(), "c".to_string()],
    );
    let right = TestEvidenceSummary::from_parts(
        "gap:delimiter",
        Vec::new(),
        &["a".to_string(), "b;c".to_string()],
    );

    assert_ne!(left.fingerprint, right.fingerprint);
}

const LADDER: [&str; 6] = ["strong", "medium", "weak", "smoke", "unknown", "none"];

/// Each strength is its own strongest oracle, and any rung beats every
/// rung below it, so the ladder is read in full rather than at its ends.
#[test]
fn every_strength_rung_round_trips_and_outranks_the_rungs_below() {
    for (index, strength) in LADDER.iter().enumerate() {
        let alone = [entry("exact_value", strength, "direct_owner_call")];
        assert_eq!(
            TestEvidenceSummary::strongest_oracle_from(&alone),
            *strength,
            "{strength} alone"
        );
        for weaker in &LADDER[index + 1..] {
            let pair = [
                entry("exact_value", weaker, "direct_owner_call"),
                entry("exact_value", strength, "direct_owner_call"),
            ];
            assert_eq!(
                TestEvidenceSummary::strongest_oracle_from(&pair),
                *strength,
                "{strength} over {weaker}"
            );
        }
    }
}

#[test]
fn from_parts_orders_related_tests_down_the_strength_ladder() {
    let mut shuffled: Vec<TestEvidenceEntry> = LADDER
        .iter()
        .rev()
        .map(|strength| entry("exact_value", strength, "direct_owner_call"))
        .collect();
    shuffled.push(entry("exact_value", "unrecognized", "direct_owner_call"));
    shuffled.rotate_left(2);
    let summary = TestEvidenceSummary::from_parts("gap:ladder", shuffled, &[]);
    let order: Vec<&str> = summary
        .related_tests
        .iter()
        .map(|related| related.oracle_strength.as_str())
        .collect();
    assert_eq!(
        order,
        [
            "strong",
            "medium",
            "weak",
            "smoke",
            "unknown",
            "none",
            "unrecognized"
        ]
    );
}

#[test]
fn an_unrecognized_strength_reports_unknown_not_none() {
    let entries = [entry("exact_value", "unrecognized", "direct_owner_call")];
    assert_eq!(
        TestEvidenceSummary::strongest_oracle_from(&entries),
        "unknown"
    );
}
