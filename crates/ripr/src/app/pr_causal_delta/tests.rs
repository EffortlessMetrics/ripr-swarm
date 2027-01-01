use super::*;

fn item(
    gap_id: &str,
    owner: &str,
    file: &str,
    gap_state: &str,
    oracle: OracleStrength,
) -> SnapshotItem {
    SnapshotItem {
        gap_id: gap_id.to_string(),
        semantic_key: format!("{owner}|predicate|boundary|predicate_boundary|boundary"),
        state: CanonicalEvidenceState::new(
            owner,
            "predicate|boundary",
            "predicate_boundary|boundary",
            GapState::from(gap_state),
            oracle,
        ),
        file: file.to_string(),
        line: 10,
        seam_id: format!("seam-{gap_id}"),
        strength_truncated: false,
    }
}

fn snapshot(items: Vec<SnapshotItem>) -> Snapshot {
    Snapshot {
        available: true,
        status: "complete".to_string(),
        limitations: Vec::new(),
        items,
        unknown_items: 0,
    }
}

#[test]
fn base_head_comparison_does_not_use_line_proximity() -> Result<(), String> {
    let base = snapshot(vec![item(
        "gap:base",
        "owner",
        "src/base.rs",
        "actionable",
        OracleStrength::Strong,
    )]);
    let head = snapshot(vec![item(
        "gap:head",
        "owner",
        "tests/head.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    let deltas = value
        .get("deltas")
        .and_then(Value::as_array)
        .ok_or("missing deltas")?;
    if deltas[0]["delta_attribution"] != "weakened_by_change" {
        return Err(format!(
            "expected semantic match to be weakened, got {}",
            deltas[0]
        ));
    }
    Ok(())
}

#[test]
fn unavailable_base_is_comparison_unknown() -> Result<(), String> {
    let mut base = snapshot(Vec::new());
    base.available = false;
    base.status = "unavailable".to_string();
    base.limitations
        .push("base snapshot unavailable".to_string());
    let head = snapshot(vec![item(
        "gap:head",
        "owner",
        "src/lib.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    if value["deltas"][0]["delta_attribution"] != "comparison_unknown"
        || value["coverage"]["low_coverage_disclosed"] != true
    {
        return Err(format!("unavailable base did not fail closed: {value}"));
    }
    Ok(())
}

#[test]
fn ambiguous_semantic_mapping_fails_closed() -> Result<(), String> {
    let base = snapshot(vec![
        item(
            "gap:one",
            "owner",
            "src/a.rs",
            "actionable",
            OracleStrength::Weak,
        ),
        item(
            "gap:two",
            "owner",
            "src/b.rs",
            "actionable",
            OracleStrength::Weak,
        ),
    ]);
    let head = snapshot(vec![item(
        "gap:head",
        "owner",
        "src/c.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    if value["coverage"]["ambiguous_items"] != 1
        || value["deltas"][0]["delta_attribution"] != "comparison_unknown"
        || !value["deltas"][0]["base_state"].is_null()
    {
        return Err(format!("ambiguous comparison did not fail closed: {value}"));
    }
    Ok(())
}

#[test]
fn different_owner_cannot_be_mapped_as_a_move() -> Result<(), String> {
    let base = snapshot(vec![item(
        "gap:base",
        "owner-a",
        "src/old.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let head = snapshot(vec![item(
        "gap:head",
        "owner-b",
        "src/new.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    let delta = value["deltas"]
        .as_array()
        .and_then(|deltas| {
            deltas
                .iter()
                .find(|delta| delta["match_kind"] == "head_only")
        })
        .ok_or("missing head-only owner-mismatch delta")?;
    if delta["delta_attribution"] != "comparison_unknown" {
        return Err(format!("owner mismatch was mapped: {value}"));
    }
    Ok(())
}

#[test]
fn unmatched_base_identity_is_comparison_unknown() -> Result<(), String> {
    let base = snapshot(vec![item(
        "gap:base",
        "owner",
        "src/base.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let mut head_item = item(
        "gap:head",
        "owner",
        "src/head.rs",
        "different_behavior",
        OracleStrength::Weak,
    );
    head_item.semantic_key = "owner|different-behavior".to_string();
    let head = snapshot(vec![head_item]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    let delta = value["deltas"]
        .as_array()
        .and_then(|deltas| {
            deltas
                .iter()
                .find(|delta| delta["match_kind"] == "head_only")
        })
        .ok_or("missing head-only unmatched-base delta")?;
    if delta["delta_attribution"] != "comparison_unknown"
        || delta["comparison_confidence"] != "unknown"
    {
        return Err(format!("unmatched base was treated as causal: {value}"));
    }
    Ok(())
}

#[test]
fn moved_identity_is_explicitly_recorded() -> Result<(), String> {
    let base = snapshot(vec![item(
        "gap:stable",
        "owner",
        "src/old.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let head = snapshot(vec![item(
        "gap:stable",
        "owner",
        "src/new.rs",
        "actionable",
        OracleStrength::Weak,
    )]);
    let value = compare_snapshots("base", "head", &base, &head, &BTreeSet::new());
    if value["deltas"][0]["attribution_basis"]
        .as_array()
        .is_none_or(|bases| !bases.iter().any(|basis| basis == "rename_or_move_mapped"))
    {
        return Err(format!("move basis missing: {value}"));
    }
    Ok(())
}

fn seam_json(gap_id: &str, strength: &str) -> Value {
    seam_json_owned(gap_id, "owner", strength)
}

fn seam_json_owned(gap_id: &str, owner: &str, strength: &str) -> Value {
    json!({
        "seam_id": format!("seam-{gap_id}"),
        "file": "src/lib.rs",
        "line": 10,
        "kind": "predicate_boundary",
        "related_tests": [{"oracle_strength": strength}],
        "evidence_record": {
            "owner": owner,
            "seam_kind": "predicate",
            "canonical_item": {
                "canonical_gap_id": gap_id,
                "canonical_item_kind": "boundary",
                "evidence_class": "boundary",
                "gap_state": "actionable"
            }
        }
    })
}

fn observed_seam_json() -> Value {
    json!({
        "seam_id": "seam-observed",
        "file": "src/lib.rs",
        "line": 5,
        "kind": "predicate_boundary",
        "evidence_record": {
            "owner": "owner",
            "seam_kind": "predicate",
            "canonical_item": {
                "canonical_gap_id": null,
                "canonical_item_kind": "observed",
                "evidence_class": "coverage",
                "gap_state": "already_observed"
            }
        }
    })
}

fn snapshot_text(seams: &[Value]) -> String {
    json!({"run_status": "complete", "seams": seams}).to_string()
}

#[test]
fn observed_rows_without_gap_id_do_not_count_as_unknown() -> Result<(), String> {
    let text = snapshot_text(&[seam_json("gap:a", "strong"), observed_seam_json()]);
    let parsed = parse_snapshot(&text, "head")?;
    if parsed.items.len() != 1 || parsed.unknown_items != 0 {
        return Err(format!(
            "observed seam should be skipped without unknown inflation: {:?}",
            parsed
        ));
    }
    Ok(())
}

fn compare_text(base: &str, head: &str) -> Result<Value, String> {
    let base = parse_snapshot(base, "base")?;
    let head = parse_snapshot(head, "head")?;
    Ok(compare_snapshots(
        "base",
        "head",
        &base,
        &head,
        &BTreeSet::new(),
    ))
}

#[test]
fn duplicate_base_rows_withhold_the_snapshot_in_either_order() -> Result<(), String> {
    let head = snapshot_text(&[seam_json("gap:fixture", "strong")]);
    let mut seen = Vec::new();
    for order in [["weak", "strong"], ["strong", "weak"]] {
        let base = snapshot_text(&[
            seam_json("gap:fixture", order[0]),
            seam_json("gap:fixture", order[1]),
        ]);
        let value = compare_text(&base, &head)?;
        if value["coverage"]["complete"] != true && value["base"]["available"] == false {
            seen.push(value);
            continue;
        }
        return Err(format!("duplicate base rows were admitted: {value}"));
    }
    for value in &seen {
        let reasons = value["limitations"].to_string();
        if !reasons.contains("base snapshot repeats canonical gap id") {
            return Err(format!("reason does not name the base side: {value}"));
        }
        if value["deltas"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["delta_attribution"] == "resolved_by_change"
                    || row["delta_attribution"] == "weakened_by_change"
            })
        }) {
            return Err(format!("an order-selected relation was affirmed: {value}"));
        }
    }
    // Reversing the duplicate rows must not change the refusal.
    if seen[0]["deltas"] != seen[1]["deltas"] || seen[0]["coverage"] != seen[1]["coverage"] {
        return Err("row order changed the result".to_string());
    }
    Ok(())
}

#[test]
fn duplicate_head_rows_withhold_the_snapshot_and_name_the_head() -> Result<(), String> {
    let base = snapshot_text(&[seam_json("gap:fixture", "weak")]);
    let head = snapshot_text(&[
        seam_json("gap:fixture", "strong"),
        seam_json("gap:fixture", "strong"),
    ]);
    let value = compare_text(&base, &head)?;
    if value["head"]["available"] != false
        || value["coverage"]["complete"] != false
        || !value["limitations"]
            .to_string()
            .contains("head snapshot repeats canonical gap id")
    {
        return Err(format!("duplicate head rows were admitted: {value}"));
    }
    let ids = value["deltas"]
        .as_array()
        .ok_or("missing deltas")?
        .iter()
        .filter_map(|row| row["canonical_gap_id"].as_str())
        .collect::<Vec<_>>();
    let unique = ids.iter().collect::<HashSet<_>>();
    if ids.len() != unique.len() {
        return Err(format!("output repeats a gap id: {ids:?}"));
    }
    Ok(())
}

#[test]
fn more_than_three_repeated_ids_are_marked_as_truncated() -> Result<(), String> {
    let rows = ["a", "b", "c", "d"]
        .iter()
        .flat_map(|id| [seam_json(id, "weak"), seam_json(id, "weak")])
        .collect::<Vec<_>>();
    let snapshot = parse_snapshot(&snapshot_text(&rows), "head")?;
    let reason = snapshot.limitations.join(" ");
    if !reason.contains("a, b, c, ...;") {
        return Err(format!("truncation not marked: {reason}"));
    }
    Ok(())
}

#[test]
fn unique_ids_and_distinct_gaps_on_one_owner_are_unaffected() -> Result<(), String> {
    let base = snapshot_text(&[seam_json("gap:fixture", "weak")]);
    let head = snapshot_text(&[seam_json("gap:fixture", "strong")]);
    let value = compare_text(&base, &head)?;
    if value["coverage"]["complete"] != true
        || value["deltas"][0]["delta_attribution"] != "resolved_by_change"
    {
        return Err(format!("unique control changed: {value}"));
    }
    // Same owner and kind, genuinely different gap ids: not a collision.
    // The parser must accept both rows, not merely fail to withhold them.
    let two = snapshot_text(&[seam_json("gap:a", "weak"), seam_json("gap:b", "weak")]);
    let parsed = parse_snapshot(&two, "base")?;
    let mut ids = parsed
        .items
        .iter()
        .map(|item| item.gap_id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    if !parsed.available
        || !parsed.comparable()
        || ids != ["gap:a", "gap:b"]
        || !parsed.limitations.is_empty()
        || parsed.unknown_items != 0
    {
        return Err(format!(
            "distinct ids on one owner were not admitted intact: {parsed:?}"
        ));
    }
    // Comparing that two-row snapshot with itself keeps both gaps, complete.
    let value = compare_text(&two, &two)?;
    let rows = value["deltas"].as_array().ok_or("missing deltas")?;
    let out_ids = rows
        .iter()
        .filter_map(|row| row["canonical_gap_id"].as_str())
        .collect::<Vec<_>>();
    if value["coverage"]["complete"] != true
        || value["coverage"]["matched_items"] != 2
        || out_ids != ["gap:a", "gap:b"]
        || rows
            .iter()
            .any(|row| row["delta_attribution"] != "baseline_existing")
    {
        return Err(format!("two-row self comparison changed: {value}"));
    }
    Ok(())
}

fn delta_ids(value: &Value) -> Result<Vec<String>, String> {
    let mut ids = value["deltas"]
        .as_array()
        .ok_or("missing deltas")?
        .iter()
        .filter_map(|row| row["canonical_gap_id"].as_str().map(str::to_string))
        .collect::<Vec<_>>();
    ids.sort();
    Ok(ids)
}

fn all_unknown(value: &Value) -> Result<bool, String> {
    Ok(value["deltas"]
        .as_array()
        .ok_or("missing deltas")?
        .iter()
        .all(|row| {
            row["delta_attribution"] == "comparison_unknown"
                && row["comparison_confidence"] == "unknown"
        }))
}

#[test]
fn both_sides_invalid_yield_no_deltas_and_disclose_both_sides() -> Result<(), String> {
    let dup = snapshot_text(&[seam_json("gap:x", "weak"), seam_json("gap:x", "strong")]);
    let value = compare_text(&dup, &dup)?;
    let limitations = value["limitations"].to_string();
    if value["base"]["available"] != false
        || value["head"]["available"] != false
        || !value["deltas"].as_array().is_some_and(Vec::is_empty)
        || value["coverage"]["base_items"] != 0
        || value["coverage"]["head_items"] != 0
        || value["coverage"]["unknown_items"] != 2
        || value["coverage"]["complete"] != false
        || value["coverage"]["low_coverage_disclosed"] != true
        || !limitations.contains("base snapshot repeats canonical gap id")
        || !limitations.contains("head snapshot repeats canonical gap id")
    {
        return Err(format!("both-sides-invalid result is wrong: {value}"));
    }
    Ok(())
}

#[test]
fn one_invalid_base_keeps_the_valid_head_ids_as_unknown() -> Result<(), String> {
    let base = snapshot_text(&[seam_json("gap:x", "weak"), seam_json("gap:x", "strong")]);
    let head = snapshot_text(&[seam_json("gap:x", "strong"), seam_json("gap:y", "weak")]);
    let value = compare_text(&base, &head)?;
    if value["base"]["available"] != false
        || value["head"]["available"] != true
        || value["coverage"]["head_items"] != 2
        || value["coverage"]["base_items"] != 0
        || value["coverage"]["complete"] != false
        || delta_ids(&value)? != ["gap:x", "gap:y"]
        || !all_unknown(&value)?
    {
        return Err(format!("invalid-base result is wrong: {value}"));
    }
    Ok(())
}

#[test]
fn one_invalid_head_keeps_the_valid_base_ids_as_unknown() -> Result<(), String> {
    let base = snapshot_text(&[seam_json("gap:x", "weak"), seam_json("gap:y", "weak")]);
    let head = snapshot_text(&[seam_json("gap:x", "strong"), seam_json("gap:x", "weak")]);
    let value = compare_text(&base, &head)?;
    if value["head"]["available"] != false
        || value["base"]["available"] != true
        || value["coverage"]["base_items"] != 2
        || value["coverage"]["head_items"] != 0
        || value["coverage"]["complete"] != false
        || delta_ids(&value)? != ["gap:x", "gap:y"]
        || !all_unknown(&value)?
    {
        return Err(format!("invalid-head result is wrong: {value}"));
    }
    Ok(())
}

#[test]
fn duplicates_across_conflicting_owners_are_withheld_in_either_order() -> Result<(), String> {
    let head = snapshot_text(&[seam_json("gap:x", "strong")]);
    let forward = snapshot_text(&[
        seam_json_owned("gap:x", "owner_a", "weak"),
        seam_json_owned("gap:x", "owner_b", "strong"),
    ]);
    let reversed = snapshot_text(&[
        seam_json_owned("gap:x", "owner_b", "strong"),
        seam_json_owned("gap:x", "owner_a", "weak"),
    ]);
    let first = compare_text(&forward, &head)?;
    let second = compare_text(&reversed, &head)?;
    if first["base"]["available"] != false
        || first["coverage"]["complete"] != false
        || delta_ids(&first)? != ["gap:x"]
        || !all_unknown(&first)?
    {
        return Err(format!(
            "conflicting-owner duplicates were admitted: {first}"
        ));
    }
    if first != second {
        return Err(format!("row order changed the result: {first} vs {second}"));
    }
    Ok(())
}

/// #18061: the artifact names the commits it compared, so a consumer can
/// refuse a delta written for another head. An unresolved side records no
/// commit rather than an invented one.
#[test]
fn records_resolved_commits_beside_the_spelled_revisions() {
    let base = "1".repeat(40);
    let head = "2".repeat(40);
    let mut artifact = json!({
        "base": {"revision": "main", "status": "ok", "available": true},
        "head": {"revision": "HEAD", "status": "ok", "available": true},
    });
    record_resolved_commits(&mut artifact, Some(base.clone()), Some(head.clone()));
    assert_eq!(artifact["base"]["commit"], json!(base));
    assert_eq!(artifact["head"]["commit"], json!(head));
    assert_eq!(artifact["base"]["revision"], json!("main"));

    let mut unresolved = json!({"base": {"revision": "gone"}, "head": {"revision": "HEAD"}});
    record_resolved_commits(&mut unresolved, None, Some(head));
    assert!(unresolved["base"].get("commit").is_none());
    assert!(unresolved["head"].get("commit").is_some());
}

fn seam_json_rows(gap_id: &str, strengths: &[&str], total: usize) -> Value {
    let mut seam = seam_json(gap_id, "weak");
    seam["related_tests"] = strengths
        .iter()
        .map(|strength| json!({"oracle_strength": strength}))
        .collect();
    seam["related_tests_total"] = json!(total);
    seam
}

// #19196: `related_tests` is a capped prefix. A strong row past the cap is
// not in the snapshot, so eight weaker visible rows do not show that the
// seam's strongest oracle fell.
#[test]
fn a_capped_related_test_list_without_a_strong_row_decides_no_strength_relation()
-> Result<(), String> {
    let base = snapshot_text(&[seam_json_rows("gap:fixture", &["strong"], 1)]);
    let capped = snapshot_text(&[seam_json_rows("gap:fixture", &["medium"; 8], 9)]);
    for (label, value) in [
        ("capped head", compare_text(&base, &capped)?),
        ("capped base", compare_text(&capped, &base)?),
        ("capped both", compare_text(&capped, &capped)?),
    ] {
        let delta = &value["deltas"][0];
        if delta["delta_attribution"] != "comparison_unknown"
            || delta["comparison_confidence"] != "unknown"
            || value["coverage"]["unknown_items"] != 1
            || value["coverage"]["complete"] != false
        {
            return Err(format!(
                "{label}: a capped list decided a relation: {value}"
            ));
        }
    }

    // Controls. The whole list is present, so the fall is real.
    let complete = snapshot_text(&[seam_json_rows("gap:fixture", &["medium"; 8], 8)]);
    let value = compare_text(&base, &complete)?;
    if value["deltas"][0]["delta_attribution"] != "weakened_by_change" {
        return Err(format!("a complete list lost its relation: {value}"));
    }
    // A visible strong row is already the maximum, capped or not.
    let mut rows = vec!["medium"; 7];
    rows.push("strong");
    let capped_strong = snapshot_text(&[seam_json_rows("gap:fixture", &rows, 12)]);
    let value = compare_text(&base, &capped_strong)?;
    if value["deltas"][0]["delta_attribution"] != "changed_surface_existing"
        && value["deltas"][0]["delta_attribution"] != "baseline_existing"
    {
        return Err(format!(
            "a capped list with a strong row was withheld: {value}"
        ));
    }
    Ok(())
}

// #19196: a moved or renamed item has a new gap id at head. Head-side readers
// look the delta up by that id, so the row is keyed by it and the base id is
// kept beside it.
#[test]
fn a_mapped_delta_is_keyed_by_the_head_gap_id() -> Result<(), String> {
    let base = snapshot_text(&[seam_json("gap:before", "weak")]);
    let head = snapshot_text(&[seam_json("gap:after", "weak")]);
    let value = compare_text(&base, &head)?;
    let delta = &value["deltas"][0];
    if value["deltas"].as_array().map(Vec::len) != Some(1)
        || delta["match_kind"] != "rename_or_move"
        || delta["canonical_gap_id"] != "gap:after"
        || delta["base_canonical_gap_id"] != "gap:before"
    {
        return Err(format!("mapped row is not keyed by the head id: {value}"));
    }

    // An exact match has one id and carries no separate base id.
    let value = compare_text(&base, &base)?;
    let delta = &value["deltas"][0];
    if delta["canonical_gap_id"] != "gap:before" || delta.get("base_canonical_gap_id").is_some() {
        return Err(format!("exact row changed: {value}"));
    }
    Ok(())
}

/// #23777: a repair attempt's seam-file snapshot holds one production file's
/// seams and reads `run_status: complete`, so every gap outside that file
/// would read as removed or added in a PR delta. The snapshot is refused.
/// Control: the same seams under `"scope": "repo"` parse.
#[test]
fn seam_file_snapshot_is_refused_as_a_pr_delta_side() -> Result<(), String> {
    let seams = [seam_json("gap:a", "strong")];
    let whole = json!({"scope": "repo", "run_status": "complete", "seams": seams}).to_string();
    let parsed = parse_snapshot(&whole, "head")?;
    if parsed.items.len() != 1 {
        return Err(format!("the whole snapshot must parse: {parsed:?}"));
    }
    let scoped = json!({
        "scope": "seam_file",
        "scope_file": "src/pricing.rs",
        "run_status": "complete",
        "seams": seams
    })
    .to_string();
    let Err(refusal) = parse_snapshot(&scoped, "head") else {
        return Err("a seam-file snapshot must not stand for the repository".to_string());
    };
    if !refusal.starts_with("head snapshot: ")
        || !refusal.contains("covers only the seams of `src/pricing.rs`")
        || !refusal.contains("removed or added")
        || !refusal.contains("next step: rerun this command")
    {
        return Err(format!(
            "the refusal must name the scope and a step: {refusal}"
        ));
    }
    // A scope this reader cannot state is refused too; a null `scope_file`
    // names no file.
    let odd = json!({"scope": "directory", "run_status": "complete", "seams": seams}).to_string();
    if parse_snapshot(&odd, "base").is_ok() {
        return Err("an unknown scope must not stand for the repository".to_string());
    }
    let null_file = json!({
        "scope": "repo",
        "scope_file": null,
        "run_status": "complete",
        "seams": seams
    })
    .to_string();
    parse_snapshot(&null_file, "base")?;
    Ok(())
}
