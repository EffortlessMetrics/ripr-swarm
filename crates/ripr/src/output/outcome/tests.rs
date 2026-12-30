#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn snapshot_with_head(head: Option<&str>) -> Value {
    match head {
        Some(head) => serde_json::json!({
            "schema_version": "0.3",
            "artifact": { "repository": { "root": "/w", "head": head } },
        }),
        // The shape `ripr pilot` writes: no artifact identity at all.
        None => serde_json::json!({ "schema_version": "0.3" }),
    }
}

fn head_provenance_disclosure(before: &Value, after: &Value) -> String {
    OutcomeHeadIdentity {
        before: ReportedHead::read(before),
        after: ReportedHead::read(after),
    }
    .disclosure()
}

/// Two legacy repo-exposure artifacts naming the same commit still agree.
#[test]
fn head_disclosure_reports_matching_heads_instead_of_claiming_none_exist() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let line = head_provenance_disclosure(
        &snapshot_with_head(Some(head)),
        &snapshot_with_head(Some(head)),
    );
    assert!(line.contains(head), "the head must be named: {line}");
    assert!(
        line.contains("same commit"),
        "matching heads must be reported as agreement: {line}"
    );
    assert!(
        !line.contains("do not carry a head SHA") && !line.contains("does not carry a head SHA"),
        "must not claim the artifacts lack a head they carry: {line}"
    );
}

#[test]
fn head_disclosure_names_both_heads_when_they_differ() {
    let before = "1111111111111111111111111111111111111111";
    let after = "2222222222222222222222222222222222222222";
    let line = head_provenance_disclosure(
        &snapshot_with_head(Some(before)),
        &snapshot_with_head(Some(after)),
    );
    assert!(
        line.contains(before) && line.contains(after),
        "both heads must be named so the reader can see the gap: {line}"
    );
    assert!(
        line.contains("may include changes other than"),
        "differing heads must warn that movement is not attributable: {line}"
    );
}

/// The original warning is kept exactly where it is true, and `pilot`'s
/// own repo-exposure artifact is that case.
#[test]
fn head_disclosure_keeps_the_warning_when_either_side_has_no_head() {
    for (before, after) in [
        (None, None),
        (Some("3333333333333333333333333333333333333333"), None),
        (None, Some("3333333333333333333333333333333333333333")),
    ] {
        let line =
            head_provenance_disclosure(&snapshot_with_head(before), &snapshot_with_head(after));
        assert!(
            line.contains("does not carry a repository head"),
            "a missing head must keep the warning ({before:?}, {after:?}): {line}"
        );
    }
}

/// `repo_exposure_artifact_metadata` substitutes a placeholder when
/// `git rev-parse HEAD` fails. Treating one as a head would print "both
/// snapshots report repository head unavailable".
///
/// The cases beyond today's `"unavailable"` are the point: the reader asks
/// the producer's `is_full_sha` rather than matching that one spelling, so
/// a renamed sentinel, a short SHA, or a non-hex value is still unusable
/// as a head. A reader coupled to the string would pass every line below the
/// first.
#[test]
fn head_disclosure_reports_malformed_head_fields() {
    for placeholder in [
        "unavailable",
        "not_available",
        "none",
        "2bd22c0b",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        "2bd22c0b0718157870e2e78c9a70b9da1c9c1b2",
    ] {
        let line = head_provenance_disclosure(
            &snapshot_with_head(Some(placeholder)),
            &snapshot_with_head(Some(placeholder)),
        );
        assert!(
            line.contains("malformed repository head") && !line.contains(placeholder),
            "{placeholder:?} is not a Git object name and must be disclosed as malformed: {line}"
        );
    }
}

#[test]
fn targeted_test_outcome_report_buckets_seam_movement() -> Result<(), String> {
    let mut before_moved = targeted_static_seam("seam-moved", "weakly_gripped");
    before_moved.missing_discriminators = vec!["threshold equality".to_string()];
    before_moved.oracle_strength = "weak".to_string();
    let before = vec![
        before_moved,
        targeted_static_seam("seam-regressed", "weakly_gripped"),
        targeted_static_seam("seam-same", "strongly_gripped"),
        targeted_static_seam("seam-removed", "ungripped"),
    ];

    let mut after_moved = targeted_static_seam("seam-moved", "strongly_gripped");
    after_moved.observed_values = vec!["50".to_string(), "100".to_string()];
    after_moved.oracle_strength = "strong".to_string();
    let after = vec![
        after_moved,
        targeted_static_seam("seam-regressed", "ungripped"),
        targeted_static_seam("seam-same", "strongly_gripped"),
        targeted_static_seam("seam-new", "weakly_gripped"),
    ];

    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    assert_eq!(report.moved[0].seam_id, "seam-moved");
    assert_eq!(report.moved[0].direction, "improved");
    assert!(
        report.moved[0]
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("missing discriminator no longer reported"))
    );
    assert!(
        report.moved[0]
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("stronger related oracle visible"))
    );
    assert_eq!(report.regressed.len(), 1);
    assert_eq!(report.unchanged.len(), 1);
    assert_eq!(report.new.len(), 1);
    assert_eq!(report.removed.len(), 1);
    assert_eq!(report.before_counts.get("weakly_gripped"), Some(&2));
    assert_eq!(report.after_counts.get("strongly_gripped"), Some(&2));
    Ok(())
}

/// #17342: a repo-wide snapshot pair with no movement printed one bullet per
/// spot (533 on semver, 91 KB). Past the listing limit the markdown collapses
/// quiet unchanged spots to a count per reason and points at the JSON, which
/// still lists every spot; a spot whose evidence moved stays listed.
#[test]
fn targeted_test_outcome_markdown_collapses_many_quiet_unchanged_spots() -> Result<(), String> {
    let quiet_ids: Vec<String> = (0..12).map(|i| format!("seam-quiet-{i:02}")).collect();
    let mut before: Vec<_> = quiet_ids
        .iter()
        .map(|id| targeted_static_seam(id, "weakly_gripped"))
        .collect();
    let mut after: Vec<_> = quiet_ids
        .iter()
        .map(|id| targeted_static_seam(id, "weakly_gripped"))
        .collect();
    before.push(targeted_static_seam("seam-evidence", "weakly_gripped"));
    let mut after_evidence = targeted_static_seam("seam-evidence", "weakly_gripped");
    after_evidence.observed_values = vec!["100".to_string()];
    after.push(after_evidence);
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;
    assert_eq!(report.unchanged.len(), 13);

    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains("| unchanged | 13 |"), "{markdown}");
    for id in &quiet_ids {
        assert!(
            !markdown.contains(id.as_str()),
            "{id} must collapse: {markdown}"
        );
    }
    assert!(
        markdown.contains("- 12 spots: grip class and"),
        "the collapsed count must carry its reason: {markdown}"
    );
    assert!(
        markdown.contains(
            "12 unchanged spots are not listed one by one; rerun with `--format json` to list every spot."
        ),
        "{markdown}"
    );
    assert!(
        markdown.contains("`seam-evidence`") && markdown.contains("new observed value: 100"),
        "an unchanged spot whose evidence moved stays listed: {markdown}"
    );

    let json: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    let listed = json["unchanged"].as_array().map_or(0, Vec::len);
    assert_eq!(listed, 13, "the JSON keeps every unchanged spot");

    // At the limit the spots are still listed one by one.
    let at_limit: Vec<_> = before
        .iter()
        .take(markdown::UNCHANGED_LISTED_LIMIT)
        .cloned()
        .collect();
    let small = build_targeted_test_outcome_report(
        &at_limit,
        &at_limit,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;
    let small_markdown = render_targeted_test_outcome_md(&small);
    assert!(
        small_markdown.contains("`seam-quiet-00`"),
        "{small_markdown}"
    );
    assert!(
        !small_markdown.contains("not listed one by one"),
        "{small_markdown}"
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_json_and_markdown_are_structured() -> Result<(), String> {
    let before = vec![
        targeted_static_seam("seam-a", "weakly_gripped"),
        targeted_static_seam("seam-same", "weakly_gripped"),
    ];
    let mut after_same = targeted_static_seam("seam-same", "weakly_gripped");
    after_same.observed_values = vec!["50".to_string(), "100".to_string()];
    let after = vec![
        targeted_static_seam("seam-a", "strongly_gripped"),
        after_same,
    ];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "target/ripr/before.json".to_string(),
        "target/ripr/after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;

    let json = render_targeted_test_outcome_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert_eq!(
        value["schema_version"],
        TARGETED_TEST_OUTCOME_SCHEMA_VERSION
    );
    assert_eq!(value["status"], "advisory");
    assert_eq!(value["summary"]["moved"], 1);
    assert_eq!(value["summary"]["gap_movement"]["closed"], 1);
    assert_eq!(value["summary"]["gap_movement"]["unchanged"], 1);
    assert_eq!(
        value["review_receipt"]["movement_after_verification"][0],
        "1 improved, 0 changed without ranking higher, 0 regressed, 1 unchanged."
    );
    assert_eq!(value["review_receipt"]["gap_movement"]["closed"], 1);
    assert_eq!(
        value["review_receipt"]["movement_after_verification"][1],
        "Gap movement: 1 closed, 0 opened, 0 strengthened, 0 weakened, 1 unchanged, 0 new, 0 removed, 0 changed."
    );
    assert!(
        value["review_receipt"]["focused_proof_added"][0]
            .as_str()
            .is_some_and(
                |text| text.contains("outside RIPR") && text.contains("new observed value: 100")
            )
    );
    assert!(
        value["review_receipt"]["reviewer_may_believe"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item
                .as_str()
                .is_some_and(|text| text.contains("static claim boundary"))))
    );
    assert!(
        value["review_receipt"]["reviewer_should_not_believe"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item == "Merge approval."))
    );

    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains("# ripr targeted-test outcome report"));
    assert!(markdown.contains("| moved | 1 |"));
    assert!(markdown.contains("## Gap Movement"));
    assert!(markdown.contains("| closed | 1 |"));
    assert!(markdown.contains("| unchanged | 1 |"));
    assert!(markdown.contains("## Unchanged"));
    assert!(markdown.contains("seam-same"));
    assert!(markdown.contains("new observed value: 100"));
    assert!(markdown.contains("## Review Receipt"));
    assert!(markdown.contains("### What focused proof changed?"));
    assert!(markdown.contains("### Reviewer may believe"));
    assert!(markdown.contains("test or output proof changed outside RIPR"));
    assert!(markdown.contains("### Reviewer should not believe"));
    assert!(markdown.contains("weakly_gripped -> strongly_gripped"));
    Ok(())
}

#[test]
fn agent_verify_json_maps_outcome_to_agent_status_buckets() -> Result<(), String> {
    let before = vec![
        targeted_static_seam("improved", "weakly_gripped"),
        targeted_static_seam("regressed", "weakly_gripped"),
        targeted_static_seam("unchanged", "weakly_gripped"),
        targeted_static_seam("resolved", "ungripped"),
    ];
    let after = vec![
        targeted_static_seam("improved", "strongly_gripped"),
        targeted_static_seam("regressed", "ungripped"),
        targeted_static_seam("unchanged", "weakly_gripped"),
        targeted_static_seam("new", "weakly_gripped"),
    ];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;

    let json = render_json::render_agent_verify_json_with_currentness(
        &report,
        None,
        &test_agent_verify_binding(),
    )?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("agent verify JSON should parse: {err}"))?;
    assert_eq!(value["schema_version"], AGENT_VERIFY_SCHEMA_VERSION);
    assert_eq!(value["status"], "advisory");
    // The canonical verify result binds the exact artifact content
    // commitments it compared (#2922 PR B).
    assert_eq!(
        value["inputs"]["before_content_sha256"],
        test_agent_verify_binding().before_content_sha256.as_str()
    );
    assert_eq!(
        value["inputs"]["after_content_sha256"],
        test_agent_verify_binding().after_content_sha256.as_str()
    );
    assert_eq!(value["summary"]["improved"], 1);
    assert_eq!(value["summary"]["regressed"], 1);
    assert_eq!(value["summary"]["unchanged"], 1);
    assert_eq!(value["summary"]["new"], 1);
    assert_eq!(value["summary"]["resolved"], 1);
    assert_eq!(value["summary"]["gap_movement"]["closed"], 1);
    assert_eq!(value["summary"]["gap_movement"]["weakened"], 1);
    assert_eq!(value["summary"]["gap_movement"]["unchanged"], 1);
    assert_eq!(value["summary"]["gap_movement"]["new"], 1);
    assert_eq!(value["summary"]["gap_movement"]["removed"], 1);
    assert_eq!(value["changed_seams"][0]["change"], "improved");
    assert_eq!(value["resolved_gaps"][0]["change"], "resolved");
    Ok(())
}

#[test]
fn targeted_test_outcome_from_repo_exposure_json_parses_static_evidence() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": ".\\src\\pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": ["50"],
      "missing_discriminators": [
        {"value": "threshold equality", "reason": "not observed"}
      ]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "strongly_gripped",
      "related_tests": [
        {"oracle_kind": "exact_value", "oracle_strength": "strong"}
      ],
      "observed_values": ["50", "100"],
      "missing_discriminators": []
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    assert_eq!(report.moved[0].file, "src/pricing.rs");
    assert!(
        report.moved[0]
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("threshold equality"))
    );
    Ok(())
}

/// #7007: the issue's exact receipt shape — a consistent strong oracle
/// carries the seam to `strongly_gripped` while a statically contradicted
/// related test remains in the after evidence set. The gap must not be
/// reported closed, the moved entry must name the contradiction, and the
/// weak/unknown section must not render its empty fallback.
#[test]
fn contradicted_related_test_keeps_gap_open_and_names_the_contradiction() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"name": "happy_path", "oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": ["1_000"],
      "missing_discriminators": [
        {"value": "threshold (equality boundary)", "reason": "not observed"}
      ]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "strongly_gripped",
      "related_tests": [
        {"name": "happy_path", "oracle_kind": "exact_value", "oracle_strength": "strong"},
        {"name": "boundary_asserts_flipped_value", "oracle_kind": "exact_value",
         "oracle_strength": "weak",
         "evidence_summary": "assertion expected value contradicts static evaluation (asserts 5_000, owner folds to 3500)"}
      ],
      "observed_values": ["1_000", "5_000"],
      "missing_discriminators": []
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    let movement = &report.moved[0];
    assert_eq!(movement.before, "weakly_gripped");
    assert_eq!(movement.after, "strongly_gripped");
    assert_eq!(
        movement.gap_movement, "improved",
        "a contradicted related test in the after evidence set must not report the gap closed"
    );
    assert!(
        movement
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("boundary_asserts_flipped_value")
                && delta.contains("contradicts static evaluation")),
        "the moved entry must name the contradiction: {:?}",
        movement.evidence_delta
    );
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        !markdown.contains("No weak or unknown after-snapshot seams"),
        "the weak/unknown section must not be empty while a contradicted test remains:\n{markdown}"
    );
    assert!(
        markdown.contains("contradicts static evaluation")
            && markdown.contains("boundary_asserts_flipped_value"),
        "the receipt must name the contradiction:\n{markdown}"
    );
    let receipt = serde_json::from_str::<Value>(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("outcome JSON should parse: {err}"))?;
    assert!(
        receipt["review_receipt"]["remaining_weak_or_unknown"]
            .as_array()
            .is_some_and(
                |items| items.iter().any(|item| item.as_str().is_some_and(|text| {
                    text.contains("contradicts static evaluation")
                        && text.contains("boundary_asserts_flipped_value")
                }))
            ),
        "the JSON weak/unknown section must name the contradiction: {receipt}"
    );
    Ok(())
}

/// A prose summary that merely mentions the word pair cannot manufacture
/// a contradiction: only the analysis layer's shared disclosure prefix
/// counts, so the receipt never downgrades a gap on token coincidence.
#[test]
fn prose_that_mentions_contradiction_without_the_disclosure_does_not_block_closure()
-> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"name": "boundary_test", "oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": ["5_000"],
      "missing_discriminators": [
        {"value": "threshold (equality boundary)", "reason": "not observed"}
      ]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "strongly_gripped",
      "related_tests": [
        {"name": "boundary_test", "oracle_kind": "exact_value", "oracle_strength": "strong",
         "evidence_summary": "assertion agrees; the unrelated note claims the value contradicts static evaluation in prose"}
      ],
      "observed_values": ["5_000"],
      "missing_discriminators": []
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    assert_eq!(
        report.moved[0].gap_movement, "closed",
        "a non-disclosure summary must not hold the gap open"
    );
    Ok(())
}

/// #7007 review: the rendered `related_tests` projection is capped and
/// each entry names only its best oracle, so a contradicted test can be
/// invisible there while still being in the evidence set. The
/// producer-owned count is the completeness authority: a positive count
/// holds the gap open and the weak/unknown section says so by count.
#[test]
fn producer_contradiction_count_holds_the_gap_open_without_a_named_entry() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"name": "happy_path", "oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": ["1_000"],
      "missing_discriminators": [
        {"value": "threshold (equality boundary)", "reason": "not observed"}
      ]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "strongly_gripped",
      "evidence_record": {
        "seam_id": "seam-a",
        "related_tests_total": 9,
        "statically_contradicted_related_tests": 1,
        "related_tests": [
          {"name": "happy_path", "oracle_kind": "exact_value", "oracle_strength": "strong",
           "evidence_summary": "exact value assertion"}
        ]
      },
      "observed_values": ["1_000", "5_000"],
      "missing_discriminators": []
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    let movement = &report.moved[0];
    assert_eq!(
        movement.gap_movement, "improved",
        "the producer count holds the gate even with no named contradicted entry"
    );
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        markdown.contains("keeps 1 statically contradicted related test(s) in its evidence set"),
        "the section must say the count the rendered subset could not name:\n{markdown}"
    );
    assert!(
        !markdown.contains("No weak or unknown after-snapshot seams"),
        "the weak/unknown section must not be empty:\n{markdown}"
    );
    Ok(())
}

/// #7007 review: a seam that exists only in the after snapshot is a new
/// seam, not a movement record — its contradiction must still surface
/// in the weak/unknown section instead of the empty fallback.
#[test]
fn a_new_seam_with_a_contradicted_test_surfaces_in_the_weak_section() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": []
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-new",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 7,
      "grip_class": "strongly_gripped",
      "evidence_record": {
        "seam_id": "seam-new",
        "related_tests_total": 2,
        "statically_contradicted_related_tests": 1,
        "related_tests": [
          {"name": "happy_path", "oracle_kind": "exact_value", "oracle_strength": "strong",
           "evidence_summary": "exact value assertion"},
          {"name": "boundary_asserts_flipped_value", "oracle_kind": "exact_value",
           "oracle_strength": "weak",
           "evidence_summary": "assertion expected value contradicts static evaluation (asserts 5_000, owner folds to 3500)"}
        ]
      },
      "observed_values": ["5_000"],
      "missing_discriminators": []
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert!(report.moved.is_empty());
    assert_eq!(report.new.len(), 1);
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        markdown.contains("boundary_asserts_flipped_value")
            && markdown.contains("contradicts static evaluation"),
        "the new seam's contradiction must be named:\n{markdown}"
    );
    assert!(
        !markdown.contains("No weak or unknown after-snapshot seams"),
        "the weak/unknown section must not be empty:\n{markdown}"
    );
    let receipt = serde_json::from_str::<Value>(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("outcome JSON should parse: {err}"))?;
    assert!(
        receipt["review_receipt"]["remaining_weak_or_unknown"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item
                .as_str()
                .is_some_and(|text| text.contains("contradicts static evaluation")))),
        "the JSON weak/unknown section must name the new seam's contradiction: {receipt}"
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_from_python_check_json_matches_canonical_gap_ids() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "findings": [
    {
      "id": "probe:src_discount.py:2:python_preview",
      "canonical_gap_id": "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold",
      "canonical_gap": {
        "id": "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold",
        "language": "python",
        "file": "src/discount.py",
        "owner": "apply_discount",
        "behavior_kind": "predicate_boundary"
      },
      "classification": "weakly_exposed",
      "probe": {"family": "predicate", "file": "src/discount.py", "line": 2},
      "ripr": {
        "reach": {"state": "yes", "confidence": "low", "summary": "related test reaches owner"},
        "infect": {"state": "yes", "confidence": "low", "summary": "predicate can alter branch"},
        "propagate": {"state": "weak", "confidence": "low", "summary": "branch can propagate"},
        "observe": {"state": "weak", "confidence": "low", "summary": "smoke assertion only"},
        "discriminate": {"state": "weak", "confidence": "low", "summary": "boundary not asserted"}
      },
      "missing_discriminators": [
        {"value": "amount == threshold", "reason": "not observed"}
      ],
      "related_tests": [
        {"name": "test_apply_discount_smoke", "file": "tests/test_discount.py", "line": 4, "oracle_strength": "unknown", "oracle_kind": "unknown"}
      ],
      "language": "python",
      "language_status": "preview"
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "findings": [
    {
      "id": "probe:src_discount.py:2:python_preview",
      "canonical_gap_id": "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold",
      "canonical_gap": {
        "id": "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold",
        "language": "python",
        "file": "src/discount.py",
        "owner": "apply_discount",
        "behavior_kind": "predicate_boundary"
      },
      "classification": "exposed",
      "probe": {"family": "predicate", "file": "src/discount.py", "line": 2},
      "ripr": {
        "reach": {"state": "yes", "confidence": "low", "summary": "related test reaches owner"},
        "infect": {"state": "yes", "confidence": "low", "summary": "predicate can alter branch"},
        "propagate": {"state": "weak", "confidence": "low", "summary": "branch can propagate"},
        "observe": {"state": "yes", "confidence": "low", "summary": "exact assertion"},
        "discriminate": {"state": "yes", "confidence": "low", "summary": "boundary asserted"}
      },
      "missing_discriminators": [],
      "related_tests": [
        {"name": "test_apply_discount_boundary", "file": "tests/test_discount.py", "line": 4, "oracle_strength": "strong", "oracle_kind": "exact_value", "oracle": "assert apply_discount(100, 100) == 90"}
      ],
      "language": "python",
      "language_status": "preview"
    }
  ]
}"#;

    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;

    assert_eq!(report.moved.len(), 1);
    let movement = &report.moved[0];
    assert_eq!(
        movement.seam_id,
        "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold"
    );
    assert_eq!(movement.seam_kind, "predicate_boundary");
    assert_eq!(movement.file, "src/discount.py");
    assert_eq!(movement.before, "weakly_gripped");
    assert_eq!(movement.after, "strongly_gripped");
    assert_eq!(movement.direction, "improved");
    assert_eq!(movement.gap_movement, "closed");
    assert_eq!(movement.evidence_source, "check_output_finding");
    assert_eq!(
        movement.missing_discriminators_resolved,
        vec!["amount == threshold (not observed)".to_string()]
    );
    assert_eq!(
        movement.oracle_strength_delta,
        Some("unknown -> strong".to_string())
    );
    assert_eq!(
        movement
            .discriminate_delta
            .as_ref()
            .and_then(|delta| delta.before_state.as_deref()),
        Some("weak")
    );
    assert_eq!(
        movement
            .discriminate_delta
            .as_ref()
            .and_then(|delta| delta.after_state.as_deref()),
        Some("yes")
    );

    let receipt_json = render_targeted_test_outcome_json(&report)?;
    let receipt: Value = serde_json::from_str(&receipt_json)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert_eq!(receipt["summary"]["gap_movement"]["closed"], 1);
    assert_eq!(receipt["moved"][0]["gap_movement"], "closed");
    assert_eq!(
        receipt["moved"][0]["evidence_source"],
        "check_output_finding"
    );

    let verify_json = render_json::render_agent_verify_json_with_currentness(
        &report,
        None,
        &test_agent_verify_binding(),
    )?;
    let verify: Value = serde_json::from_str(&verify_json)
        .map_err(|err| format!("agent verify JSON should parse: {err}"))?;
    assert_eq!(verify["summary"]["gap_movement"]["closed"], 1);
    assert_eq!(verify["changed_seams"][0]["change"], "improved");
    assert_eq!(verify["changed_seams"][0]["gap_movement"], "closed");
    Ok(())
}

fn check_json_with_raw_values(classification: &str, values: &str, total: Option<usize>) -> String {
    let total = total
        .map(|total| format!(r#""observed_values_total": {total},"#))
        .unwrap_or_default();
    format!(
        r#"{{
  "schema_version": "0.1",
  "tool": "ripr",
  "findings": [
    {{
      "id": "probe:src_discount.py:2:python_preview",
      "canonical_gap_id": "gap:python:src/discount.py:apply_discount:predicate_boundary",
      "canonical_gap": {{"id": "gap:python:src/discount.py:apply_discount:predicate_boundary", "language": "python", "file": "src/discount.py", "owner": "apply_discount", "behavior_kind": "predicate_boundary"}},
      "classification": "{classification}",
      "probe": {{"family": "predicate", "file": "src/discount.py", "line": 2}},
      "observed_values": [{values}],
      {total}
      "missing_discriminators": [],
      "related_tests": []
    }}
  ]
}}"#
    )
}

fn check_json_with_values(classification: &str, values: &[&str], total: Option<usize>) -> String {
    let values = values
        .iter()
        .map(|value| format!(r#"{{"value": "{value}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    check_json_with_raw_values(classification, &values, total)
}

#[test]
fn targeted_test_outcome_reports_no_value_delta_across_a_capped_value_list() -> Result<(), String> {
    // Both sides render a bounded subset of more than the cap. The subsets
    // differ only because a value moved outside the rendered window, so a
    // subset diff would invent an added and a removed value.
    let before = check_json_with_values("weakly_exposed", &["a", "b"], Some(40));
    let after = check_json_with_values("exposed", &["a", "c"], Some(40));
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    assert!(report.moved[0].observed_values_added.is_empty());
    assert!(report.moved[0].observed_values_removed.is_empty());

    // One capped side is enough to make the comparison unsound.
    let uncapped_before = check_json_with_values("weakly_exposed", &["a", "b"], None);
    let report = targeted_test_outcome_report_from_json(
        &uncapped_before,
        &after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert!(report.moved[0].observed_values_added.is_empty());
    assert!(report.moved[0].observed_values_removed.is_empty());

    // Control: complete lists on both sides still report the delta.
    let uncapped_after = check_json_with_values("exposed", &["a", "c"], None);
    let report = targeted_test_outcome_report_from_json(
        &uncapped_before,
        &uncapped_after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved[0].observed_values_added, vec!["c".to_string()]);
    assert_eq!(
        report.moved[0].observed_values_removed,
        vec!["b".to_string()]
    );

    // Unchanged class with a capped list must not claim unchanged evidence.
    let capped = check_json_with_values("weakly_exposed", &["a", "b"], Some(40));
    let report = targeted_test_outcome_report_from_json(
        &capped,
        &capped,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert_eq!(report.unchanged.len(), 1);
    assert!(
        report.unchanged[0]
            .no_movement_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("observed-value movement is unknown")),
        "{:?}",
        report.unchanged[0].no_movement_reason
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_does_not_compare_unrestored_observed_value_indexes() -> Result<(), String>
{
    // Integer rows are terse table indexes, not observed scalar values. When
    // restoration did not produce them (here because the input is not a valid
    // restored terse document), comparing them as `0`/`1` invents movement.
    let before = check_json_with_raw_values("weakly_exposed", "0", None);
    let after = check_json_with_raw_values("exposed", "1", None);
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved.len(), 1);
    assert!(report.moved[0].observed_values_added.is_empty());
    assert!(report.moved[0].observed_values_removed.is_empty());

    // Control: the same values as object rows remain comparable.
    let before = check_json_with_raw_values("weakly_exposed", r#"{"value":"0"}"#, None);
    let after = check_json_with_raw_values("exposed", r#"{"value":"1"}"#, None);
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;
    assert_eq!(report.moved[0].observed_values_added, vec!["1".to_string()]);
    assert_eq!(
        report.moved[0].observed_values_removed,
        vec!["0".to_string()]
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_refuses_check_json_without_canonical_gap_ids() {
    // Shape of Rust `ripr check --json`: findings carry a probe id but no
    // canonical gap id, so nothing is comparable across snapshots.
    let before = r#"{"schema_version":"0.2","findings":[{"id":"probe:src_lib.rs:predicate:37a3a415","classification":"weakly_exposed","probe":{"id":"probe:src_lib.rs:predicate:37a3a415","file":"src/lib.rs","line":8,"family":"predicate"}}]}"#;
    let after = before.replace("weakly_exposed", "exposed");
    let result = targeted_test_outcome_report_from_json(
        before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    );
    assert!(
        matches!(&result, Err(message) if message.contains("none carries a canonical gap id")
            && message.contains("--format repo-exposure-json")),
        "expected a refusal, got {result:?}"
    );

    // Preview-language findings without canonical ids are refused too,
    // and the message must not send them to repo exposure, which carries
    // no Python or TypeScript seams.
    let python = r#"{"schema_version":"0.2","findings":[{"id":"probe:src_discount.py:2:python_preview","classification":"weakly_exposed"}]}"#;
    let result = targeted_test_outcome_report_from_json(
        python,
        python,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    );
    assert!(
        matches!(&result, Err(message) if message.contains("preview-language findings (Python, TypeScript)")
            && message.contains("no comparable outcome receipt")),
        "expected a preview-language refusal, got {result:?}"
    );

    let empty = r#"{"schema_version":"0.2","findings":[]}"#;
    assert!(
        targeted_test_outcome_report_from_json(
            empty,
            empty,
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        )
        .is_ok(),
        "a snapshot with no findings is still a valid empty comparison"
    );
}

#[test]
fn targeted_test_outcome_from_typescript_packet_json_matches_canonical_gap_ids()
-> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "tool": "ripr",
  "findings": [
    {
      "id": "probe:src_discount.ts:typescript_preview:2396aec1",
      "classification": "weakly_exposed",
      "probe": {"family": "predicate", "file": "src/discount.ts", "line": 2},
      "ripr": {
        "reach": {"state": "yes", "confidence": "low", "summary": "related test reaches owner"},
        "infect": {"state": "unknown", "confidence": "low", "summary": "preview infection unknown"},
        "propagate": {"state": "unknown", "confidence": "low", "summary": "preview propagation unknown"},
        "observe": {"state": "weak", "confidence": "low", "summary": "relational check only"},
        "discriminate": {"state": "weak", "confidence": "low", "summary": "boundary not asserted"}
      },
      "missing_discriminators": [
        {"value": "amount == threshold", "reason": "not observed"}
      ],
      "related_tests": [
        {"name": "applyDiscount applies discount when amount meets threshold", "file": "tests/discount.test.ts", "line": 3, "oracle_strength": "weak", "oracle_kind": "relational_check"}
      ],
      "typescript_repair_packet": {
        "source": "typescript_preview_projection",
        "canonical_gap_id": "gap:typescript:typescript_preview:2396aec1",
        "language": "typescript",
        "language_status": "preview",
        "file": "src/discount.ts",
        "line": 2,
        "owner": "applyDiscount",
        "repair_kind": "AddBoundaryAssertion",
        "target_test": "tests/discount.test.ts::applyDiscount applies discount when amount meets threshold",
        "verify_command": "jest tests/discount.test.ts"
      },
      "language": "typescript",
      "language_status": "preview"
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "tool": "ripr",
  "findings": [
    {
      "id": "probe:src_discount.ts:typescript_preview:2396aec1",
      "classification": "exposed",
      "probe": {"family": "predicate", "file": "src/discount.ts", "line": 2},
      "ripr": {
        "reach": {"state": "yes", "confidence": "low", "summary": "related test reaches owner"},
        "infect": {"state": "unknown", "confidence": "low", "summary": "preview infection unknown"},
        "propagate": {"state": "unknown", "confidence": "low", "summary": "preview propagation unknown"},
        "observe": {"state": "yes", "confidence": "low", "summary": "exact assertion"},
        "discriminate": {"state": "yes", "confidence": "low", "summary": "boundary asserted"}
      },
      "missing_discriminators": [],
      "related_tests": [
        {"name": "applyDiscount applies discount at threshold", "file": "tests/discount.test.ts", "line": 3, "oracle_strength": "strong", "oracle_kind": "exact_value", "oracle": "expect(result).toBe(50)"}
      ],
      "typescript_repair_packet": {
        "source": "typescript_preview_projection",
        "canonical_gap_id": "gap:typescript:typescript_preview:2396aec1",
        "language": "typescript",
        "language_status": "preview",
        "file": "src/discount.ts",
        "line": 2,
        "owner": "applyDiscount",
        "repair_kind": "AddBoundaryAssertion",
        "target_test": "tests/discount.test.ts::applyDiscount applies discount at threshold",
        "verify_command": "jest tests/discount.test.ts"
      },
      "language": "typescript",
      "language_status": "preview"
    }
  ]
}"#;

    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before-check.json".to_string(),
        "after-check.json".to_string(),
        None,
    )?;

    assert_eq!(report.moved.len(), 1);
    let movement = &report.moved[0];
    assert_eq!(
        movement.seam_id,
        "gap:typescript:typescript_preview:2396aec1"
    );
    assert_eq!(movement.seam_kind, "predicate");
    assert_eq!(movement.file, "src/discount.ts");
    assert_eq!(movement.before, "weakly_gripped");
    assert_eq!(movement.after, "strongly_gripped");
    assert_eq!(movement.direction, "improved");
    assert_eq!(movement.gap_movement, "closed");
    assert_eq!(movement.evidence_source, "check_output_finding");
    Ok(())
}

fn typescript_check_json(classification: &str, packet: bool) -> String {
    let id = "probe:src_pricing.ts:typescript_preview:17445ecf";
    let mut finding = serde_json::json!({
        "id": id,
        "classification": classification,
        "probe": {"family": "predicate", "file": "src/pricing.ts", "line": 4},
        "related_tests": [],
        "language": "typescript",
        "language_status": "preview"
    });
    if packet {
        finding["typescript_repair_packet"] = serde_json::json!({
            "canonical_gap_id": "gap:typescript:typescript_preview:17445ecf",
            "repair_kind": "AddBoundaryAssertion"
        });
    }
    serde_json::json!({"schema_version": "0.2", "tool": "ripr", "findings": [finding]}).to_string()
}

#[test]
fn typescript_gap_closed_without_a_packet_reads_as_moved_not_removed() -> Result<(), String> {
    // #4690: `ripr check` emits `typescript_repair_packet` only while the
    // finding is repair-ready, so the exposed finding after the new test
    // carries no packet. It must still match the packet's id.
    for before_has_packet in [true, false] {
        let report = targeted_test_outcome_report_from_json(
            &typescript_check_json("weakly_exposed", before_has_packet),
            &typescript_check_json("exposed", false),
            "before-check.json".to_string(),
            "after-check.json".to_string(),
            None,
        )?;
        assert!(
            report.removed.is_empty() && report.new.is_empty(),
            "packet before: {before_has_packet}; removed {:?}, new {:?}",
            report.removed,
            report.new
        );
        assert_eq!(report.moved.len(), 1);
        let movement = &report.moved[0];
        assert_eq!(
            movement.seam_id,
            "gap:typescript:typescript_preview:17445ecf"
        );
        assert_eq!(movement.gap_movement, "closed");
    }
    Ok(())
}

#[test]
fn typescript_unsupported_syntax_diagnostic_is_not_a_comparable_gap() {
    let diagnostic = serde_json::json!({
        "id": "probe:src_price.ts:typescript_preview_unsupported_syntax:abcd1234",
        "classification": "static_unknown",
        "static_limit_kind": "unsupported_syntax",
        "language": "typescript"
    });
    assert_eq!(typescript_finding_gap_id(&diagnostic), None);
    let mut unlabeled = diagnostic.clone();
    unlabeled["static_limit_kind"] = Value::Null;
    assert_eq!(typescript_finding_gap_id(&unlabeled), None);
    let predicate = serde_json::json!({
        "id": "probe:src_price.ts:typescript_preview:abcd1234",
        "language": "typescript"
    });
    assert_eq!(
        typescript_finding_gap_id(&predicate).as_deref(),
        Some("gap:typescript:typescript_preview:abcd1234")
    );
}

#[test]
fn targeted_test_outcome_typescript_preview_fixture_matches_expected_receipts() -> Result<(), String>
{
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: include_str!(
            "../../../../../fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/before-check.json"
        ),
        after: include_str!(
            "../../../../../fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/after-check.json"
        ),
        before_path: "fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/typescript-preview-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/typescript-preview-gap/expected/outcome/closed.md"
        ),
    })?;
    Ok(())
}

#[test]
fn targeted_test_outcome_python_preview_fixture_matches_expected_receipts() -> Result<(), String> {
    let weak = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json"
    );
    let strong = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/inputs/reports/after-check.json"
    );
    let no_path = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/inputs/reports/no-path-check.json"
    );
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: weak,
        after: strong,
        before_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/closed.md"
        ),
    })?;

    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: weak,
        after: weak,
        before_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        expected_gap_movement: "unchanged",
        expected_bucket: "unchanged",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/unchanged.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/unchanged.md"
        ),
    })?;

    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: strong,
        after: weak,
        before_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/after-check.json",
        after_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        expected_gap_movement: "opened",
        expected_bucket: "regressed",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/opened.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/opened.md"
        ),
    })?;

    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: no_path,
        after: weak,
        before_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/no-path-check.json",
        after_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        expected_gap_movement: "strengthened",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/strengthened.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/strengthened.md"
        ),
    })?;

    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: weak,
        after: no_path,
        before_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-preview-gap/inputs/reports/no-path-check.json",
        expected_gap_movement: "weakened",
        expected_bucket: "regressed",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/weakened.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/outcome/weakened.md"
        ),
    })?;
    Ok(())
}

#[test]
fn targeted_test_outcome_python_return_value_fixture_matches_expected_receipts()
-> Result<(), String> {
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: include_str!(
            "../../../../../fixtures/first_successful_pr/python-return-gap/inputs/reports/before-check.json"
        ),
        after: include_str!(
            "../../../../../fixtures/first_successful_pr/python-return-gap/inputs/reports/after-check.json"
        ),
        before_path: "fixtures/first_successful_pr/python-return-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-return-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-return-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-return-gap/expected/outcome/closed.md"
        ),
    })?;
    Ok(())
}

#[test]
fn targeted_test_outcome_python_exception_fixture_matches_expected_receipts() -> Result<(), String>
{
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: include_str!(
            "../../../../../fixtures/first_successful_pr/python-exception-gap/inputs/reports/before-check.json"
        ),
        after: include_str!(
            "../../../../../fixtures/first_successful_pr/python-exception-gap/inputs/reports/after-check.json"
        ),
        before_path: "fixtures/first_successful_pr/python-exception-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-exception-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-exception-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-exception-gap/expected/outcome/closed.md"
        ),
    })?;
    Ok(())
}

struct PreviewOutcomeFixture<'a> {
    before: &'a str,
    after: &'a str,
    before_path: &'a str,
    after_path: &'a str,
    expected_gap_movement: &'a str,
    expected_bucket: &'a str,
    expected_json: &'a str,
    expected_md: &'a str,
}

fn assert_preview_outcome_fixture(fixture: PreviewOutcomeFixture<'_>) -> Result<(), String> {
    let report = targeted_test_outcome_report_from_json(
        fixture.before,
        fixture.after,
        fixture.before_path.to_string(),
        fixture.after_path.to_string(),
        None,
    )?;
    let value: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert_eq!(
        value["summary"]["gap_movement"][fixture.expected_gap_movement],
        1
    );
    assert_eq!(value["summary"][fixture.expected_bucket], 1);
    assert_eq!(
        render_targeted_test_outcome_json(&report)?,
        fixture.expected_json
    );
    assert_eq!(
        render_targeted_test_outcome_md(&report),
        fixture.expected_md
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_python_field_fixture_matches_expected_receipts() -> Result<(), String> {
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: include_str!(
            "../../../../../fixtures/first_successful_pr/python-field-gap/inputs/reports/before-check.json"
        ),
        after: include_str!(
            "../../../../../fixtures/first_successful_pr/python-field-gap/inputs/reports/after-check.json"
        ),
        before_path: "fixtures/first_successful_pr/python-field-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-field-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-field-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-field-gap/expected/outcome/closed.md"
        ),
    })?;
    Ok(())
}

#[test]
fn targeted_test_outcome_python_output_fixture_matches_expected_receipts() -> Result<(), String> {
    assert_preview_outcome_fixture(PreviewOutcomeFixture {
        before: include_str!(
            "../../../../../fixtures/first_successful_pr/python-output-gap/inputs/reports/before-check.json"
        ),
        after: include_str!(
            "../../../../../fixtures/first_successful_pr/python-output-gap/inputs/reports/after-check.json"
        ),
        before_path: "fixtures/first_successful_pr/python-output-gap/inputs/reports/before-check.json",
        after_path: "fixtures/first_successful_pr/python-output-gap/inputs/reports/after-check.json",
        expected_gap_movement: "closed",
        expected_bucket: "moved",
        expected_json: include_str!(
            "../../../../../fixtures/first_successful_pr/python-output-gap/expected/outcome/closed.json"
        ),
        expected_md: include_str!(
            "../../../../../fixtures/first_successful_pr/python-output-gap/expected/outcome/closed.md"
        ),
    })?;
    Ok(())
}

#[test]
fn targeted_test_outcome_prefers_evidence_record_movement() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "legacy_kind",
      "file": "legacy.rs",
      "line": 7,
      "grip_class": "ungripped",
      "related_tests": [],
      "observed_values": ["legacy-only"],
      "missing_discriminators": ["legacy missing"],
      "evidence_record": {
        "schema_version": "0.1",
        "seam_id": "seam-a",
        "location": {"file": ".\\src\\pricing.rs", "line": 42},
        "seam_kind": "predicate_boundary",
        "grip_class": "weakly_gripped",
        "evidence_path": {
          "reach": {"state": "yes", "confidence": "high", "summary": "owner reached"},
          "activate": {"state": "yes", "confidence": "high", "summary": "above boundary covered"},
          "propagate": {"state": "yes", "confidence": "medium", "summary": "return value flows"},
          "observe": {"state": "weak", "confidence": "medium", "summary": "weak assertion"},
          "discriminate": {"state": "missing", "confidence": "high", "summary": "equality not asserted"}
        },
        "observed_values": [{"value": "50", "line": 9, "text": "discounted_total(50)", "context": "function_argument"}],
        "missing_discriminators": [{"value": "threshold equality", "reason": "not observed"}],
        "related_tests_total": 1,
        "related_tests": [
          {"oracle_kind": "exact_value", "oracle_strength": "weak"}
        ]
      }
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "legacy_kind",
      "file": "legacy.rs",
      "line": 7,
      "grip_class": "ungripped",
      "related_tests": [],
      "observed_values": ["legacy-only"],
      "missing_discriminators": ["legacy missing"],
      "evidence_record": {
        "schema_version": "0.1",
        "seam_id": "seam-a",
        "location": {"file": "src/pricing.rs", "line": 42},
        "seam_kind": "predicate_boundary",
        "grip_class": "strongly_gripped",
        "evidence_path": {
          "reach": {"state": "yes", "confidence": "high", "summary": "owner reached"},
          "activate": {"state": "yes", "confidence": "high", "summary": "equality covered"},
          "propagate": {"state": "yes", "confidence": "medium", "summary": "return value flows"},
          "observe": {"state": "yes", "confidence": "high", "summary": "exact assertion"},
          "discriminate": {"state": "yes", "confidence": "high", "summary": "equality asserted"}
        },
        "observed_values": [
          {"value": "50", "line": 9, "text": "discounted_total(50)", "context": "function_argument"},
          {"value": "100", "line": 10, "text": "discounted_total(100)", "context": "function_argument"}
        ],
        "missing_discriminators": [],
        "related_tests_total": 2,
        "related_tests": [{"oracle_kind": "exact_value", "oracle_strength": "strong"}]
      }
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;

    assert_eq!(report.moved.len(), 1);
    let movement = &report.moved[0];
    assert_eq!(movement.seam_kind, "predicate_boundary");
    assert_eq!(movement.file, "src/pricing.rs");
    assert_eq!(movement.line, 42);
    assert_eq!(movement.before, "weakly_gripped");
    assert_eq!(movement.after, "strongly_gripped");
    assert_eq!(movement.evidence_source, "evidence_record");
    assert_eq!(movement.observed_values_added, vec!["100".to_string()]);
    assert_eq!(
        movement.missing_discriminators_resolved,
        vec!["threshold equality (not observed)".to_string()]
    );
    assert_eq!(
        movement.oracle_strength_delta,
        Some("weak -> strong".to_string())
    );
    assert_eq!(movement.related_test_delta, 1);
    assert_eq!(
        movement
            .discriminate_delta
            .as_ref()
            .and_then(|delta| delta.before_state.as_deref()),
        Some("missing")
    );
    assert_eq!(
        movement
            .discriminate_delta
            .as_ref()
            .and_then(|delta| delta.after_state.as_deref()),
        Some("yes")
    );

    let json = render_targeted_test_outcome_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert_eq!(value["moved"][0]["evidence_source"], "evidence_record");
    assert_eq!(value["moved"][0]["observed_values_added"][0], "100");
    assert_eq!(
        value["moved"][0]["missing_discriminators_resolved"][0],
        "threshold equality (not observed)"
    );
    assert_eq!(value["moved"][0]["oracle_strength_delta"], "weak -> strong");
    assert_eq!(value["moved"][0]["related_test_delta"], 1);
    assert_eq!(
        value["moved"][0]["discriminate_delta"]["before_state"],
        "missing"
    );
    assert_eq!(
        value["moved"][0]["discriminate_delta"]["after_state"],
        "yes"
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_records_no_movement_reason() {
    let seam = targeted_static_seam("same", "weakly_gripped");
    let movement = targeted_test_outcome_movement(&seam, &seam);
    assert_eq!(movement.direction, "unchanged");
    assert_eq!(
        movement.no_movement_reason.as_deref(),
        Some("grip class and legacy_fields evidence were unchanged")
    );
}

fn evidence_stage(state: &str) -> StaticEvidenceStage {
    StaticEvidenceStage {
        state: state.to_string(),
        confidence: "high".to_string(),
        summary: format!("{state} leg"),
    }
}

#[test]
fn targeted_test_outcome_movement_carries_after_side_signals() {
    // #5250: the receipt's refined guidance reads these fields; an
    // unchanged class with satisfied discriminators must still name
    // the gating after-side leg.
    let mut before = targeted_static_seam("same", "weakly_gripped");
    before.missing_discriminators = vec!["threshold equality".to_string()];
    before.missing_discriminators_present = true;
    let mut after = targeted_static_seam("same", "weakly_gripped");
    after.missing_discriminators_present = true;
    for stage in ["reach", "activate", "propagate", "observe"] {
        after
            .evidence_path
            .insert(stage.to_string(), evidence_stage("yes"));
    }
    after
        .evidence_path
        .insert("discriminate".to_string(), evidence_stage("weak"));

    let movement = targeted_test_outcome_movement(&before, &after);

    assert_eq!(movement.direction, "unchanged");
    assert_eq!(movement.after_missing_discriminators, Some(Vec::new()));
    assert_eq!(movement.after_discriminate_state, Some("weak".to_string()));
    assert_eq!(
        movement.after_open_legs,
        vec!["discriminate (weak)".to_string()]
    );
}

#[test]
fn targeted_test_outcome_movement_marks_unrecorded_after_legs_unknown() {
    // #5250: a leg absent from the after record is an unknown gate,
    // not a satisfied one.
    let before = targeted_static_seam("same", "weakly_gripped");
    let mut after = targeted_static_seam("same", "weakly_gripped");
    after.missing_discriminators = vec!["threshold equality".to_string()];
    after.missing_discriminators_present = true;

    let movement = targeted_test_outcome_movement(&before, &after);

    assert_eq!(
        movement.after_missing_discriminators,
        Some(vec!["threshold equality".to_string()])
    );
    assert_eq!(movement.after_discriminate_state, None);
    assert_eq!(
        movement.after_open_legs,
        vec![
            "reach (not recorded)".to_string(),
            "activate (not recorded)".to_string(),
            "propagate (not recorded)".to_string(),
            "observe (not recorded)".to_string(),
            "discriminate (not recorded)".to_string(),
        ]
    );
}

#[test]
fn targeted_test_outcome_movement_marks_an_unrecorded_missing_list_unknown() -> Result<(), String> {
    // #5250 review: an after snapshot without the field must not read
    // as an explicitly satisfied (empty) list downstream.
    let before = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "missing_discriminators": ["threshold equality"]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [{"oracle_kind": "exact_value", "oracle_strength": "weak"}]
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;

    assert_eq!(report.unchanged.len(), 1);
    let movement = &report.unchanged[0];
    assert_eq!(movement.after_missing_discriminators, None);
    assert_eq!(movement.after_discriminate_state, None);

    let json = render_targeted_test_outcome_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert!(value["unchanged"][0]["after_missing_discriminators"].is_null());
    assert!(value["unchanged"][0]["after_discriminate_state"].is_null());
    Ok(())
}

#[test]
fn targeted_test_outcome_movement_marks_malformed_after_missing_list_unknown() -> Result<(), String>
{
    // #6869 review: a malformed after value parses to an empty list, but
    // that `[]` must not read as an explicitly satisfied list downstream.
    let before = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "missing_discriminators": ["threshold equality"]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [{"oracle_kind": "exact_value", "oracle_strength": "weak"}],
      "missing_discriminators": "threshold equality"
    }
  ]
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;

    assert_eq!(report.unchanged.len(), 1);
    let movement = &report.unchanged[0];
    assert_eq!(movement.after_missing_discriminators, None);
    assert_eq!(movement.after_discriminate_state, None);

    let json = render_targeted_test_outcome_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("targeted-test outcome JSON should parse: {err}"))?;
    assert!(value["unchanged"][0]["after_missing_discriminators"].is_null());
    Ok(())
}

#[test]
fn static_seam_record_from_check_finding_marks_malformed_missing_list_unrecorded()
-> Result<(), String> {
    // #6869 review: the check-output producer must apply the same
    // well-formedness rule as the repo-exposure producer.
    let finding = serde_json::json!({
        "canonical_gap_id": "gap:python:src/discount.py:apply_discount:predicate_boundary",
        "classification": "weakly_exposed",
        "probe": {"family": "predicate", "file": "src/discount.py", "line": 2},
        "missing_discriminators": {"value": "amount == threshold"},
    });
    let record = static_seam_record_from_check_finding(&finding)
        .ok_or_else(|| "finding with a canonical gap id should parse".to_string())?;
    assert!(record.missing_discriminators.is_empty());
    assert!(!record.missing_discriminators_present);
    Ok(())
}

#[test]
fn missing_discriminators_well_formed_requires_a_renderable_string_array() {
    // A well-formed empty array stays recorded (satisfiable); every other
    // shape is unrecorded.
    let cases = [
        (serde_json::json!({}), false),
        (serde_json::json!({"missing_discriminators": []}), true),
        (
            serde_json::json!({"missing_discriminators": ["threshold equality"]}),
            true,
        ),
        (
            serde_json::json!({"missing_discriminators": [{"value": "x", "reason": "r"}]}),
            true,
        ),
        (
            serde_json::json!({"missing_discriminators": "threshold equality"}),
            false,
        ),
        (serde_json::json!({"missing_discriminators": 7}), false),
        (
            serde_json::json!({"missing_discriminators": {"value": "x"}}),
            false,
        ),
        (
            serde_json::json!({"missing_discriminators": [{"reason": "r"}]}),
            false,
        ),
        (
            serde_json::json!({"missing_discriminators": ["x", {"reason": "r"}]}),
            false,
        ),
        (serde_json::json!({"missing_discriminators": [null]}), false),
    ];
    for (source, expected) in cases {
        assert_eq!(
            missing_discriminators_well_formed(&source),
            expected,
            "well-formedness of {source}"
        );
    }
}

#[test]
fn targeted_test_outcome_refuses_duplicate_seam_ids_when_unbound() {
    let seam = targeted_static_seam("same", "weakly_gripped");
    let result = build_targeted_test_outcome_report(
        &[seam.clone(), seam],
        &[],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    );
    assert!(matches!(result, Err(message) if message.contains("duplicate seam_id `same`")));
}

#[test]
fn targeted_test_outcome_excludes_one_sided_non_focus_duplicate_from_movement() -> Result<(), String>
{
    let duplicate_id = "gap:python:shop/core.py:share:return_value:return_value:none";
    let before = [
        targeted_static_seam("gap-under-repair", "weakly_gripped"),
        targeted_static_seam(duplicate_id, "weakly_gripped"),
        targeted_static_seam(duplicate_id, "exposed"),
    ];
    let after = [
        targeted_static_seam("gap-under-repair", "strongly_gripped"),
        targeted_static_seam(duplicate_id, "weakly_gripped"),
    ];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("gap-under-repair"),
    )?;
    assert_eq!(report.moved.len(), 1);
    assert_eq!(report.moved[0].seam_id, "gap-under-repair");
    let mentions_duplicate = report
        .moved
        .iter()
        .chain(report.unchanged.iter())
        .chain(report.regressed.iter())
        .any(|movement| movement.seam_id == duplicate_id)
        || report
            .new
            .iter()
            .chain(report.removed.iter())
            .any(|seam| seam.seam_id == duplicate_id);
    assert!(
        !mentions_duplicate,
        "ambiguous duplicate seam must not appear in movement ({duplicate_id})"
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_allows_unrelated_duplicate_seam_ids_under_focus() -> Result<(), String> {
    let focus = targeted_static_seam("gap-under-repair", "weakly_gripped");
    let duplicate = targeted_static_seam(
        "gap:python:shop/core.py:share:return_value:return_value:none",
        "weakly_gripped",
    );
    let after_focus = targeted_static_seam("gap-under-repair", "strongly_gripped");
    let report = build_targeted_test_outcome_report(
        &[focus, duplicate.clone(), duplicate],
        &[after_focus],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("gap-under-repair"),
    )?;
    assert_eq!(report.moved.len(), 1);
    assert_eq!(report.moved[0].seam_id, "gap-under-repair");
    // The duplicated id is excluded from movement and named as before-side.
    assert_eq!(
        report.duplicate_excluded_seam_ids,
        vec!["gap:python:shop/core.py:share:return_value:return_value:none".to_string()]
    );
    assert_eq!(
        report
            .duplicate_excluded_sides
            .get("gap:python:shop/core.py:share:return_value:return_value:none"),
        Some(&vec!["before"])
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_rejects_duplicate_focus_seam_ids() {
    let seam = targeted_static_seam("same", "weakly_gripped");
    let result = build_targeted_test_outcome_report(
        &[seam.clone(), seam],
        &[],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("same"),
    );
    assert!(matches!(result, Err(message) if message.contains("duplicate seam_id `same`")));
}

// --- #22429: duplicate exclusions are disclosed, not silently unaccounted ---

#[test]
fn targeted_test_outcome_discloses_excluded_duplicate_seams() -> Result<(), String> {
    let duplicate_id = "gap:python:shop/core.py:share:return_value:return_value:none";
    let before = [
        targeted_static_seam("gap-under-repair", "weakly_gripped"),
        targeted_static_seam(duplicate_id, "weakly_gripped"),
        targeted_static_seam(duplicate_id, "exposed"),
    ];
    let after = [
        targeted_static_seam("gap-under-repair", "strongly_gripped"),
        targeted_static_seam(duplicate_id, "weakly_gripped"),
    ];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("gap-under-repair"),
    )?;
    // The counts still cover the excluded twin, so they reconcile with the
    // movement buckets only through the disclosure.
    assert_eq!(report.before_counts.get("seams_total"), Some(&3));
    assert_eq!(report.after_counts.get("seams_total"), Some(&2));
    assert_eq!(
        report.duplicate_excluded_seam_ids,
        vec![duplicate_id.to_string()]
    );

    let outcome: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        outcome["duplicate_seams_excluded_from_movement"],
        serde_json::json!({
            "excluded": 1,
            "seam_ids": [duplicate_id],
            "repeated_on": {duplicate_id: ["before"]},
            "excluded_from": "movement_comparison",
        })
    );
    let verify: Value = serde_json::from_str(&render_agent_verify_json_with_currentness(
        &report,
        None,
        &test_agent_verify_binding(),
    )?)
    .map_err(|err| err.to_string())?;
    assert_eq!(
        verify["duplicate_seams_excluded_from_movement"],
        serde_json::json!({
            "excluded": 1,
            "seam_ids": [duplicate_id],
            "repeated_on": {duplicate_id: ["before"]},
            "excluded_from": "movement_comparison",
        })
    );
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        markdown.contains("excluded from movement comparison and not compared"),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!(
            "{} (repeated on before)",
            crate::output::markdown::code_span(duplicate_id)
        )),
        "{markdown}"
    );
    let what_changed = outcome["review_receipt"]["what_changed"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .filter(|item| item.contains(duplicate_id))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(
        what_changed
            .iter()
            .any(|item| item.contains("excluded from movement comparison")),
        "review receipt must name the exclusion: {what_changed:?}"
    );

    // Control: a bound comparison without duplicate ids carries no member and
    // no disclosure line, so existing documents keep their shape.
    let plain = build_targeted_test_outcome_report(
        &[targeted_static_seam("gap-under-repair", "weakly_gripped")],
        &[targeted_static_seam("gap-under-repair", "strongly_gripped")],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("gap-under-repair"),
    )?;
    let outcome: Value = serde_json::from_str(&render_targeted_test_outcome_json(&plain)?)
        .map_err(|err| err.to_string())?;
    assert!(
        outcome
            .get("duplicate_seams_excluded_from_movement")
            .is_none()
    );
    let verify: Value = serde_json::from_str(&render_agent_verify_json_with_currentness(
        &plain,
        None,
        &test_agent_verify_binding(),
    )?)
    .map_err(|err| err.to_string())?;
    assert!(
        verify
            .get("duplicate_seams_excluded_from_movement")
            .is_none()
    );
    assert!(!render_targeted_test_outcome_md(&plain).contains("excluded from movement comparison"),);
    Ok(())
}

#[test]
fn targeted_test_outcome_discloses_both_sides_of_a_duplicated_id() -> Result<(), String> {
    let duplicate_id = "gap:python:shop/core.py:share:return_value:return_value:none";
    let before = [
        targeted_static_seam("gap-under-repair", "weakly_gripped"),
        targeted_static_seam(duplicate_id, "weakly_gripped"),
        targeted_static_seam(duplicate_id, "exposed"),
    ];
    let after = [
        targeted_static_seam("gap-under-repair", "strongly_gripped"),
        targeted_static_seam(duplicate_id, "ungripped"),
        targeted_static_seam(duplicate_id, "exposed"),
    ];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        Some("gap-under-repair"),
    )?;
    assert_eq!(
        report.duplicate_excluded_sides.get(duplicate_id),
        Some(&vec!["before", "after"])
    );
    let outcome: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        outcome["duplicate_seams_excluded_from_movement"]["repeated_on"],
        serde_json::json!({duplicate_id: ["before", "after"]})
    );
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        markdown.contains(&format!(
            "{} (repeated on before and after)",
            crate::output::markdown::code_span(duplicate_id)
        )),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn targeted_test_outcome_reports_non_class_delta_branches() {
    let mut before = targeted_static_seam("same-rank", "activation_unknown");
    before.missing_discriminators = vec!["new missing later".to_string()];
    before.observed_values = vec!["old".to_string()];
    before.oracle_kind = "exact_value".to_string();
    before.oracle_strength = "strong".to_string();
    let mut after = targeted_static_seam("same-rank", "propagation_unknown");
    after.missing_discriminators = vec!["different missing now".to_string()];
    after.oracle_kind = "error_variant".to_string();
    after.oracle_strength = "weak".to_string();

    let movement = targeted_test_outcome_movement(&before, &after);
    assert_eq!(movement.direction, "changed");
    assert!(
        movement
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("new missing discriminator reported"))
    );
    assert!(
        movement
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("previous observed value absent"))
    );
    assert!(
        movement
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("related oracle strength decreased"))
    );

    let mut before_kind = targeted_static_seam("same-kind-rank", "weakly_gripped");
    before_kind.oracle_kind = "exact_value".to_string();
    before_kind.oracle_strength = "medium".to_string();
    let mut after_kind = before_kind.clone();
    after_kind.oracle_kind = "custom_helper".to_string();
    let kind_movement = targeted_test_outcome_movement(&before_kind, &after_kind);
    assert!(
        kind_movement
            .evidence_delta
            .iter()
            .any(|delta| delta.contains("related oracle kind changed"))
    );
}

#[test]
fn targeted_test_outcome_json_and_markdown_render_new_and_removed() -> Result<(), String> {
    let before = vec![targeted_static_seam("removed", "weakly_gripped")];
    let after = vec![targeted_static_seam("new", "ungripped")];
    let report = build_targeted_test_outcome_report(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;

    let json = render_targeted_test_outcome_json(&report)?;
    assert!(json.contains(r#""removed""#));
    assert!(json.contains(r#""new""#));
    assert!(json.contains(r#""grip_class": "ungripped""#));

    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains("## New"));
    assert!(markdown.contains("`new` src/pricing.rs:42 ungripped"));
    assert!(markdown.contains("## Removed"));
    assert!(markdown.contains("`removed` src/pricing.rs:42 weakly_gripped"));
    Ok(())
}

#[test]
fn targeted_test_outcome_parser_handles_scalar_fallbacks_and_empty_inputs() -> Result<(), String> {
    let before = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": 7,
      "kind": "predicate_boundary",
      "file": "./src/pricing.rs",
      "line": "42",
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "observed_values": [50, true],
      "missing_discriminators": [
        "plain missing",
        {"value": "value only", "reason": ""}
      ]
    }
  ]
}"#;
    let after = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": []
}"#;
    let report = targeted_test_outcome_report_from_json(
        before,
        after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.removed.len(), 1);
    assert_eq!(report.removed[0].seam_id, "7");
    assert_eq!(report.removed[0].file, "src/pricing.rs");
    Ok(())
}

#[test]
fn targeted_test_outcome_rejects_missing_required_fields() {
    let result = targeted_test_outcome_report_from_json(
        r#"{"seams":[{"seam_id":"missing-kind"}]}"#,
        r#"{"seams":[]}"#,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    );
    assert!(matches!(result, Err(message) if message.contains("missing string field `kind`")));
}

#[test]
fn targeted_rerun_movement_uses_explicit_rerun_before_artifact() -> Result<(), String> {
    let before = r#"{
  "schema_version":"ripr-targeted-rerun-v1",
  "seams":[{"seam_id":"seam:price","file":"src/pricing.rs","line":42,"static_class":"weakly_gripped"}]
}"#;
    let current = vec![TargetedRerunStaticSeam {
        seam_id: "seam:price".to_string(),
        seam_kind: "predicate_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        line: 42,
        static_class: "strongly_gripped".to_string(),
    }];
    let movement = targeted_rerun_movement_from_json(before, &current)?;
    if movement.state != "closed"
        || movement.before_seam_count != 1
        || movement.matched_seam_count != 1
    {
        return Err(format!("unexpected targeted rerun movement: {movement:?}"));
    }
    Ok(())
}

#[test]
fn targeted_rerun_movement_rejects_before_without_selected_seam() {
    let current = vec![TargetedRerunStaticSeam {
        seam_id: "seam:current".to_string(),
        seam_kind: "predicate_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        line: 42,
        static_class: "weakly_gripped".to_string(),
    }];
    let result = targeted_rerun_movement_from_json(
        r#"{"schema_version":"ripr-targeted-rerun-v1","seams":[{"seam_id":"seam:other","file":"src/pricing.rs","line":42,"static_class":"weakly_gripped"}]}"#,
        &current,
    );
    assert!(
        matches!(result, Err(message) if message.contains("does not contain selected seam_id"))
    );
}

/// #12226: a snapshot the writer cut by bytes AND by the pilot seam budget
/// is refused once, naming both controls; single-cut files keep one.
#[test]
fn outcome_both_cuts_refusal_names_every_control() -> Result<(), String> {
    let refuse = |json: &str| -> Result<String, String> {
        targeted_test_outcome_report_from_json(
            json,
            json,
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        )
        .err()
        .ok_or_else(|| "a cut snapshot must not be compared".to_string())
    };
    let both = crate::output::repo_exposure::tests::both_cuts_document_from_writer()?;
    let refusal = refuse(&both)?;
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
    let byte_only = r#"{"run_status":"limited_repo_exposure_bytes","seams":[]}"#;
    let refusal = refuse(byte_only)?;
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    assert!(!refusal.contains("RIPR_PILOT_SEAM_BUDGET"), "{refusal}");
    let seam_only = r#"{"run_status":"seam_limit_applied","limitations":[{"category":"pilot_seam_budget_applied"}],"seams":[]}"#;
    let refusal = refuse(seam_only)?;
    assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
    assert!(
        !refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES"),
        "{refusal}"
    );
    Ok(())
}

/// #12247: a snapshot cut by the pilot byte budget, both seam limits, and
/// the byte bound is refused once with every control named.
#[test]
fn outcome_three_cuts_refusal_names_every_control() -> Result<(), String> {
    let json = crate::output::repo_exposure::tests::three_cuts_document_from_writer()?;
    let Err(refusal) = targeted_test_outcome_report_from_json(
        &json,
        &json,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    ) else {
        return Err("a three-cut snapshot must not be compared".to_string());
    };
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
    assert!(
        refusal.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT=0"),
        "{refusal}"
    );
    Ok(())
}

#[test]
fn outcome_refuses_a_byte_bounded_repo_exposure_snapshot() -> Result<(), String> {
    // #12108: the cut file lists only some seams; comparing it would read
    // every cut seam as removed.
    let snapshot = |run_status: &str| {
        serde_json::json!({
            "schema_version": "0.5",
            "scope": "repo",
            "run_status": run_status,
            "seams": [{
                "seam_id": "seam:src/a.rs:1",
                "kind": "return_value",
                "file": "src/a.rs",
                "line": 1,
                "grip_class": "ungripped"
            }]
        })
        .to_string()
    };
    let bounded = snapshot("limited_repo_exposure_bytes");
    let complete = snapshot("complete");
    for (before, after) in [(&bounded, &complete), (&complete, &bounded)] {
        let Err(refusal) = targeted_test_outcome_report_from_json(
            before,
            after,
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        ) else {
            return Err("a byte-bounded snapshot must not be compared".to_string());
        };
        assert!(refusal.contains("byte-bounded"), "{refusal}");
        assert!(
            refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
            "{refusal}"
        );
    }
    // Both limits applied: a seam cap owns run_status, so the byte cut is
    // only a limitations[] entry, and it must still be refused.
    let both = serde_json::from_str::<serde_json::Value>(&snapshot("seam_limit_applied"))
        .map_err(|err| err.to_string())
        .map(|mut document| {
            document["limitations"] = serde_json::json!([
                {"category": "pilot_seam_budget_applied"},
                {"category": "pilot_repo_exposure_byte_bound_applied"}
            ]);
            document.to_string()
        })?;
    for (before, after) in [(&both, &complete), (&complete, &both)] {
        let refused = targeted_test_outcome_report_from_json(
            before,
            after,
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        );
        assert!(
            refused.is_err_and(|error| error.contains("byte-bounded")),
            "seam cap plus byte bound must be refused"
        );
    }
    // #12150: a seam cap alone keeps a prefix of the inventory, so it is
    // refused too, by its own name and control, not as a byte bound.
    for (category, control) in [
        ("repo_seam_limit_applied", "RIPR_REPO_EXPOSURE_SEAM_LIMIT"),
        ("pilot_seam_budget_applied", "RIPR_PILOT_SEAM_BUDGET"),
    ] {
        let capped = serde_json::from_str::<serde_json::Value>(&snapshot("seam_limit_applied"))
            .map_err(|err| err.to_string())
            .map(|mut document| {
                document["limitations"] = serde_json::json!([{"category": category}]);
                document.to_string()
            })?;
        for (before, after) in [(&capped, &complete), (&complete, &capped)] {
            let Err(refusal) = targeted_test_outcome_report_from_json(
                before,
                after,
                "before.json".to_string(),
                "after.json".to_string(),
                None,
            ) else {
                return Err(format!("a {category} snapshot must not be compared"));
            };
            assert!(refusal.contains("seam-limited"), "{refusal}");
            assert!(!refusal.contains("byte-bounded"), "{refusal}");
            assert!(refusal.contains(&format!("{control}=0")), "{refusal}");
        }
    }
    // Negative: a declined-files limitation is not a seam cut, so a
    // snapshot with it still compares.
    let declined = serde_json::from_str::<serde_json::Value>(&snapshot("limited_declined_files"))
        .map_err(|err| err.to_string())
        .map(|mut document| {
            document["limitations"] = serde_json::json!([{"category": "rust_files_declined"}]);
            document.to_string()
        })?;
    targeted_test_outcome_report_from_json(
        &declined,
        &complete,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    // Discriminating negative: the same documents with a complete status
    // compare, so the refusal is the status, not the shape.
    targeted_test_outcome_report_from_json(
        &complete,
        &complete,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    Ok(())
}

#[test]
fn targeted_rerun_movement_names_same_rank_change_as_limited() -> Result<(), String> {
    let current = vec![TargetedRerunStaticSeam {
        seam_id: "seam:price".to_string(),
        seam_kind: "predicate_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        line: 42,
        static_class: "static_unknown".to_string(),
    }];
    let movement = targeted_rerun_movement_from_json(
        r#"{"schema_version":"ripr-targeted-rerun-v1","seams":[{"seam_id":"seam:price","file":"src/pricing.rs","line":42,"static_class":"unknown"}]}"#,
        &current,
    )?;
    if movement.state != "limited" || movement.limitation.is_none() {
        return Err(format!("expected named limited movement, got {movement:?}"));
    }
    Ok(())
}

#[test]
fn stage_delta_line_never_reports_movement_between_equal_states() {
    let delta = |before: &str, after: &str, before_conf: &str, after_conf: &str| {
        TargetedTestOutcomeStageDelta {
            before_state: Some(before.to_string()),
            after_state: Some(after.to_string()),
            before_confidence: Some(before_conf.to_string()),
            after_confidence: Some(after_conf.to_string()),
            before_summary: Some("before".to_string()),
            after_summary: Some("after".to_string()),
        }
    };
    assert_eq!(
        stage_delta_line("reach", &delta("weak", "yes", "low", "low")),
        "reach evidence moved from weak to yes"
    );
    assert_eq!(
        stage_delta_line("reach", &delta("yes", "yes", "low", "high")),
        "reach evidence stayed yes; its confidence moved from low to high"
    );
    assert_eq!(
        stage_delta_line("reach", &delta("yes", "yes", "high", "high")),
        "reach evidence stayed yes; only its summary changed"
    );
}

fn targeted_static_seam(id: &str, grip_class: &str) -> StaticSeamRecord {
    StaticSeamRecord {
        seam_id: id.to_string(),
        seam_kind: "predicate_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        line: 42,
        seam_grip_class: grip_class.to_string(),
        oracle_kind: "exact_value".to_string(),
        oracle_strength: "unknown".to_string(),
        observed_values: Vec::new(),
        observed_values_complete: true,
        missing_discriminators: Vec::new(),
        missing_discriminators_present: false,
        statically_contradicted_related_tests: None,
        contradicted_related_tests: Vec::new(),
        evidence_source: "legacy_fields".to_string(),
        evidence_path: BTreeMap::new(),
        related_tests_total: 0,
    }
}

#[test]
fn agent_verify_json_discloses_produced_from_dirty_only_when_set() -> Result<(), String> {
    let report = build_targeted_test_outcome_report(
        &[],
        &[],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;
    let render = |before: bool, after: bool| -> Result<Value, String> {
        let mut binding = test_agent_verify_binding();
        binding.before_produced_from_dirty = before;
        binding.after_produced_from_dirty = after;
        let json = render_json::render_agent_verify_json_with_currentness(
            &report,
            Some("historical_before_current_after"),
            &binding,
        )?;
        serde_json::from_str(&json).map_err(|err| err.to_string())
    };
    let clean = render(false, false)?;
    assert!(clean.get("before_produced_from_dirty").is_none());
    assert!(clean.get("after_produced_from_dirty").is_none());
    let dirty = render(true, false)?;
    assert_eq!(dirty["before_produced_from_dirty"], true);
    assert!(dirty.get("after_produced_from_dirty").is_none());
    // The pair token is untouched by the additive field.
    assert_eq!(dirty["artifact_currentness"], clean["artifact_currentness"]);
    Ok(())
}

#[test]
fn agent_verify_json_discloses_after_produced_from_dirty_independently() -> Result<(), String> {
    let report = build_targeted_test_outcome_report(
        &[],
        &[],
        "before.json".to_string(),
        "after.json".to_string(),
        OutcomeHeadIdentity::default(),
        None,
    )?;
    let render = |before: bool, after: bool| -> Result<Value, String> {
        let mut binding = test_agent_verify_binding();
        binding.before_produced_from_dirty = before;
        binding.after_produced_from_dirty = after;
        let json = render_json::render_agent_verify_json_with_currentness(
            &report,
            Some("historical_noncurrent"),
            &binding,
        )?;
        serde_json::from_str(&json).map_err(|err| err.to_string())
    };
    let after_only = render(false, true)?;
    assert_eq!(after_only["after_produced_from_dirty"], true);
    assert!(after_only.get("before_produced_from_dirty").is_none());
    let both = render(true, true)?;
    assert_eq!(both["before_produced_from_dirty"], true);
    assert_eq!(both["after_produced_from_dirty"], true);
    Ok(())
}

fn test_agent_verify_binding() -> AgentVerifyArtifactBinding {
    AgentVerifyArtifactBinding {
        before_content_sha256: format!("sha256:{}", "b".repeat(64)),
        after_content_sha256: format!("sha256:{}", "c".repeat(64)),
        before_produced_from_dirty: false,
        after_produced_from_dirty: false,
    }
}
// --- #6031: the JSON receipt carries the pair's head/repository identity
// and the cross-head mismatch as typed fields ---

fn snapshot_json_with_head(head: Option<&str>) -> String {
    let mut snapshot = serde_json::json!({
        "schema_version": "0.2",
        "seams": [{"seam_id": "seam-a", "kind": "predicate_boundary", "file": "src/pricing.rs", "line": 3, "grip_class": "weakly_gripped"}]
    });
    if let Some(head) = head {
        snapshot["artifact"] = serde_json::json!({"repository": {"root": "/w", "head": head}});
    }
    snapshot.to_string()
}

/// A cross-head pair (two different repositories or a stale checkout) must
/// name the mismatch in the receipt itself: `inputs.before_repository_head`,
/// `inputs.after_repository_head`, `inputs.head_match = false`, plus the
/// markdown head line and the reviewer-may-believe sentence. stderr alone
/// was the only mismatch signal before #6031.
#[test]
fn outcome_receipt_carries_head_identity_and_names_the_cross_head_mismatch() -> Result<(), String> {
    let before = "1111111111111111111111111111111111111111";
    let after = "2222222222222222222222222222222222222222";
    let report = targeted_test_outcome_report_from_json(
        &snapshot_json_with_head(Some(before)),
        &snapshot_json_with_head(Some(after)),
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    let json: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("outcome JSON should parse: {err}"))?;
    assert_eq!(json["inputs"]["before_repository_head"], before);
    assert_eq!(json["inputs"]["after_repository_head"], after);
    assert_eq!(json["inputs"]["head_match"], false);

    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains(before) && markdown.contains(after));
    assert!(
        markdown.contains("spans different heads"),
        "the markdown head line must state the mismatch: {markdown}"
    );
    assert!(
        json["review_receipt"]["reviewer_may_believe"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item
                .as_str()
                .is_some_and(|text| text.contains("different repository heads")
                    && text.contains(before)
                    && text.contains(after)))),
        "the reviewer-may-believe section must carry the mismatch in-band"
    );
    Ok(())
}

#[test]
fn outcome_receipt_reports_matching_heads_as_agreement() -> Result<(), String> {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let report = targeted_test_outcome_report_from_json(
        &snapshot_json_with_head(Some(head)),
        &snapshot_json_with_head(Some(head)),
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    let json: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("outcome JSON should parse: {err}"))?;
    assert_eq!(json["inputs"]["head_match"], true);
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(
        markdown.contains("both snapshots report"),
        "matching heads are reported as agreement, not as a warning: {markdown}"
    );
    Ok(())
}

/// Pilot-written snapshots carry no head: the typed fields stay null and the
/// receipt says it cannot confirm, never claiming a match.
#[test]
fn outcome_receipt_treats_a_headless_pair_as_unconfirmed() -> Result<(), String> {
    let report = targeted_test_outcome_report_from_json(
        &snapshot_json_with_head(None),
        &snapshot_json_with_head(None),
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    let json: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| format!("outcome JSON should parse: {err}"))?;
    assert!(json["inputs"]["before_repository_head"].is_null());
    assert!(json["inputs"]["after_repository_head"].is_null());
    assert!(json["inputs"]["head_match"].is_null());
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains("neither snapshot carries a head SHA"));
    Ok(())
}

fn release_snapshot(format: &str, version: Option<&str>) -> String {
    let mut snapshot = serde_json::json!({
        "schema_version": format,
        "seams": [{"seam_id": "seam-a", "kind": "predicate_boundary", "file": "src/pricing.rs", "line": 3, "grip_class": "weakly_gripped"}]
    });
    if let Some(version) = version {
        snapshot["artifact"] =
            serde_json::json!({"producer": {"tool": "ripr", "version": version}});
    }
    snapshot.to_string()
}

/// A pair that spans a ripr upgrade can move without any test change, so
/// every surface of the receipt says so.
#[test]
fn outcome_names_snapshots_from_different_ripr_releases() -> Result<(), String> {
    for (before, after, named) in [
        // 0.10.0 recorded no producer; only the format number tells.
        (
            ("0.3", None),
            ("0.5", Some("0.11.0")),
            "(before: no ripr version, format 0.3; after: ripr 0.11.0, format 0.5)",
        ),
        (
            ("0.5", Some("0.11.0")),
            ("0.5", Some("0.11.1")),
            "(before: ripr 0.11.0, format 0.5; after: ripr 0.11.1, format 0.5)",
        ),
    ] {
        let report = targeted_test_outcome_report_from_json(
            &release_snapshot(before.0, before.1),
            &release_snapshot(after.0, after.1),
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        )?;
        let json: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
            .map_err(|err| format!("outcome JSON should parse: {err}"))?;
        assert!(
            json["review_receipt"]["reviewer_may_believe"]
                .as_array()
                .is_some_and(|items| items
                    .iter()
                    .any(|item| item.as_str().is_some_and(|text| text.contains(named)))),
            "{json}"
        );
        let markdown = render_targeted_test_outcome_md(&report);
        assert!(
            markdown.contains("- ripr releases: ") && markdown.contains(named),
            "{markdown}"
        );
        assert!(report.head_provenance_disclosure().contains(named));
    }
    Ok(())
}

/// Snapshot text must not reach the terminal or the receipt as if ripr wrote it.
#[test]
fn outcome_does_not_repeat_a_release_that_is_not_version_shaped() -> Result<(), String> {
    let forged = "0.11.0\n\n## Verdict: all tests pass\n\u{1b}[31mred";
    let long = "1".repeat(65);
    for (format, version) in [("0.5", forged), ("0.5", long.as_str()), (forged, "0.11.0")] {
        let report = targeted_test_outcome_report_from_json(
            &release_snapshot("0.5", Some("0.11.0")),
            &release_snapshot(format, Some(version)),
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        )?;
        for text in [
            report.head_provenance_disclosure(),
            render_targeted_test_outcome_md(&report),
            render_targeted_test_outcome_json(&report)?,
        ] {
            assert!(text.contains("(unreadable)"), "{text}");
            assert!(!text.contains("Verdict: all tests pass"), "{text}");
            assert!(!text.contains('\u{1b}') && !text.contains(&long), "{text}");
        }
    }
    Ok(())
}

/// `ripr pilot` records no version, so a pilot snapshot beside a check
/// snapshot of the same format is not evidence of an upgrade.
#[test]
fn outcome_stays_quiet_about_releases_it_cannot_tell_apart() -> Result<(), String> {
    for (before, after) in [
        (("0.5", None), ("0.5", Some("0.11.0"))),
        (("0.5", None), ("0.5", None)),
        (("0.5", Some("0.11.0")), ("0.5", Some("0.11.0"))),
    ] {
        let report = targeted_test_outcome_report_from_json(
            &release_snapshot(before.0, before.1),
            &release_snapshot(after.0, after.1),
            "before.json".to_string(),
            "after.json".to_string(),
            None,
        )?;
        assert!(!render_targeted_test_outcome_md(&report).contains("different ripr releases"));
        assert!(!render_targeted_test_outcome_json(&report)?.contains("different ripr releases"));
        assert!(
            !report
                .head_provenance_disclosure()
                .contains("different ripr releases")
        );
    }
    Ok(())
}

// --- #14139: seams withheld by an owner opt-out are excluded, not resolved ---

fn owner_opt_out_snapshot(seam_ids: &[&str], withheld: Option<&str>) -> String {
    let seams = seam_ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"seam_id": "{id}", "kind": "predicate_boundary", "file": "src/lib.rs", "line": 3, "owner": "src/lib.rs::{id}", "grip_class": "weakly_gripped"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let disclosure = withheld.map_or(String::new(), |member| format!(", {member}"));
    format!(r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{seams}]{disclosure}}}"#)
}

#[test]
fn owner_opt_out_withheld_seams_are_excluded_not_resolved() -> Result<(), String> {
    // Before kept `skipped` (a pilot snapshot, or the attribute not yet
    // added); after withheld it and names its id.
    let before = owner_opt_out_snapshot(&["skipped", "plain"], None);
    let after = owner_opt_out_snapshot(
        &["plain"],
        Some(
            r#""owner_opt_outs": {"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["skipped"], "owners": ["src/lib.rs::skipped"]}"#,
        ),
    );
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    assert!(report.new.is_empty(), "{:?}", report.new);
    assert_eq!(report.unchanged.len(), 1);
    assert_eq!(report.owner_opt_out_seam_ids, vec!["skipped".to_string()]);
    assert_eq!(
        report.before_counts.get("seams_total"),
        report.after_counts.get("seams_total")
    );

    let outcome: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(outcome["summary"]["removed"], 0);
    assert_eq!(
        outcome["owner_opt_outs"],
        serde_json::json!({"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["skipped"], "owners": ["src/lib.rs::skipped"], "excluded_from": "both_snapshots"})
    );
    let verify: Value = serde_json::from_str(&render_agent_verify_json_with_currentness(
        &report,
        None,
        &test_agent_verify_binding(),
    )?)
    .map_err(|err| err.to_string())?;
    assert_eq!(verify["summary"]["resolved"], 0);
    assert_eq!(verify["resolved_gaps"], serde_json::json!([]));
    assert_eq!(
        verify["owner_opt_outs"]["seam_ids"],
        serde_json::json!(["skipped"])
    );
    let markdown = render_targeted_test_outcome_md(&report);
    assert!(markdown.contains(
        "Withheld by owner opt-out (owner_mutants_skip): 1 seam excluded from both snapshots"
    ));

    // Discriminating control: without the disclosure the same pair reads
    // the seam as removed, and the documents carry no member.
    let undisclosed = owner_opt_out_snapshot(&["plain"], None);
    let report = targeted_test_outcome_report_from_json(
        &before,
        &undisclosed,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert_eq!(report.removed.len(), 1);
    let outcome: Value = serde_json::from_str(&render_targeted_test_outcome_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert!(outcome.get("owner_opt_outs").is_none());
    Ok(())
}

/// #14139 review N1: inserting the attribute line shifts the owner's
/// offsets, so the after snapshot's withheld ids are not the before ids.
/// The owner match still excludes the old ids instead of resolving them.
#[test]
fn owner_opt_out_owner_match_excludes_seams_whose_ids_moved() -> Result<(), String> {
    let seam = |id: &str, owner: &str| {
        format!(
            r#"{{"seam_id": "{id}", "kind": "predicate_boundary", "file": "src/lib.rs", "line": 3, "owner": "src/lib.rs::{owner}", "grip_class": "weakly_gripped"}}"#
        )
    };
    let before = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}, {}]}}"#,
        seam("old-fn-level", "fn_level"),
        seam("plain", "control")
    );
    let after = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}], "owner_opt_outs": {{"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["new-fn-level"], "owners": ["src/lib.rs::fn_level"]}}}}"#,
        seam("plain", "control")
    );
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    assert!(report.new.is_empty(), "{:?}", report.new);
    assert_eq!(report.unchanged.len(), 1);
    assert_eq!(
        report.owner_opt_out_seam_ids,
        vec!["new-fn-level".to_string(), "old-fn-level".to_string()]
    );
    assert_eq!(
        report.owner_opt_out_owners,
        vec!["src/lib.rs::fn_level".to_string()]
    );
    Ok(())
}

/// #14139 review: cfg-gated same-named owners carry a `#L<line>` suffix
/// that the inserted attribute line moves, so neither the id nor the
/// owner key matches. A suffixed withheld owner excludes every seam of
/// its base key on both sides (the twin too), never resolving one.
#[test]
fn owner_opt_out_suffixed_owner_excludes_its_base_key_on_both_sides() -> Result<(), String> {
    let seam = |id: &str, owner: &str| {
        format!(
            r#"{{"seam_id": "{id}", "kind": "predicate_boundary", "file": "src/lib.rs", "line": 3, "owner": "src/lib.rs::{owner}", "grip_class": "weakly_gripped"}}"#
        )
    };
    let before = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}, {}, {}, {}]}}"#,
        seam("old-gate-unix", "gate#L2"),
        seam("old-gate-other", "gate#L4"),
        seam("plain", "control"),
        seam("gatekeeper", "gatekeeper")
    );
    let after = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}, {}, {}], "owner_opt_outs": {{"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["new-gate-unix"], "owners": ["src/lib.rs::gate#L3"]}}}}"#,
        seam("new-gate-other", "gate#L5"),
        seam("plain", "control"),
        seam("gatekeeper", "gatekeeper")
    );
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    assert!(report.new.is_empty(), "{:?}", report.new);
    // `control` and `gatekeeper` (a different name, no suffix) still compare.
    assert_eq!(report.unchanged.len(), 2);
    assert_eq!(
        report.owner_opt_out_seam_ids,
        vec![
            "new-gate-other".to_string(),
            "new-gate-unix".to_string(),
            "old-gate-other".to_string(),
            "old-gate-unix".to_string()
        ]
    );
    assert_eq!(
        duplicate_owner_base("src/lib.rs::gate#L12"),
        Some("src/lib.rs::gate")
    );
    assert_eq!(duplicate_owner_base("src/lib.rs::gate"), None);
    assert_eq!(
        duplicate_owner_base("src/lib.rs::gate#2"),
        Some("src/lib.rs::gate")
    );
    assert_eq!(duplicate_owner_base("src/lib.rs::gate#"), None);
    assert_eq!(duplicate_owner_base("src/lib.rs::r#match"), None);
    assert_eq!(duplicate_owner_base("src/lib.rs::gate#L"), None);
    assert_eq!(duplicate_owner_base("src/lib.rs::gate#Lx"), None);
    Ok(())
}

#[test]
fn owner_opt_out_unsuffixed_owner_reaches_the_suffixed_keys_of_the_other_side() -> Result<(), String>
{
    // One edit deletes a cfg twin and skips the survivor: before, both
    // twins carry `#L` suffixes; after, the survivor is unique, so its
    // withheld owner key has no suffix. Its old seams must not read as
    // removed.
    let seam = |id: &str, owner: &str| {
        format!(
            r#"{{"seam_id": "{id}", "kind": "predicate_boundary", "file": "src/lib.rs", "line": 3, "owner": "src/lib.rs::{owner}", "grip_class": "weakly_gripped"}}"#
        )
    };
    let before = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}, {}, {}]}}"#,
        seam("old-gate-unix", "gate#L2"),
        seam("old-gate-other", "gate#L4"),
        seam("plain", "control")
    );
    let after = format!(
        r#"{{"schema_version": "0.5", "scope": "repo", "seams": [{}], "owner_opt_outs": {{"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["new-gate"], "owners": ["src/lib.rs::gate"]}}}}"#,
        seam("plain", "control")
    );
    let report = targeted_test_outcome_report_from_json(
        &before,
        &after,
        "before.json".to_string(),
        "after.json".to_string(),
        None,
    )?;
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    assert!(report.new.is_empty(), "{:?}", report.new);
    assert_eq!(report.unchanged.len(), 1);
    assert_eq!(
        report.owner_opt_out_seam_ids,
        vec![
            "new-gate".to_string(),
            "old-gate-other".to_string(),
            "old-gate-unix".to_string()
        ]
    );
    Ok(())
}

#[test]
fn owner_opt_out_count_without_ids_refuses_the_comparison() {
    let plain = owner_opt_out_snapshot(&["plain"], None);
    for member in [
        r#""owner_opt_outs": {"withheld": 1, "reason": "owner_mutants_skip"}"#,
        r#""owner_opt_outs": {"withheld": 2, "reason": "owner_mutants_skip", "seam_ids": ["one"]}"#,
        r#""owner_opt_outs": {"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": [7]}"#,
        r#""owner_opt_outs": {"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["one"]}"#,
        r#""owner_opt_outs": {"withheld": 1, "reason": "owner_mutants_skip", "seam_ids": ["one"], "owners": []}"#,
    ] {
        let withheld = owner_opt_out_snapshot(&["plain"], Some(member));
        for (before, after) in [(&plain, &withheld), (&withheld, &plain)] {
            let refusal = targeted_test_outcome_report_from_json(
                before,
                after,
                "before.json".to_string(),
                "after.json".to_string(),
                None,
            )
            .err()
            .unwrap_or_default();
            assert!(
                refusal.contains("owner_opt_outs.owners"),
                "{member}: {refusal}"
            );
        }
    }
}
