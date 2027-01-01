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
    entry_at(canonical, seam_id, fallback, None)
}

fn entry_at(
    canonical: Option<&str>,
    seam_id: Option<&str>,
    fallback: Option<&str>,
    path: Option<&str>,
) -> Value {
    json!({
        "identity": {
            "canonical_gap_id": canonical,
            "seam_id": seam_id,
            "source_id": seam_id.map(|seam_id| format!("ripr-review-{seam_id}")),
            "fallback": fallback,
        },
        "path": path,
        "review": {"owner": null},
    })
}

fn rust_card(
    file: &str,
    owner: &str,
    canonical: Option<&str>,
    seam_id: &str,
    expression: &str,
    line: u64,
) -> Value {
    json!({
        "id": format!("ripr-review-{seam_id}"),
        "seam_id": seam_id,
        "canonical_gap_id": canonical,
        "kind": "predicate_boundary",
        "owner": owner,
        "grip_class": "weakly_gripped",
        "seam": {"file": file, "line": line, "expression": expression},
        "placement": {"path": file, "line": line},
    })
}

fn matches(candidates: &[GateCandidate], entries: &[Value]) -> Vec<BaselineMatch> {
    matches_at(std::path::Path::new("."), candidates, entries)
}

fn matches_at(
    root: &std::path::Path,
    candidates: &[GateCandidate],
    entries: &[Value],
) -> Vec<BaselineMatch> {
    match_baseline(
        candidates,
        &baseline_index_from_value(&json!({"entries": entries})),
        &BaselineRelocationContext::from_root(root),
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

#[test]
fn a_moved_rust_check_gap_keeps_its_baseline_entry_without_rehashing_canonical_ids()
-> Result<(), String> {
    // #20369: canonical ids still carry the file-qualified owner; relocation
    // joins on the file-agnostic `gap:rust:` key only after the owner leaves
    // the recorded file at the evaluated head.
    use crate::analysis::language::rust_gap_id_for_seam_shape;
    use crate::analysis::seams::SeamKind;
    use std::fs;

    const EXPRESSION: &str = "distance > 10";
    let old_check = rust_gap_id_for_seam_shape(
        "src/lib.rs",
        "src/lib.rs::clip_distance",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    let new_check = rust_gap_id_for_seam_shape(
        "src/metrics.rs",
        "src/metrics.rs::clip_distance",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    assert_ne!(old_check, new_check);

    let root = std::env::temp_dir().join(format!("ripr-20369-move-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(root.join("src/lib.rs"), "pub fn other() {}\n").map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/metrics.rs"),
        "pub fn clip_distance(x: u32) -> u32 { if x > 10 { x } else { 0 } }\n",
    )
    .map_err(|error| error.to_string())?;

    let baseline = [entry_at(
        Some(old_check.as_str()),
        None,
        Some("src/lib.rs:5:weakly_exposed"),
        Some("src/lib.rs"),
    )];
    let moved = candidate_from_guidance_item(
        "comments",
        &rust_card(
            "src/metrics.rs",
            "src/metrics.rs::clip_distance",
            Some("gap:new-hash"),
            "seam-moved",
            EXPRESSION,
            1,
        ),
        false,
    );
    assert_eq!(moved.check_gap_id.as_deref(), Some(new_check.as_str()));
    assert_eq!(
        matches_at(&root, &[moved], &baseline),
        [BaselineMatch::Identity]
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_second_rust_gap_with_the_same_short_owner_blocks_while_the_first_remains() -> Result<(), String>
{
    use crate::analysis::language::rust_gap_id_for_seam_shape;
    use crate::analysis::seams::SeamKind;
    use std::fs;

    const EXPRESSION: &str = "amount == threshold";
    let check_a = rust_gap_id_for_seam_shape(
        "src/a.rs",
        "src/a.rs::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    let check_c = rust_gap_id_for_seam_shape(
        "src/c.rs",
        "src/c.rs::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;

    let root = std::env::temp_dir().join(format!("ripr-20369-dup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/a.rs"),
        "pub fn fee(amount: u32, threshold: u32) -> u32 { if amount >= threshold { amount - 5 } else { amount } }\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/c.rs"),
        "pub fn fee(amount: u32, threshold: u32) -> u32 { amount }\n",
    )
    .map_err(|error| error.to_string())?;

    let baseline = [entry_at(
        Some(check_a.as_str()),
        None,
        Some("src/a.rs:3:weakly_exposed"),
        Some("src/a.rs"),
    )];
    let at_a = candidate_from_guidance_item(
        "comments",
        &rust_card(
            "src/a.rs",
            "src/a.rs::fee",
            Some("gap:a"),
            "seam-a",
            EXPRESSION,
            1,
        ),
        false,
    );
    let at_c = candidate_from_guidance_item(
        "comments",
        &rust_card(
            "src/c.rs",
            "src/c.rs::fee",
            Some("gap:c"),
            "seam-c",
            EXPRESSION,
            1,
        ),
        false,
    );
    assert_eq!(at_a.check_gap_id.as_deref(), Some(check_a.as_str()));
    assert_eq!(at_c.check_gap_id.as_deref(), Some(check_c.as_str()));
    assert_eq!(
        matches_at(&root, &[at_a, at_c], &baseline)
            .iter()
            .map(BaselineMatch::is_new)
            .collect::<Vec<_>>(),
        vec![false, true]
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn an_impl_function_that_stays_blocks_a_new_gap_in_another_file() -> Result<(), String> {
    use crate::analysis::language::rust_gap_id_for_seam_shape;
    use crate::analysis::seams::SeamKind;
    use std::fs;

    const EXPRESSION: &str = "amount == threshold";
    let check_a = rust_gap_id_for_seam_shape(
        "src/a.rs",
        "src/a.rs::impl A::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    let check_c = rust_gap_id_for_seam_shape(
        "src/c.rs",
        "src/c.rs::impl A::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    assert_ne!(check_a, check_c);

    let root = std::env::temp_dir().join(format!("ripr-20369-impl-dup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/a.rs"),
        "struct A;\nimpl A { pub fn fee(amount: u32, threshold: u32) -> u32 { if amount >= threshold { amount - 5 } else { amount } } }\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/c.rs"),
        "struct A;\nimpl A { pub fn fee(amount: u32, threshold: u32) -> u32 { amount } }\n",
    )
    .map_err(|error| error.to_string())?;

    let baseline = [entry_at(
        Some(check_a.as_str()),
        None,
        Some("src/a.rs:3:weakly_exposed"),
        Some("src/a.rs"),
    )];
    let at_c = candidate_from_guidance_item(
        "comments",
        &rust_card(
            "src/c.rs",
            "src/c.rs::impl A::fee",
            Some("gap:c"),
            "seam-c",
            EXPRESSION,
            2,
        ),
        false,
    );
    assert_eq!(
        matches_at(&root, &[at_c], &baseline),
        [BaselineMatch::New(NewGap::Unlisted)]
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_missing_recorded_file_allows_relocating_the_gap() -> Result<(), String> {
    use crate::analysis::language::rust_gap_id_for_seam_shape;
    use crate::analysis::seams::SeamKind;
    use std::fs;

    const EXPRESSION: &str = "amount == threshold";
    let old_check = rust_gap_id_for_seam_shape(
        "src/a.rs",
        "src/a.rs::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    let new_check = rust_gap_id_for_seam_shape(
        "src/b.rs",
        "src/b.rs::fee",
        SeamKind::PredicateBoundary,
        EXPRESSION,
    )
    .ok_or_else(|| "rust gap id".to_string())?;

    let root = std::env::temp_dir().join(format!("ripr-20369-missing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/b.rs"),
        "pub fn fee(amount: u32, threshold: u32) -> u32 { if amount >= threshold { amount - 5 } else { amount } }\n",
    )
    .map_err(|error| error.to_string())?;

    let baseline = [entry_at(
        Some(old_check.as_str()),
        None,
        Some("src/a.rs:1:weakly_exposed"),
        Some("src/a.rs"),
    )];
    let moved = candidate_from_guidance_item(
        "comments",
        &rust_card(
            "src/b.rs",
            "src/b.rs::fee",
            Some("gap:b"),
            "seam-b",
            EXPRESSION,
            1,
        ),
        false,
    );
    assert_eq!(moved.check_gap_id.as_deref(), Some(new_check.as_str()));
    assert_eq!(
        matches_at(&root, &[moved], &baseline),
        [BaselineMatch::Identity]
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}
