#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::gate::candidate_from_guidance_item;
use serde_json::json;

const NOT_ON_A_CHANGED_LINE: &str =
    crate::output::review_comments::SUMMARY_REASON_NO_SAFE_PLACEMENT;

fn card(canonical: Option<&str>, seam_id: &str, expression: &str, line: u64) -> Value {
    json!({
        "id": format!("ripr-review-{seam_id}"),
        "seam_id": seam_id,
        "canonical_gap_id": canonical,
        "kind": "predicate_boundary",
        "owner": "src/lib.rs::clip_distance",
        "grip_class": "weakly_gripped",
        "seam": {"file": "src/lib.rs", "line": line, "expression": expression},
        "placement": {"path": "src/lib.rs", "line": line},
    })
}

fn changed(canonical: &str, seam_id: &str, expression: &str, line: u64) -> GateCandidate {
    let card = card(Some(canonical), seam_id, expression, line);
    candidate_from_guidance_item("comments", &card, false)
}

fn unchanged(canonical: &str, seam_id: &str, expression: &str, line: u64) -> GateCandidate {
    let mut card = card(Some(canonical), seam_id, expression, line);
    card["summary_reason"] = json!(NOT_ON_A_CHANGED_LINE);
    candidate_from_guidance_item("summary_only", &card, false)
}

fn entry(canonical: Option<&str>, seam_id: Option<&str>, fallback: Option<&str>) -> Value {
    json!({"identity": {
        "canonical_gap_id": canonical,
        "seam_id": seam_id,
        "source_id": seam_id.map(|seam_id| format!("ripr-review-{seam_id}")),
        "fallback": fallback,
    }})
}

fn matches(candidates: &[GateCandidate], entries: &[Value]) -> Vec<BaselineMatch> {
    match_baseline(
        candidates,
        &baseline_index_from_value(&json!({"entries": entries})),
    )
}

fn new_gaps(candidates: &[GateCandidate], entries: &[Value]) -> Vec<bool> {
    matches(candidates, entries)
        .iter()
        .map(BaselineMatch::is_new)
        .collect()
}

#[test]
fn an_edited_predicate_at_the_baselined_offset_is_a_new_gap() {
    // #20364: `distance > 10` became `distance > 500` at the same offset, so
    // the seam id is unchanged and the gap is not.
    let edited = changed("gap:500", "seam-a", "distance > 500", 5);
    let baseline = [entry(
        Some("gap:10"),
        Some("seam-a"),
        Some("src/lib.rs:5:weakly_gripped"),
    )];
    let found = matches(std::slice::from_ref(&edited), &baseline);
    assert_eq!(
        found,
        [BaselineMatch::New(NewGap::ChangedSinceReview {
            divergence: "gap:10 -> gap:500".to_string()
        })]
    );
    assert!(
        found[0]
            .reason_suffix()
            .is_some_and(|reason| reason.contains("gap:10 -> gap:500"))
    );

    // Control: the same gap after its seam moved keeps its entry.
    let moved = changed("gap:10", "seam-moved", "distance > 10", 9);
    assert_eq!(matches(&[moved], &baseline), [BaselineMatch::Identity]);
}

#[test]
fn a_seam_id_still_joins_when_either_side_has_no_canonical_id() {
    let with_canonical = changed("gap:10", "seam-a", "distance > 10", 5);
    assert_eq!(
        matches(&[with_canonical], &[entry(None, Some("seam-a"), None)]),
        [BaselineMatch::Identity]
    );
    let without =
        candidate_from_guidance_item("comments", &card(None, "seam-a", "distance > 10", 5), false);
    assert_eq!(
        matches(&[without], &[entry(Some("gap:10"), Some("seam-a"), None)]),
        [BaselineMatch::Identity]
    );
}

#[test]
fn a_second_gap_with_a_baselined_identity_is_new() {
    // #20365: `distance < 10` beside a reviewed `distance > 10` shares its
    // missing value, and so its canonical id.
    let reviewed = changed("gap:10", "seam-a", "distance > 10", 5);
    let added = changed("gap:10", "seam-b", "distance < 10", 6);
    let baseline = [entry(Some("gap:10"), Some("seam-a"), None)];
    for (candidates, expected) in [
        ([reviewed.clone(), added.clone()], [false, true]),
        ([added.clone(), reviewed.clone()], [true, false]),
    ] {
        assert_eq!(new_gaps(&candidates, &baseline), expected);
    }
    assert_eq!(
        matches(&[reviewed.clone(), added.clone()], &baseline)[1],
        BaselineMatch::New(NewGap::ExceedsBaseline {
            entries: 1,
            present: 2
        })
    );

    // Control: two reviewed entries cover both gaps, wherever they moved.
    let both = [
        entry(Some("gap:10"), Some("seam-old-a"), None),
        entry(Some("gap:10"), Some("seam-old-b"), None),
    ];
    assert_eq!(new_gaps(&[reviewed, added], &both), [false, false]);
}

#[test]
fn an_unchanged_gap_takes_the_entry_before_a_changed_one() {
    // The insertion moved the reviewed gap, so no seam id agrees.
    let added = changed("gap:10", "seam-c", "distance < 10", 5);
    let reviewed = unchanged("gap:10", "seam-b", "distance > 10", 6);
    let baseline = [entry(Some("gap:10"), Some("seam-a"), None)];
    assert_eq!(
        new_gaps(&[added.clone(), reviewed], &baseline),
        [true, false]
    );

    // With both on changed lines nothing says which one was reviewed.
    let moved = changed("gap:10", "seam-b", "distance > 10", 6);
    assert_eq!(new_gaps(&[added, moved], &baseline), [true, true]);
}

#[test]
fn an_entry_two_unchanged_gaps_compete_for_does_not_cover_an_added_one() {
    // One of the two unchanged gaps was reviewed and nothing says which, so
    // the entry covers neither. It must not pass to the added gap instead.
    let first = unchanged("gap:10", "seam-b", "distance > 10", 6);
    let second = unchanged("gap:10", "seam-c", "10 < distance", 8);
    let added = changed("gap:10", "seam-d", "distance < 10", 5);
    let candidates = [added, first, second];
    let one = [entry(Some("gap:10"), Some("seam-a"), None)];
    assert_eq!(new_gaps(&candidates, &one), [true, true, true]);

    // Control: two entries cover both unchanged gaps, and only those.
    let two = [
        entry(Some("gap:10"), Some("seam-old-a"), None),
        entry(Some("gap:10"), Some("seam-old-b"), None),
    ];
    assert_eq!(new_gaps(&candidates, &two), [true, false, false]);
}

#[test]
fn a_suppressed_gap_does_not_take_the_entry_of_a_visible_one() {
    let suppressed = candidate_from_guidance_item(
        "suppressed",
        &card(Some("gap:10"), "seam-b", "distance < 10", 5),
        true,
    );
    let visible = changed("gap:10", "seam-c", "distance > 10", 6);
    assert_eq!(
        new_gaps(
            &[suppressed, visible],
            &[entry(Some("gap:10"), Some("seam-a"), None)]
        ),
        [true, false]
    );
}

#[test]
fn a_baselined_rust_check_gap_survives_a_file_move() {
    let baseline = [entry(
        Some("gap:rust:src/lib.rs:clip_distance:predicate_boundary:predicate:distance==10"),
        None,
        Some("src/lib.rs:5:weakly_exposed"),
    )];
    let mut moved = card(
        Some("gap:hash"),
        "seam-moved",
        "distance > 10",
        1377,
    );
    moved["seam"]["file"] = json!("src/metrics.rs");
    moved["owner"] = json!("src/metrics.rs::clip_distance");
    let moved = candidate_from_guidance_item("comments", &moved, false);
    assert_eq!(matches(&[moved], &baseline), [BaselineMatch::Identity]);
}

#[test]
fn a_moved_file_with_a_genuinely_new_gap_still_blocks_under_baseline_check() {
    let baseline = [entry(
        Some("gap:rust:src/lib.rs:clip_distance:predicate_boundary:predicate:distance==10"),
        None,
        Some("src/lib.rs:5:weakly_exposed"),
    )];
    let mut new_gap = card(
        Some("gap:other"),
        "seam-new",
        "distance < 10",
        6,
    );
    new_gap["seam"]["file"] = json!("src/metrics.rs");
    new_gap["owner"] = json!("src/metrics.rs::clip_distance");
    let new_gap = candidate_from_guidance_item("comments", &new_gap, false);
    assert_eq!(
        matches(&[new_gap], &baseline),
        [BaselineMatch::New(NewGap::Unlisted)]
    );
}

#[test]
fn a_duplicate_behavioral_identity_does_not_over_credit_a_second_gap() {
    let baseline = [entry(
        Some("gap:10"),
        Some("seam-a"),
        Some("src/lib.rs:5:weakly_gripped"),
    )];
    let first = unchanged("gap:10", "seam-lib", "distance > 10", 5);
    let second = unchanged("gap:10", "seam-metrics", "distance > 10", 8);
    assert_eq!(
        new_gaps(&[first.clone(), second], &baseline),
        [false, true]
    );
}

#[test]
fn a_whole_repository_entry_covers_the_gap_check_names() {
    // #20363: `--from-check` records the id `ripr check` prints.
    let baseline = [entry(
        Some("gap:rust:src/lib.rs:clip_distance:predicate_boundary:predicate:distance==10"),
        None,
        Some("src/lib.rs:5:weakly_exposed"),
    )];
    let same = changed("gap:hash", "seam-a", "distance > 10", 5);
    assert_eq!(matches(&[same], &baseline), [BaselineMatch::Identity]);

    let edited = changed("gap:other", "seam-a", "distance > 500", 5);
    assert_eq!(
        matches(&[edited], &baseline),
        [BaselineMatch::New(NewGap::Unlisted)]
    );

    // Another kind of gap on the same expression is not the reviewed one.
    let mut other_kind = card(Some("gap:hash"), "seam-a", "distance > 10", 5);
    other_kind["kind"] = json!("return_value");
    let other_kind = candidate_from_guidance_item("comments", &other_kind, false);
    assert_eq!(
        matches(&[other_kind], &baseline),
        [BaselineMatch::New(NewGap::Unlisted)]
    );
}

#[test]
fn a_card_for_another_language_has_no_check_gap_id() {
    let mut python = card(Some("gap:hash"), "seam-a", "distance > 10", 5);
    python["seam"]["file"] = json!("src/lib.py");
    let python = candidate_from_guidance_item("comments", &python, false);
    assert_eq!(python.check_gap_id, None);
}
