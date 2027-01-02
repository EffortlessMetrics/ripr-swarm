#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

#[test]
fn calibration_refuses_a_byte_bounded_repo_exposure_file() -> Result<(), String> {
    let bounded = [
        r#"{"run_status":"limited_repo_exposure_bytes","seams":[]}"#,
        r#"{"run_status":"seam_limit_applied","limitations":[{"category":"pilot_repo_exposure_byte_bound_applied"}],"seams":[]}"#,
    ];
    for repo in bounded {
        let error = mutation_calibration_report_from_json(repo, "[]")
            .err()
            .ok_or("a byte-bounded file must not calibrate")?;
        assert!(error.contains("byte-bounded"), "{error}");
    }
    // #12150: a seam cap alone is refused by its own name and control.
    let capped = r#"{"run_status":"seam_limit_applied","limitations":[{"category":"pilot_seam_budget_applied"}],"seams":[]}"#;
    let error = mutation_calibration_report_from_json(capped, "[]")
        .err()
        .ok_or("a seam-capped file must not calibrate")?;
    assert!(!error.contains("byte-bounded"), "{error}");
    assert!(error.contains("seam-limited"), "{error}");
    assert!(error.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{error}");
    // Negative: a complete file is not refused for a cut.
    let complete = r#"{"run_status":"complete","seams":[]}"#;
    let error = mutation_calibration_report_from_json(complete, "[]")
        .err()
        .unwrap_or_default();
    assert!(!error.contains("seam-limited"), "{error}");
    Ok(())
}

/// #12226: a file the writer cut by bytes AND by the pilot seam budget is
/// refused once, naming both controls; single-cut files keep one.
#[test]
fn calibration_both_cuts_refusal_names_every_control() -> Result<(), String> {
    let refuse = |repo: &str| -> Result<String, String> {
        mutation_calibration_report_from_json(repo, "[]")
            .err()
            .ok_or_else(|| "a cut file must not calibrate".to_string())
    };
    let both = crate::output::repo_exposure::tests::both_cuts_document_from_writer()?;
    let error = refuse(&both)?;
    assert!(
        error.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{error}"
    );
    assert!(error.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{error}");
    let error = refuse(r#"{"run_status":"limited_repo_exposure_bytes","seams":[]}"#)?;
    assert!(
        error.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{error}"
    );
    assert!(!error.contains("RIPR_PILOT_SEAM_BUDGET"), "{error}");
    let error = refuse(
        r#"{"run_status":"seam_limit_applied","limitations":[{"category":"pilot_seam_budget_applied"}],"seams":[]}"#,
    )?;
    assert!(error.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{error}");
    assert!(!error.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES"), "{error}");
    Ok(())
}

#[test]
fn public_parser_exposes_the_same_cargo_mutants_importer() -> Result<(), String> {
    let json = r#"{
  "outcomes": [
    {
      "scenario": {"Mutant": {
        "name": "src/lib.rs:8:1: replace answer with 0",
        "file": "src/lib.rs",
        "span": {"start": {"line": 8, "column": 1}, "end": {"line": 8, "column": 2}},
        "replacement": "0",
        "genre": "FnValue"
      }},
      "summary": "CaughtMutant"
    }
  ]
}"#;
    let internal = parse_mutation_outcomes_json(json)?;
    let public = parse_cargo_mutants_outcomes_json(json)?;
    assert_eq!(internal.len(), 1);
    assert_eq!(public.len(), 1);
    assert_eq!(public[0].runtime_outcome, "caught");
    assert_eq!(public[0].mutant_id, internal[0].mutant_id);
    assert_eq!(public[0].file, internal[0].file);
    assert_eq!(public[0].line, internal[0].line);
    assert_eq!(public[0].mutation_operator, internal[0].mutation_operator);
    assert_eq!(public[0].runtime_outcome, internal[0].runtime_outcome);
    assert_eq!(public[0].span, internal[0].span);
    assert!(!public[0].span_conflict);
    assert_eq!(
        public[0].span,
        Some(CargoMutantsRuntimeSpan {
            start: (8, 1),
            end: (8, 2),
        })
    );
    Ok(())
}

#[test]
fn public_parser_exposes_span_conflict_and_the_shared_join_drops_it() -> Result<(), String> {
    let json = r#"{
  "outcomes": [
    {
      "scenario": {"Mutant": {
        "name": "src/lib.rs:4:9: replace x with y",
        "file": "src/lib.rs",
        "span": {"start": {"line": 4, "column": 9}, "end": {"line": 4, "column": 10}},
        "replacement": "y",
        "genre": "BinaryOperator"
      }},
      "summary": "CaughtMutant"
    },
    {
      "scenario": {"Mutant": {
        "name": "src/lib.rs:4:9: replace x with y",
        "file": "src/lib.rs",
        "span": {"start": {"line": 4, "column": 12}, "end": {"line": 4, "column": 13}},
        "replacement": "y",
        "genre": "BinaryOperator"
      }},
      "summary": "CaughtMutant"
    }
  ]
}"#;
    let public = parse_cargo_mutants_outcomes_json(json)?;
    assert_eq!(public.len(), 1);
    assert!(public[0].span_conflict);
    assert_eq!(public[0].span, None);
    let seams = [CargoMutantsSeamLocation {
        file: "src/lib.rs".to_string(),
        line: 4,
        column: Some(1),
        end_line: Some(4),
        end_column: Some(20),
    }];
    assert_eq!(
        join_cargo_mutants_location(&public[0], &seams),
        CargoMutantsLocationJoin::Unmatched("conflicting_runtime_location")
    );
    Ok(())
}

#[test]
fn zero_recognized_mutant_records_fail_closed_instead_of_all_matched() -> Result<(), String> {
    let repo = repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42);
    for (label, mutants) in [
        ("empty array", "[]"),
        ("empty object", "{}"),
        ("non-mutant array", r#"["hello"]"#),
        ("empty outcomes list", r#"{"outcomes":[]}"#),
    ] {
        let error = match mutation_calibration_report_from_json(&repo, mutants) {
            Err(error) => error,
            Ok(_) => {
                return Err(format!("{label}: zero-record JSON must fail closed"));
            }
        };
        assert!(
            error.contains("0 mutant records recognized"),
            "{label}: expected a zero-record error, got {error}"
        );
        assert!(
            error.contains("expected cargo-mutants outcomes.json or mutants.json"),
            "{label}: error should name the accepted artifacts, got {error}"
        );
        assert!(
            !error.contains("All imported runtime mutants matched a static seam"),
            "{label}: fail-closed error must not reuse the vacuous all-matched wording: {error}"
        );
    }
    Ok(())
}

fn snapshot_with_head(head: Option<&str>) -> String {
    match head {
        Some(head) => serde_json::json!({
            "schema_version": "0.2",
            "artifact": { "repository": { "root": "/w", "head": head } },
            "seams": [{
                "seam_id": "67fc764ba37d77bd",
                "kind": "predicate_boundary",
                "file": "src/lib.rs",
                "line": 2,
                "grip_class": "strongly_gripped",
                "related_tests": [],
                "observed_values": [],
                "missing_discriminators": []
            }]
        }),
        None => serde_json::json!({
            "schema_version": "0.2",
            "seams": [{
                "seam_id": "67fc764ba37d77bd",
                "kind": "predicate_boundary",
                "file": "src/lib.rs",
                "line": 2,
                "grip_class": "strongly_gripped",
                "related_tests": [],
                "observed_values": [],
                "missing_discriminators": []
            }]
        }),
    }
    .to_string()
}

fn foreign_same_line_mutants() -> &'static str {
    r#"{"mutants":[{"id":"other-repo-mutant","file":"src/lib.rs","line":2,"operator":"replace - with +","outcome":"missed"}]}"#
}

fn mutants_with_head(head: Option<&str>) -> String {
    match head {
        Some(head) => serde_json::json!({
            "artifact": { "repository": { "root": "/other", "head": head } },
            "mutants": [{
                "id": "other-repo-mutant",
                "file": "src/lib.rs",
                "line": 2,
                "operator": "replace - with +",
                "outcome": "missed"
            }]
        }),
        None => serde_json::json!({
            "mutants": [{
                "id": "other-repo-mutant",
                "file": "src/lib.rs",
                "line": 2,
                "operator": "replace - with +",
                "outcome": "missed"
            }]
        }),
    }
    .to_string()
}

/// A foreign mutant on a coincidental file:line still joins. The
/// disclosure is the honesty surface; this PR does not refuse the join.
#[test]
fn foreign_same_line_mutant_still_joins_by_file_line() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &snapshot_with_head(None),
        foreign_same_line_mutants(),
    )?;
    assert_eq!(
        report.matched.len(),
        1,
        "the issue's coincidental file:line still joins"
    );
    assert_eq!(report.matched[0].join_method, "file_line");
    assert_eq!(
        confidence_label_for_match(&report.matched[0]),
        "contradicts_static_clean"
    );
    assert_eq!(
        report.matched[0].mutation.mutant_id.as_deref(),
        Some("other-repo-mutant")
    );
    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains("`file_line` | `contradicts_static_clean`"),
        "the rendered row must still carry the high-signal label:\\n{markdown}"
    );
    Ok(())
}

/// A mutant whose path is not in the snapshot inventory stays unmatched.
/// Pin this so the provenance warning does not start refusing or
/// rewriting location joins that already have an unmatched reason.
#[test]
fn mutant_on_a_file_absent_from_the_snapshot_stays_unmatched() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &snapshot_with_head(None),
        r#"{"mutants":[{"id":"other-path","file":"src/other.rs","line":2,"operator":"replace - with +","outcome":"missed"}]}"#,
    )?;
    assert!(
        report.matched.is_empty(),
        "a path not in the snapshot inventory must not join: {:?}",
        report.matched
    );
    assert_eq!(report.unmatched_mutants.len(), 1);
    assert_eq!(report.unmatched_mutants[0].reason, "no_seam_on_line");
    Ok(())
}

#[test]
fn calibrate_disclosure_warns_when_neither_artifact_has_a_head() {
    let line = calibrate_head_provenance_disclosure(
        &snapshot_with_head(None),
        foreign_same_line_mutants(),
    );
    assert!(
        line.contains("does not carry a head SHA"),
        "identity-free snapshot plus cargo-mutants JSON must keep the caveat: {line}"
    );
    assert!(
        line.contains("same repository and adjacent commits"),
        "the caveat must name the same-repo obligation: {line}"
    );
    assert!(
        !line.contains("repository head "),
        "must not invent a head the artifacts do not carry: {line}"
    );
}

#[test]
fn calibrate_disclosure_names_the_snapshot_head_when_mutants_have_none() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let line = calibrate_head_provenance_disclosure(
        &snapshot_with_head(Some(head)),
        foreign_same_line_mutants(),
    );
    assert!(
        line.contains(head),
        "the snapshot head must be named: {line}"
    );
    assert!(
        line.contains("join assumes that subject"),
        "a headed snapshot must state which subject the join assumes: {line}"
    );
    assert!(
        line.contains("does not carry a head SHA"),
        "cargo-mutants without a head must still get the caveat: {line}"
    );
}

#[test]
fn calibrate_disclosure_flags_different_heads() {
    let snapshot = "1111111111111111111111111111111111111111";
    let mutants = "2222222222222222222222222222222222222222";
    let line = calibrate_head_provenance_disclosure(
        &snapshot_with_head(Some(snapshot)),
        &mutants_with_head(Some(mutants)),
    );
    assert!(
        line.contains(snapshot) && line.contains(mutants),
        "both heads must be named: {line}"
    );
    assert!(
        line.contains("different repository heads"),
        "a mismatch must be stated as a different subject: {line}"
    );
    assert!(
        !line.contains("does not carry a head SHA"),
        "must not claim a missing head when both artifacts name one: {line}"
    );
}

#[test]
fn calibrate_disclosure_reports_matching_heads_as_agreement() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let line = calibrate_head_provenance_disclosure(
        &snapshot_with_head(Some(head)),
        &mutants_with_head(Some(head)),
    );
    assert!(line.contains(head), "the shared head must be named: {line}");
    assert!(
        line.contains("same commit"),
        "matching heads must be reported as agreement: {line}"
    );
    assert!(
        !line.contains("does not carry a head SHA"),
        "must not claim the artifacts lack a head they carry: {line}"
    );
}

#[test]
fn calibrate_disclosure_warns_when_only_mutants_name_a_head() {
    let head = "3333333333333333333333333333333333333333";
    let line = calibrate_head_provenance_disclosure(
        &snapshot_with_head(None),
        &mutants_with_head(Some(head)),
    );
    assert!(
        line.contains(head),
        "the mutants head must be named: {line}"
    );
    assert!(
        line.contains("does not carry a head SHA"),
        "a headless snapshot must keep the caveat: {line}"
    );
}

/// A combined directory array whose members record no head at all still
/// reads as no mutants head. Directory input combines outcomes.json +
/// mutants.json into a JSON array; a headless array must not invent one.
#[test]
fn calibrate_disclosure_treats_combined_directory_array_as_no_mutants_head() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let combined = r#"[{"outcomes":[{"id":"m1","file":"src/lib.rs","line":2,"outcome":"missed"}]},{"mutants":[]}]"#;
    let line = calibrate_head_provenance_disclosure(&snapshot_with_head(Some(head)), combined);
    assert!(
        line.contains(head) && line.contains("does not carry a head SHA"),
        "a headless combined directory array is not a headed mutants file: {line}"
    );
    assert!(
        !line.contains("different repository heads"),
        "an array must not be parsed as a conflicting head: {line}"
    );
}

/// #8753 review: a headed cargo-mutants directory must keep its head
/// identity when the CLI combines outcomes.json + mutants.json into an
/// array. The combined array is what `read_calibration_mutants_json`
/// produces, so the disclosure must read the member head instead of
/// reporting "no head SHA".
#[test]
fn calibrate_disclosure_reads_agreeing_directory_member_heads() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let combined = format!(
        r#"[{{"artifact":{{"repository":{{"head":"{head}"}}}},"outcomes":[{{"id":"m1","file":"src/lib.rs","line":2,"outcome":"missed"}}]}},{{"mutants":[]}}]"#
    );
    let line = calibrate_head_provenance_disclosure(&snapshot_with_head(Some(head)), &combined);
    assert!(
        line.contains(head) && line.contains("same commit"),
        "agreeing directory members must surface the shared head: {line}"
    );
    assert!(
        !line.contains("does not carry a head SHA"),
        "a head recorded in a member file must not be reported as absent: {line}"
    );
}

/// Disagreeing directory members must name both heads as a conflict;
/// missing snapshot identity remains a separate disclosed limitation.
#[test]
fn calibrate_disclosure_names_conflicting_directory_member_heads() {
    let first = "1111111111111111111111111111111111111140";
    let second = "2222222222222222222222222222222222222241";
    let combined = format!(
        r#"[{{"artifact":{{"repository":{{"head":"{first}"}}}},"outcomes":[{{"id":"m1","file":"src/lib.rs","line":2,"outcome":"missed"}}]}},{{"artifact":{{"repository":{{"head":"{second}"}}}},"mutants":[]}}]"#
    );
    let line = calibrate_head_provenance_disclosure(&snapshot_with_head(None), &combined);
    assert!(
        line.contains(first) && line.contains(second),
        "both member heads must be named: {line}"
    );
    assert!(
        line.contains("conflicting repository heads"),
        "disagreement must be disclosed as a conflict: {line}"
    );
    assert!(
        line.contains("repo-exposure snapshot does not carry a head SHA")
            && !line.contains("cargo-mutants JSON does not carry a head SHA"),
        "snapshot absence must not hide the recorded mutant-head conflict: {line}"
    );
}

/// The report provenance (md and JSON) must reflect the same directory
/// member heads as the stderr disclosure: agreeing members give
/// `same_head`, disagreeing members give `conflicting_mutants_heads`
/// with every head named.
#[test]
fn calibration_report_provenance_tracks_directory_member_heads() -> Result<(), String> {
    let head = "1111111111111111111111111111111111111140";
    let other = "2222222222222222222222222222222222222241";
    let exposure = format!(
        r#"{{"artifact":{{"repository":{{"head":"{head}"}}}},"seams":[
            {{"seam_id":"seam-a","kind":"predicate_boundary","file":"src/lib.rs","line":2,"grip_class":"ungripped"}}
        ]}}"#
    );
    let agreeing = format!(
        r#"[{{"artifact":{{"repository":{{"head":"{head}"}}}},"outcomes":[{{"id":"m1","seam_id":"seam-a","operator":"replace","outcome":"missed"}}]}},{{"mutants":[{{"id":"m1","seam_id":"seam-a","operator":"replace"}}]}}]"#
    );
    let report = mutation_calibration_report_from_json(&exposure, &agreeing)?;
    assert_eq!(report.provenance.mutants_head.as_deref(), Some(head));
    assert_eq!(report.provenance.verdict(), "same_head");
    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains(&format!("repository head {head}")),
        "the md Provenance section must name the shared head:\n{markdown}"
    );

    let conflicting = format!(
        r#"[{{"artifact":{{"repository":{{"head":"{head}"}}}},"outcomes":[{{"id":"m1","seam_id":"seam-a","operator":"replace","outcome":"missed"}}]}},{{"artifact":{{"repository":{{"head":"{other}"}}}},"mutants":[{{"id":"m1","seam_id":"seam-a","operator":"replace"}}]}}]"#
    );
    let report = mutation_calibration_report_from_json(&exposure, &conflicting)?;
    assert_eq!(report.provenance.verdict(), "conflicting_mutants_heads");
    assert!(
        report.provenance.mutants_head.is_none(),
        "a conflict must not pick one member head: {:?}",
        report.provenance
    );
    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert_eq!(value["provenance"]["verdict"], "conflicting_mutants_heads");
    assert_eq!(
        value["provenance"]["mutants_head_conflict"],
        serde_json::json!([head, other])
    );
    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains("conflicting repository heads")
            && markdown.contains(head)
            && markdown.contains(other),
        "the md Provenance section must disclose the conflict and name both heads:\n{markdown}"
    );
    Ok(())
}

/// Placeholders and short SHAs are absent heads, using the same
/// `is_full_sha` rule as `ripr outcome`. A reader coupled to one
/// spelling of "unavailable" would miss the rest.
#[test]
fn calibrate_disclosure_treats_a_placeholder_as_no_head() {
    for placeholder in [
        "unavailable",
        "not_available",
        "none",
        "2bd22c0b",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        "2bd22c0b0718157870e2e78c9a70b9da1c9c1b2",
        "  ",
    ] {
        let line = calibrate_head_provenance_disclosure(
            &snapshot_with_head(Some(placeholder)),
            foreign_same_line_mutants(),
        );
        assert!(
            line.contains("does not carry a head SHA")
                && !line.contains(&format!("head {placeholder}")),
            "{placeholder:?} is not a Git object name and must read as an absent head: {line}"
        );
    }
}

#[test]
fn calibration_provenance_verdict_covers_all_head_combinations() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let other = "3333333333333333333333333333333333333333";
    let cases = [
        (None, None, "no_head_recorded"),
        (Some(head), None, "only_repo_exposure_head"),
        (None, Some(head), "only_mutants_head"),
        (Some(head), Some(head), "same_head"),
        (Some(head), Some(other), "different_heads"),
    ];
    for (repo_exposure_head, mutants_head, expected) in cases {
        let provenance = CalibrationProvenance {
            repo_exposure_head: repo_exposure_head.map(str::to_string),
            mutants_head: mutants_head.map(str::to_string),
            mutants_head_conflict: Vec::new(),
        };
        assert_eq!(
            provenance.verdict(),
            expected,
            "verdict must map ({repo_exposure_head:?}, {mutants_head:?}) to {expected}"
        );
    }
}

#[test]
fn calibration_provenance_disclosure_sentence_is_nonempty_and_names_verdict_facts() {
    let head = "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21";
    let other = "3333333333333333333333333333333333333333";
    for (repo_exposure_head, mutants_head) in [
        (None, None),
        (Some(head.to_string()), None),
        (None, Some(head.to_string())),
        (Some(head.to_string()), Some(head.to_string())),
        (Some(head.to_string()), Some(other.to_string())),
    ] {
        let provenance = CalibrationProvenance {
            repo_exposure_head,
            mutants_head,
            mutants_head_conflict: Vec::new(),
        };
        let sentence = provenance.disclosure_sentence();
        assert!(
            !sentence.trim().is_empty(),
            "every verdict must disclose something: {provenance:?}"
        );
        if let Some(head) = &provenance.repo_exposure_head {
            assert!(
                sentence.contains(head),
                "the repo-exposure head must be named: {sentence}"
            );
        }
        if let Some(head) = &provenance.mutants_head {
            assert!(
                sentence.contains(head),
                "the mutants head must be named: {sentence}"
            );
        }
    }
}

#[test]
fn calibration_provenance_json_shape_mirrors_verdict() {
    let provenance = CalibrationProvenance {
        repo_exposure_head: Some("2bd22c0b0718157870e2e78c9a70b9da1c9c1b21".to_string()),
        mutants_head: None,
        mutants_head_conflict: Vec::new(),
    };
    let value = provenance.json();
    assert_eq!(
        value["repo_exposure_head"],
        "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21"
    );
    assert_eq!(value["mutants_head"], serde_json::Value::Null);
    assert_eq!(value["verdict"], "only_repo_exposure_head");
    assert!(
        value.get("mutants_head_conflict").is_none(),
        "agreeing inputs must keep the common shape byte-stable: {value}"
    );
    let empty = CalibrationProvenance::default().json();
    assert_eq!(empty["repo_exposure_head"], serde_json::Value::Null);
    assert_eq!(empty["mutants_head"], serde_json::Value::Null);
    assert_eq!(empty["verdict"], "no_head_recorded");
    let conflicting = CalibrationProvenance {
        repo_exposure_head: None,
        mutants_head: None,
        mutants_head_conflict: vec![
            "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21".to_string(),
            "3333333333333333333333333333333333333333".to_string(),
        ],
    };
    let value = conflicting.json();
    assert_eq!(value["verdict"], "conflicting_mutants_heads");
    assert_eq!(
        value["mutants_head_conflict"],
        serde_json::json!([
            "2bd22c0b0718157870e2e78c9a70b9da1c9c1b21",
            "3333333333333333333333333333333333333333"
        ])
    );
    assert!(
        conflicting
            .disclosure_sentence()
            .contains("conflicting repository heads")
            && conflicting
                .disclosure_sentence()
                .contains("2bd22c0b0718157870e2e78c9a70b9da1c9c1b21"),
        "the conflict sentence must name the disagreement: {}",
        conflicting.disclosure_sentence()
    );
}

/// #8750/#8753: a saved `--out` artifact must define the vocabulary it
/// uses. The how-to-read guide must be present, non-empty, and identical
/// in substance on both the md and JSON surfaces, and the md report must
/// carry the Provenance section between the preamble and the Summary.
#[test]
fn agreement_how_to_read_is_present_on_md_and_json_surfaces() -> Result<(), String> {
    let guide = agreement_how_to_read();
    assert_eq!(
        guide.len(),
        5,
        "one guide line per agreement bucket: {guide:?}"
    );
    for (bucket, text) in &guide {
        assert!(
            !text.trim().is_empty(),
            "bucket {bucket} must have a non-empty reading guide"
        );
    }

    let report = build_mutation_calibration_report(
        vec![static_seam(
            "seam-a",
            "weakly_gripped",
            "src/pricing.rs",
            42,
        )],
        vec![runtime("m1", Some("seam-a"), None, None, "missed")],
    );
    let markdown = render_mutation_calibration_md(&report);
    let provenance_at = markdown
        .find("## Provenance")
        .ok_or("md report must carry a Provenance section")?;
    let summary_at = markdown
        .find("## Summary")
        .ok_or("md report must keep its Summary section")?;
    let agreement_at = markdown
        .find("## Static/runtime agreement")
        .ok_or("md report must keep its agreement section")?;
    assert!(
        provenance_at < summary_at && summary_at < agreement_at,
        "Provenance must render after the preamble and before Summary, and Summary before the agreement table:\n{markdown}"
    );
    assert!(
        markdown.contains("How to read this table:"),
        "the agreement section must define its vocabulary:\n{markdown}"
    );
    for bucket in guide.keys() {
        assert!(
            markdown.contains(&format!("- `{bucket}`:")),
            "md must render a guide line for bucket {bucket}:\n{markdown}"
        );
    }

    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert_eq!(
        value["how_to_read"]["buckets"].as_object().map(|b| b.len()),
        Some(5),
        "JSON how_to_read.buckets must carry one guide per agreement bucket:\n{json}"
    );
    for key in ["static_gap", "runtime_gap_signal", "runtime_clean_signal"] {
        assert!(
            value["how_to_read"].get(key).is_some(),
            "JSON how_to_read must define {key}:\n{json}"
        );
    }
    for (bucket, text) in &guide {
        assert_eq!(
            value["how_to_read"]["buckets"][*bucket].as_str(),
            Some(*text),
            "JSON guide for {bucket} must match the md guide verbatim"
        );
    }
    assert_eq!(
        value["provenance"]["verdict"], "no_head_recorded",
        "a report built without artifact inputs must disclose that no head was recorded:\n{json}"
    );
    Ok(())
}

/// The md guide bullets must render in the same logical order as the
/// agreement table rows, not the BTreeMap's alphabetical key order.
#[test]
fn agreement_guide_bullets_follow_table_order() -> Result<(), String> {
    let report = build_mutation_calibration_report(
        vec![static_seam(
            "seam-a",
            "weakly_gripped",
            "src/pricing.rs",
            42,
        )],
        vec![runtime("m1", Some("seam-a"), None, None, "missed")],
    );
    let markdown = render_mutation_calibration_md(&report);
    let table_at = markdown
        .find("| Agreement bucket | Count |")
        .ok_or("agreement table must render")?;
    let mut previous = 0usize;
    for bucket in AGREEMENT_GUIDE_ORDER {
        let needle = format!("- `{bucket}`:");
        let at = markdown
            .find(&needle)
            .ok_or_else(|| format!("md must render a guide line for {bucket}"))?;
        assert!(
            at > previous,
            "guide bullet {bucket} must follow the previous bullet:\n{markdown}"
        );
        assert!(
            at < table_at,
            "guide bullet {bucket} must render before the agreement table:\n{markdown}"
        );
        previous = at;
    }
    Ok(())
}

/// #8750 review: when the only contributor to
/// `runtime_signal_without_static_gap` is an unmatched mutant, the
/// bucket contains no static verdict at all, so the guide must not call
/// it a disagreement; it must point at the `runtime_only_signal`
/// detail rows instead.
#[test]
fn agreement_guide_distinguishes_unmatched_runtime_only_signals() -> Result<(), String> {
    let report = build_mutation_calibration_report(
        vec![static_seam(
            "seam-a",
            "strongly_gripped",
            "src/pricing.rs",
            42,
        )],
        vec![runtime("m1", None, Some("src/other.rs"), Some(9), "missed")],
    );
    assert_eq!(report.agreement.runtime_signal_without_static_gap, 1);
    assert!(
        report.missed_runtime_signals[0].confidence_label == "runtime_only_signal",
        "the only row is unmatched and must keep its runtime-only label: {:?}",
        report.missed_runtime_signals
    );
    let markdown = render_mutation_calibration_md(&report);
    let guide_line = markdown
        .lines()
        .find(|line| line.starts_with("- `runtime_signal_without_static_gap`:"))
        .ok_or("missing runtime_signal_without_static_gap guide line")?;
    assert!(
        guide_line.contains("`runtime_only_signal`") && guide_line.contains("not a disagreement"),
        "the guide must separate unmatched runtime-only evidence from real disagreements: {guide_line}"
    );
    assert!(
        !guide_line.contains("the sources disagree, so these rows"),
        "the guide must not blanket-call the bucket a disagreement: {guide_line}"
    );
    assert!(
        markdown.contains("`runtime_only_signal`"),
        "the detail table must keep the runtime_only_signal distinction:\n{markdown}"
    );
    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert_eq!(
        value["how_to_read"]["buckets"]["runtime_signal_without_static_gap"]
            .as_str()
            .map(str::to_string),
        agreement_how_to_read()
            .get("runtime_signal_without_static_gap")
            .copied()
            .map(str::to_string),
        "the JSON guide must carry the same corrected text"
    );
    Ok(())
}

/// #8750 review: a static gap matched only by caught mutants lands in
/// `static_gap_without_runtime_signal`, but the runtime did exercise
/// and catch the mutant. The guide must describe the bucket as lacking
/// a runtime gap signal and must not call it unexercised.
#[test]
fn agreement_guide_does_not_call_caught_static_gaps_unexercised() -> Result<(), String> {
    let report = build_mutation_calibration_report(
        vec![static_seam(
            "seam-a",
            "weakly_gripped",
            "src/pricing.rs",
            42,
        )],
        vec![runtime("m1", Some("seam-a"), None, None, "caught")],
    );
    assert_eq!(report.agreement.static_gap_without_runtime_signal, 1);
    assert_eq!(
        report.static_only_findings[0].confidence_label,
        "contradicts_static_gap"
    );
    let markdown = render_mutation_calibration_md(&report);
    let guide_line = markdown
        .lines()
        .find(|line| line.starts_with("- `static_gap_without_runtime_signal`:"))
        .ok_or("missing static_gap_without_runtime_signal guide line")?;
    assert!(
        guide_line.contains("not that it went unexercised"),
        "the guide must stop calling the whole bucket unexercised: {guide_line}"
    );
    assert!(
        guide_line.contains("`contradicts_static_gap`"),
        "the guide must point caught rows at the contradicts_static_gap label: {guide_line}"
    );
    assert!(
        !guide_line.contains("unexercised by this import, not contradicted"),
        "the old over-claim must be gone: {guide_line}"
    );
    assert!(
        markdown.contains("`contradicts_static_gap`"),
        "the detail table must keep the contradicts_static_gap distinction:\n{markdown}"
    );
    Ok(())
}

#[test]
fn empty_import_markdown_does_not_claim_all_mutants_matched() {
    let report = build_mutation_calibration_report(
        vec![static_seam(
            "seam-a",
            "weakly_gripped",
            "src/pricing.rs",
            42,
        )],
        Vec::new(),
    );
    assert_eq!(report.mutants_total, 0);
    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains("No runtime mutants were imported."),
        "zero-denominator unmatched section must say nothing was imported:\n{markdown}"
    );
    assert!(
        !markdown.contains("All imported runtime mutants matched a static seam"),
        "vacuous all-matched wording must not render when nothing was imported:\n{markdown}"
    );
    assert!(
        !markdown
            .contains("Every static seam matched at least one runtime mutant in the imported data"),
        "vacuous every-seam-matched wording must not render when nothing was imported:\n{markdown}"
    );

    let empty_both =
        render_mutation_calibration_md(&build_mutation_calibration_report(Vec::new(), Vec::new()));
    assert!(
        empty_both.contains("No runtime mutants were imported."),
        "zero seams and zero mutants must not claim every seam matched:\n{empty_both}"
    );
    assert!(
        !empty_both
            .contains("Every static seam matched at least one runtime mutant in the imported data"),
        "vacuous every-seam-matched wording must not render with no import:\n{empty_both}"
    );
}

#[test]
fn matched_import_still_may_say_all_imported_mutants_matched() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &repo_json_for("seam-a", "strongly_gripped", "src/pricing.rs", 42),
        r#"[{"id":"m1","seam_id":"seam-a","outcome":"caught","operator":"replace"}]"#,
    )?;
    assert_eq!(report.mutants_total, 1);
    assert!(report.unmatched_mutants.is_empty());
    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains("All imported runtime mutants matched a static seam."),
        "a nonempty import that all joined may keep the all-matched wording:\n{markdown}"
    );
    Ok(())
}

#[test]
fn mutation_calibration_summarizes_static_runtime_agreement() -> Result<(), String> {
    let static_seams = vec![
        static_seam("gap-runtime", "weakly_gripped", "src/pricing.rs", 10),
        static_seam("gap-clean", "weakly_gripped", "src/pricing.rs", 20),
        static_seam("clean-clean", "strongly_gripped", "src/pricing.rs", 30),
        static_seam("clean-gap", "strongly_gripped", "src/pricing.rs", 40),
        static_seam("gap-none", "ungripped", "src/pricing.rs", 50),
    ];
    let runtime_mutants = vec![
        runtime("m1", Some("gap-runtime"), None, None, "missed"),
        runtime("m2", Some("gap-clean"), None, None, "caught"),
        runtime("m3", Some("clean-clean"), None, None, "caught"),
        runtime("m4", Some("clean-gap"), None, None, "missed"),
        runtime("m5", None, Some("src/other.rs"), Some(99), "missed"),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);
    assert_eq!(report.agreement.static_gap_and_runtime_signal, 1);
    assert_eq!(report.agreement.static_gap_without_runtime_signal, 2);
    assert_eq!(report.agreement.static_clean_and_runtime_clean, 1);
    assert_eq!(report.agreement.runtime_signal_without_static_gap, 2);
    assert_eq!(report.missed_runtime_signals.len(), 2);
    assert_eq!(report.static_only_findings.len(), 2);

    let json = render_mutation_calibration_json(&report)?;
    assert!(json.contains(r#""schema_version": "0.3""#));
    assert!(json.contains(r#""static_gap_and_runtime_signal": 1"#));
    assert!(json.contains(r#""confidence_label": "supports_static_gap""#));
    assert!(json.contains(r#""confidence_label": "contradicts_static_gap""#));
    assert!(json.contains(r#""confidence_label": "supports_static_clean""#));
    assert!(json.contains(r#""confidence_label": "contradicts_static_clean""#));
    assert!(json.contains(r#""confidence_label": "runtime_only_signal""#));
    assert!(json.contains(r#""confidence_label": "no_runtime_data""#));

    let markdown = render_mutation_calibration_md(&report);
    assert!(markdown.contains("# ripr mutation calibration report"));
    assert!(markdown.contains("| static_gap_and_runtime_signal | 1 |"));
    assert!(markdown.contains("Confidence label"));
    assert!(markdown.contains("Runtime signals without static gaps"));
    assert!(markdown.contains("Static gaps without runtime signals"));
    assert!(
        !markdown.contains("Sample only; showing"),
        "tables under the sample limit must not claim sampling:\n{markdown}"
    );
    Ok(())
}

/// #7742: the agreement table mixes per-seam and per-record populations,
/// so its counts cannot be reconciled against `matched_total` without a
/// stated denominator. The precision notes must name each bucket's
/// counting unit and, when unmatched gap-signal records contribute, say
/// how many — those records are also counted in
/// `unmatched_mutants_total`.
#[test]
fn agreement_buckets_disclose_counting_units_and_unmatched_overlap() -> Result<(), String> {
    let static_seams = vec![
        static_seam("gap-runtime", "weakly_gripped", "src/pricing.rs", 10),
        static_seam("gap-clean", "weakly_gripped", "src/pricing.rs", 20),
        static_seam("clean-clean", "strongly_gripped", "src/pricing.rs", 30),
        static_seam("clean-gap", "strongly_gripped", "src/pricing.rs", 40),
        static_seam("gap-none", "ungripped", "src/pricing.rs", 50),
    ];
    let runtime_mutants = vec![
        runtime("m1", Some("gap-runtime"), None, None, "missed"),
        runtime("m2", Some("gap-clean"), None, None, "caught"),
        runtime("m3", Some("clean-clean"), None, None, "caught"),
        runtime("m4", Some("clean-gap"), None, None, "missed"),
        runtime("m5", None, Some("src/other.rs"), Some(99), "missed"),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);
    assert_eq!(report.agreement.runtime_signal_without_static_gap, 2);
    assert_eq!(report.unmatched_mutants.len(), 1);

    let markdown = render_mutation_calibration_md(&report);
    assert!(
        markdown.contains(
            "`static_gap_and_runtime_signal`, `static_gap_without_runtime_signal`, `static_clean_and_runtime_clean`, and `runtime_inconclusive` count static seams"
        ),
        "the agreement table must state its per-seam counting units:\n{markdown}"
    );
    assert!(
        markdown.contains("`runtime_signal_without_static_gap` counts runtime gap-signal records"),
        "the agreement table must state its per-record counting unit:\n{markdown}"
    );
    assert!(
        markdown.contains(
            "`runtime_signal_without_static_gap` includes 1 unmatched gap-signal record also counted in `unmatched_mutants_total`"
        ),
        "the reconciliation line must name the one unmatched overlap record:\n{markdown}"
    );

    let json = render_mutation_calibration_json(&report)?;
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("mutation calibration JSON should parse: {err}"))?;
    let notes = value["precision_notes"]
        .as_array()
        .ok_or("precision_notes must remain an array")?;
    assert!(
        notes.iter().any(|note| {
            note.as_str().is_some_and(|text| {
                text.contains("count static seams")
                    && text.contains("counts runtime gap-signal records")
            })
        }),
        "JSON precision_notes must carry the same counting-unit caveat: {notes:?}"
    );
    assert!(
        notes.iter().any(|note| {
            note.as_str()
                .is_some_and(|text| text.contains("includes 1 unmatched gap-signal record"))
        }),
        "JSON precision_notes must carry the same reconciliation line: {notes:?}"
    );

    let clean = build_mutation_calibration_report(
        vec![static_seam(
            "clean-clean",
            "strongly_gripped",
            "src/a.rs",
            1,
        )],
        vec![runtime("m1", Some("clean-clean"), None, None, "caught")],
    );
    let clean_markdown = render_mutation_calibration_md(&clean);
    assert!(
        clean_markdown.contains("count static seams"),
        "the counting-unit caveat applies to every import:\n{clean_markdown}"
    );
    assert!(
        !clean_markdown.contains("unmatched gap-signal record"),
        "no unmatched records means no reconciliation line:\n{clean_markdown}"
    );
    Ok(())
}

#[test]
fn agreement_tables_disclose_sampling_when_truncated() -> Result<(), String> {
    let over_limit = AGREEMENT_SAMPLE_LIMIT + 1;
    let static_seams = (0..over_limit)
        .map(|i| static_seam(&format!("gap-{i}"), "ungripped", "src/gap.rs", i + 1))
        .collect();
    let runtime_mutants = (0..over_limit)
        .map(|i| {
            runtime(
                &format!("m{i}"),
                None,
                Some("src/other.rs"),
                Some(i + 1),
                "missed",
            )
        })
        .collect();

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);
    assert_eq!(
        report.agreement.runtime_signal_without_static_gap,
        over_limit
    );
    assert_eq!(
        report.agreement.static_gap_without_runtime_signal,
        over_limit
    );
    assert_eq!(report.missed_runtime_signals.len(), AGREEMENT_SAMPLE_LIMIT);
    assert_eq!(report.static_only_findings.len(), AGREEMENT_SAMPLE_LIMIT);
    assert_eq!(report.missed_runtime_signals_total, over_limit);
    assert_eq!(report.static_only_findings_total, over_limit);

    let markdown = render_mutation_calibration_md(&report);
    let expected = format!(
        "Sample only; showing {} of {over_limit}.",
        AGREEMENT_SAMPLE_LIMIT
    );
    let sample_notes = markdown.matches(&expected).count();
    assert_eq!(
        sample_notes, 2,
        "both truncated agreement tables must disclose the pre-truncation count:\n{markdown}"
    );
    assert_eq!(
        markdown_table_data_rows(&markdown, "### Runtime signals without static gaps").len(),
        AGREEMENT_SAMPLE_LIMIT
    );
    assert_eq!(
        markdown_table_data_rows(&markdown, "### Static gaps without runtime signals").len(),
        AGREEMENT_SAMPLE_LIMIT
    );

    let json = render_mutation_calibration_json(&report)?;
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("failed to parse calibration JSON: {err}"))?;
    assert_eq!(
        value["missed_runtime_signals"].as_array().map(Vec::len),
        Some(AGREEMENT_SAMPLE_LIMIT)
    );
    assert_eq!(
        value["static_only_findings"].as_array().map(Vec::len),
        Some(AGREEMENT_SAMPLE_LIMIT)
    );
    assert!(
        value.get("missed_runtime_signals_total").is_none()
            && value.get("static_only_findings_total").is_none()
            && value["metrics"]
                .get("missed_runtime_signals_total")
                .is_none()
            && value["metrics"].get("static_only_findings_total").is_none(),
        "sampling totals must stay markdown-side without new JSON fields:\n{json}"
    );
    Ok(())
}

#[test]
fn mutation_calibration_joins_by_seam_id_then_file_line_and_keeps_ambiguous() {
    let static_seams = vec![
        static_seam("id-match", "weakly_gripped", "src/pricing.rs", 10),
        static_seam("line-a", "weakly_gripped", "src/pricing.rs", 20),
        static_seam("line-b", "ungripped", "src/pricing.rs", 30),
        static_seam("ambiguous-a", "ungripped", "src/ambiguous.rs", 40),
        static_seam("ambiguous-b", "ungripped", "src/ambiguous.rs", 40),
    ];
    let runtime_mutants = vec![
        runtime("m-id", Some("id-match"), None, None, "missed"),
        runtime("m-line", None, Some("src/pricing.rs"), Some(20), "missed"),
        runtime(
            "m-ambiguous",
            None,
            Some("src/ambiguous.rs"),
            Some(40),
            "missed",
        ),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);
    assert_eq!(report.matched.len(), 2);
    assert_eq!(report.matched[0].join_method, "seam_id");
    assert_eq!(report.matched[1].join_method, "file_line");
    assert_eq!(report.ambiguous_file_line.len(), 1);
    assert_eq!(report.ambiguous_file_line[0].candidates.len(), 2);
    assert!(report.unmatched_mutants.is_empty());
}

#[test]
fn mutation_calibration_parses_repo_exposure_and_cargo_mutants_json() -> Result<(), String> {
    let repo = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": ".\\src\\pricing.rs",
      "line": "42",
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": [50, true],
      "missing_discriminators": [
        {"value": "threshold equality", "reason": "not observed"}
      ]
    }
  ]
}"#;
    let mutants = r#"{
  "outcomes": [
    {
      "id": "m1",
      "mutant": {
        "seam_id": "seam-a",
        "operator": "replace >= with >"
      },
      "outcome": "missed"
    }
  ]
}"#;

    let report = mutation_calibration_report_from_json(repo, mutants)?;
    assert_eq!(report.static_seams_total, 1);
    assert_eq!(report.mutants_total, 1);
    assert_eq!(report.matched.len(), 1);
    assert_eq!(report.matched[0].seam.file, "src/pricing.rs");
    assert_eq!(
        report.matched[0].mutation.mutation_operator,
        "replace >= with >"
    );
    Ok(())
}

#[test]
fn mutation_calibration_parses_nested_runtime_locations_and_aliases() -> Result<(), String> {
    let repo = r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-nested",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "smoke", "oracle_strength": "smoke"}
      ],
      "observed_values": [],
      "missing_discriminators": [
        "scalar discriminator",
        {"value": "boundary value"}
      ]
    },
    {
      "seam_id": "seam-location",
      "kind": "predicate_boundary",
      "file": "src/location.rs",
      "line": 17,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "none", "oracle_strength": "none"}
      ],
      "observed_values": [],
      "missing_discriminators": []
    },
    {
      "seam_id": "seam-span",
      "kind": "predicate_boundary",
      "file": "src/span.rs",
      "line": 18,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "unknown", "oracle_strength": "custom"}
      ],
      "observed_values": [],
      "missing_discriminators": []
    }
  ]
}"#;
    let mutants = r#"[
  true,
  {
    "mutation": {
      "seamId": "seam-nested",
      "path": "./src/pricing.rs",
      "startLine": "42",
      "replacement": "replace >= with >"
    },
    "status": "missed"
  },
  {
    "location": {
      "file_name": "src/location.rs",
      "line_start": "17"
    },
    "mutator": "replace location",
    "result": "caught"
  },
  {
    "span": {
      "file_name": "src/span.rs",
      "start": {
        "line": "18"
      }
    },
    "operator": "replace span",
    "state": "not caught"
  }
]"#;

    let report = mutation_calibration_report_from_json(repo, mutants)?;
    assert_eq!(report.mutants_total, 3);
    assert_eq!(report.matched.len(), 3);
    assert!(
        report
            .matched
            .iter()
            .any(|record| record.join_method == "file_line"
                && record.seam.seam_id == "seam-location")
    );
    assert!(
        report
            .matched
            .iter()
            .any(|record| record.mutation.mutation_operator == "replace >= with >")
    );
    assert!(
        report
            .matched
            .iter()
            .any(|record| record.mutation.runtime_outcome == "not caught")
    );

    let json = render_mutation_calibration_json(&report)?;
    assert!(json.contains("scalar discriminator"));
    assert!(json.contains("boundary value"));
    assert!(json.contains("not_caught"));
    Ok(())
}

#[test]
fn mutation_calibration_parses_optional_static_spans() -> Result<(), String> {
    let repo = r#"{
  "schema_version": "0.4",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-spanned",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "column": 8,
      "end_line": 42,
      "end_column": 36,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "observed_values": [],
      "missing_discriminators": []
    },
    {
      "seam_id": "seam-lines-only",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 50,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "observed_values": [],
      "missing_discriminators": []
    }
  ]
}"#;
    let records = parse_repo_exposure_static_seams(repo)?;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].column, Some(8));
    assert_eq!(records[0].end_line, Some(42));
    assert_eq!(records[0].end_column, Some(36));
    assert_eq!(records[1].column, None);
    assert_eq!(records[1].end_line, None);
    assert_eq!(records[1].end_column, None);
    Ok(())
}

#[test]
fn mutation_calibration_renders_empty_ambiguous_unmatched_and_inconclusive() -> Result<(), String> {
    let empty_report = build_mutation_calibration_report(Vec::new(), Vec::new());
    let empty_markdown = render_mutation_calibration_md(&empty_report);
    assert!(empty_markdown.contains("| none | 0 |"));
    assert!(empty_markdown.contains("No runtime mutants were imported."));
    assert!(!empty_markdown.contains("No runtime mutants matched static seams."));
    assert!(!empty_markdown.contains("All imported runtime mutants matched a static seam"));
    assert!(
        !empty_markdown
            .contains("Every static seam matched at least one runtime mutant in the imported data")
    );

    let static_seams = vec![
        static_seam("ambiguous-a", "ungripped", "src/ambiguous.rs", 40),
        static_seam("ambiguous-b", "ungripped", "src/ambiguous.rs", 40),
        static_seam("inconclusive", "weakly_gripped", "src/inconclusive.rs", 50),
    ];
    let runtime_mutants = vec![
        runtime(
            "m-ambiguous",
            None,
            Some("src/ambiguous.rs"),
            Some(40),
            "missed",
        ),
        runtime(
            "m-inconclusive",
            Some("inconclusive"),
            None,
            None,
            "skipped",
        ),
        MutationOutcomeRecord {
            mutant_id: Some("m-line-only".to_string()),
            seam_id: None,
            file: None,
            line: Some(77),
            span: None,
            span_conflict: false,
            mutation_operator: "replace line".to_string(),
            runtime_outcome: "missed".to_string(),
            duration: None,
            test_command: Some("cargo test targeted".to_string()),
        },
        MutationOutcomeRecord {
            mutant_id: Some("m-unknown".to_string()),
            seam_id: None,
            file: None,
            line: None,
            span: None,
            span_conflict: false,
            mutation_operator: "replace unknown".to_string(),
            runtime_outcome: "missed".to_string(),
            duration: None,
            test_command: None,
        },
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);
    assert_eq!(report.matched.len(), 1);
    assert_eq!(report.ambiguous_file_line.len(), 1);
    assert_eq!(report.unmatched_mutants.len(), 2);
    assert_eq!(report.agreement.runtime_inconclusive, 2);
    assert!(
        report
            .static_only_findings
            .iter()
            .any(|record| record.reason
                == "static gap seam matched only runtime-inconclusive labels")
    );

    let markdown = render_mutation_calibration_md(&report);
    assert!(markdown.contains("| `m-ambiguous` | src/ambiguous.rs:40 | missed |"));
    assert!(
        markdown
            .contains("| line 77 | replace line | missed | `no_location` | cargo test targeted |")
    );
    assert!(markdown.contains("| unknown | replace unknown | missed | `no_location` | unknown |"));

    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("mutation calibration JSON should parse: {err}"))?;
    assert_eq!(
        value["ambiguous_file_line_matches"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        value["ambiguous_file_line_matches"][0]["confidence_label"],
        "ambiguous_runtime_join"
    );
    assert_eq!(
        value["static_only_findings"][0]["confidence_label"],
        "no_runtime_data"
    );
    assert_eq!(value["unmatched_mutants"].as_array().map(Vec::len), Some(2));
    Ok(())
}

#[test]
fn mutation_calibration_merges_mutants_and_outcomes_by_id() -> Result<(), String> {
    let repo = repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42);
    let mutants = r#"[
  {"mutants": [{"id": "m1", "file": "src/pricing.rs", "line": 42, "operator": "replace"}]},
  {"outcomes": [{"id": "m1", "outcome": "caught", "duration_ms": 10}]}
]"#;

    let report = mutation_calibration_report_from_json(&repo, mutants)?;
    assert_eq!(report.matched.len(), 1);
    assert_eq!(report.matched[0].mutation.runtime_outcome, "caught");
    assert_eq!(report.matched[0].mutation.duration.as_deref(), Some("10"));
    Ok(())
}

#[test]
fn mutation_calibration_reports_are_advisory_and_structured() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42),
        r#"[{"id":"m1","seam_id":"seam-a","outcome":"missed","operator":"replace"}]"#,
    )?;
    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("mutation calibration JSON should parse: {err}"))?;
    assert_eq!(value["status"], "advisory");
    assert_eq!(value["metrics"]["matched_total"], 1);
    assert_eq!(
        value["agreement"]["static_gap_and_runtime_signal"],
        Value::from(1)
    );

    let markdown = render_mutation_calibration_md(&report);
    assert!(markdown.contains("Status: advisory"));
    assert!(markdown.contains("Runtime Outcome Counts"));
    assert!(
        !markdown.contains("this import has no observed runtime outcomes"),
        "an outcomes import must not claim the mutants.json-only denominator:\n{markdown}"
    );
    Ok(())
}

/// #7451: a mutants.json-only import still joins candidates and counts
/// them in matched_total. The Summary must say those rows carry no
/// runtime observation. Changing matched_total's meaning is a different
/// claim (schema / OUTPUT_SCHEMA).
#[test]
fn mutants_json_only_import_discloses_unexecuted_matched_total() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42),
        r#"{"mutants":[{"id":"m1","seam_id":"seam-a","operator":"replace"}]}"#,
    )?;
    assert_eq!(report.matched.len(), 1);
    assert_eq!(report.matched[0].mutation.runtime_outcome, "unknown");
    assert_eq!(
        confidence_label_for_match(&report.matched[0]),
        "no_runtime_data"
    );

    let markdown = render_mutation_calibration_md(&report);
    let after_summary = markdown
        .split("## Summary")
        .nth(1)
        .and_then(|rest| rest.split("## Static/runtime agreement").next())
        .ok_or("markdown must keep Summary before agreement")?;
    assert!(
        after_summary.contains("| matched_total | 1 |"),
        "matched_total still counts the joined candidate:\n{after_summary}"
    );
    assert!(
        after_summary.contains("this import has no observed runtime outcomes")
            && after_summary.contains("`matched_total` counts joined candidate mutants")
            && after_summary.contains("`unknown` / `no_runtime_data`"),
        "the default Markdown Summary must disclose the unexecuted denominator:\n{after_summary}"
    );

    let json = render_mutation_calibration_json(&report)?;
    let value: Value = serde_json::from_str(&json)
        .map_err(|err| format!("mutation calibration JSON should parse: {err}"))?;
    assert_eq!(value["metrics"]["matched_total"], 1);
    assert_eq!(value["metrics"]["runtime_outcome_counts"]["unknown"], 1);
    let notes = value["precision_notes"]
        .as_array()
        .ok_or("precision_notes must remain an array")?;
    assert!(
        notes.iter().any(|note| {
            note.as_str()
                .is_some_and(|text| text.contains("this import has no observed runtime outcomes"))
        }),
        "JSON precision_notes must carry the same denominator caveat: {notes:?}"
    );
    Ok(())
}

/// A mixed import (some observed outcomes, some not) must not use the
/// all-unknown wording, and must still name how many matched_total rows
/// lack a runtime observation. Unmatched unknown rows are not in
/// matched_total and must not inflate that count.
#[test]
fn mixed_import_names_how_many_matched_rows_lack_outcomes() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42),
        r#"[
  {"id":"m-observed","seam_id":"seam-a","outcome":"caught","operator":"replace"},
  {"id":"m-candidate","seam_id":"seam-a","operator":"replace"},
  {"id":"m-unmatched","file":"src/other.rs","line":9,"operator":"replace"}
]"#,
    )?;
    assert_eq!(report.matched.len(), 2);
    assert_eq!(report.unmatched_mutants.len(), 1);
    assert_eq!(report.mutants_total, 3);
    assert_eq!(unobserved_imported_runtime_outcome_total(&report), 2);
    assert_eq!(unobserved_matched_runtime_outcome_total(&report), 1);

    let markdown = render_mutation_calibration_md(&report);
    let after_summary = markdown
        .split("## Summary")
        .nth(1)
        .and_then(|rest| rest.split("## Static/runtime agreement").next())
        .ok_or("markdown must keep Summary before agreement")?;
    assert!(
        after_summary.contains("| matched_total | 2 |"),
        "matched_total counts both joined rows:\n{after_summary}"
    );
    assert!(
        after_summary.contains(
            "`matched_total` includes 1 joined candidate with no observed runtime outcome"
        ),
        "the mixed note must count only unobserved matched rows, not the unmatched unknown:\n{after_summary}"
    );
    assert!(
        !after_summary.contains("this import has no observed runtime outcomes"),
        "a mixed import is not mutants.json-only:\n{after_summary}"
    );
    Ok(())
}

/// An unmatched unknown row is not in matched_total. A joined observed
/// row plus an unmatched candidate must not claim matched_total includes
/// an unexecuted candidate.
#[test]
fn unmatched_unknown_does_not_claim_matched_total_includes_it() -> Result<(), String> {
    let report = mutation_calibration_report_from_json(
        &repo_json_for("seam-a", "weakly_gripped", "src/pricing.rs", 42),
        r#"[
  {"id":"m-observed","seam_id":"seam-a","outcome":"caught","operator":"replace"},
  {"id":"m-unmatched","file":"src/other.rs","line":9,"operator":"replace"}
]"#,
    )?;
    assert_eq!(report.matched.len(), 1);
    assert_eq!(unobserved_matched_runtime_outcome_total(&report), 0);
    assert_eq!(unobserved_imported_runtime_outcome_total(&report), 1);

    let markdown = render_mutation_calibration_md(&report);
    let after_summary = markdown
        .split("## Summary")
        .nth(1)
        .and_then(|rest| rest.split("## Static/runtime agreement").next())
        .ok_or("markdown must keep Summary before agreement")?;
    assert!(
        !after_summary.contains("`matched_total` includes")
            && !after_summary.contains("this import has no observed runtime outcomes"),
        "unmatched unknown rows must not be described as part of matched_total:\n{after_summary}"
    );
    Ok(())
}

fn repo_json_for(id: &str, grip_class: &str, file: &str, line: usize) -> String {
    format!(
        r#"{{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {{
      "seam_id": "{id}",
      "kind": "predicate_boundary",
      "file": "{file}",
      "line": {line},
      "grip_class": "{grip_class}",
      "related_tests": [],
      "observed_values": [],
      "missing_discriminators": []
    }}
  ]
}}"#
    )
}

fn joins(report: &MutationCalibrationReport) -> Vec<(&str, &str, &'static str)> {
    report
        .matched
        .iter()
        .map(|record| {
            (
                record.mutation.mutant_id.as_deref().unwrap_or(""),
                record.seam.seam_id.as_str(),
                record.join_method,
            )
        })
        .collect()
}

fn tied(records: &[AmbiguousMutationCalibrationMatch]) -> Vec<(&str, Vec<&str>)> {
    records
        .iter()
        .map(|record| {
            (
                record.mutation.mutant_id.as_deref().unwrap_or(""),
                record
                    .candidates
                    .iter()
                    .map(|seam| seam.seam_id.as_str())
                    .collect(),
            )
        })
        .collect()
}

fn unmatched(report: &MutationCalibrationReport) -> Vec<(&str, &'static str)> {
    report
        .unmatched_mutants
        .iter()
        .map(|record| {
            (
                record.mutation.mutant_id.as_deref().unwrap_or(""),
                record.reason,
            )
        })
        .collect()
}

/// The #5336 wrong pairing: semver `display.rs:20` holds a call seam
/// `digits(self.minor)` and an arithmetic `+` on the same line. The `+`
/// mutant falls outside the call span, so it is unmatched with
/// `no_containing_seam` instead of rescued by the shared line; a mutant
/// inside the call joins it by containment.
#[test]
fn span_join_refuses_a_same_line_seam_that_does_not_contain_the_mutant() {
    let static_seams = vec![spanned_seam("call", "src/display.rs", (20, 9), (20, 27))];
    let runtime_mutants = vec![
        spanned_runtime("m-plus", "src/display.rs", (20, 30), (20, 31)),
        spanned_runtime("m-inside", "src/display.rs", (20, 15), (20, 16)),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);

    assert_eq!(
        joins(&report),
        vec![("m-inside", "call", "span_containment")]
    );
    assert_eq!(
        unmatched(&report),
        vec![("m-plus", UNMATCHED_NO_CONTAINING_SEAM)]
    );
    assert!(report.ambiguous_file_line.is_empty());
    assert!(report.ambiguous_span_overlap.is_empty());
}

/// atuin `context.rs:40` shape: a predicate seam nested inside a return
/// seam on one line. File/line alone is ambiguous; containment picks the
/// innermost seam, and a mutant only the outer seam contains joins it.
#[test]
fn span_join_scores_multi_seam_lines_on_the_innermost_containing_seam() {
    let static_seams = vec![
        spanned_seam("return", "src/context.rs", (40, 5), (40, 40)),
        spanned_seam("predicate", "src/context.rs", (40, 12), (40, 25)),
    ];
    let runtime_mutants = vec![
        spanned_runtime("m-predicate", "src/context.rs", (40, 18), (40, 20)),
        spanned_runtime("m-return", "src/context.rs", (40, 30), (40, 31)),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);

    assert!(report.ambiguous_file_line.is_empty(), "{report:?}");
    assert!(report.ambiguous_span_overlap.is_empty(), "{report:?}");
    assert_eq!(
        joins(&report),
        vec![
            ("m-predicate", "predicate", "span_containment"),
            ("m-return", "return", "span_containment"),
        ]
    );
}

/// Equal and crossing innermost spans are true overlaps: reported with
/// every candidate in geometric order, never broken by snapshot order,
/// length or ID. A mutant on a later line of a multi-line seam joins it.
#[test]
fn span_join_reports_equal_and_crossing_overlaps_and_multiline_containment() {
    let seams = || {
        vec![
            spanned_seam("twin-b", "src/lib.rs", (5, 5), (5, 20)),
            spanned_seam("twin-a", "src/lib.rs", (5, 5), (5, 20)),
            spanned_seam("cross-right", "src/lib.rs", (7, 10), (7, 30)),
            spanned_seam("cross-left", "src/lib.rs", (7, 1), (7, 20)),
            spanned_seam("multi", "src/lib.rs", (8, 9), (10, 6)),
        ]
    };
    let mutants = || {
        vec![
            spanned_runtime("m-tie", "src/lib.rs", (5, 10), (5, 11)),
            spanned_runtime("m-cross", "src/lib.rs", (7, 12), (7, 14)),
            spanned_runtime("m-multi", "src/lib.rs", (9, 3), (9, 5)),
        ]
    };

    let report = build_mutation_calibration_report(seams(), mutants());
    let mut reversed_seams = seams();
    reversed_seams.reverse();
    let reversed = build_mutation_calibration_report(reversed_seams, mutants());

    assert_eq!(
        joins(&report),
        vec![("m-multi", "multi", "span_containment")]
    );
    assert_eq!(
        tied(&report.ambiguous_span_overlap),
        vec![
            ("m-tie", vec!["twin-a", "twin-b"]),
            ("m-cross", vec!["cross-left", "cross-right"]),
        ]
    );
    assert_eq!(
        tied(&reversed.ambiguous_span_overlap),
        tied(&report.ambiguous_span_overlap),
        "candidate order does not follow snapshot order"
    );
    assert!(report.ambiguous_file_line.is_empty());
}

/// Legacy span-less arm seams cannot block a unique containment match;
/// they join only as the line fallback when no span contains the mutant.
/// A runtime record without a complete span keeps the line join over
/// every seam on its line, and an explicit seam_id beats geometry.
#[test]
fn span_join_ranks_containment_over_line_fallback_and_seam_id_over_both() {
    let mut arm = static_seam("arm", "ungripped", "src/lib.rs", 3);
    arm.seam_kind = "match_arm".to_string();
    let mut lone_arm = static_seam("lone-arm", "ungripped", "src/lib.rs", 12);
    lone_arm.seam_kind = "match_arm".to_string();
    let static_seams = vec![
        spanned_seam("call", "src/lib.rs", (2, 5), (5, 7)),
        arm,
        lone_arm,
        spanned_seam("pred", "src/lib.rs", (20, 5), (20, 15)),
        spanned_seam("ret", "src/lib.rs", (20, 5), (20, 30)),
    ];
    let mut no_span = runtime("m-no-span", None, Some("src/lib.rs"), Some(20), "missed");
    no_span.span = None;
    let mut by_id = spanned_runtime("m-by-id", "src/lib.rs", (20, 7), (20, 8));
    by_id.seam_id = Some("ret".to_string());
    let runtime_mutants = vec![
        spanned_runtime("m-arm", "src/lib.rs", (3, 9), (3, 20)),
        spanned_runtime("m-lone-arm", "src/lib.rs", (12, 14), (12, 20)),
        no_span,
        by_id,
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);

    assert_eq!(
        joins(&report),
        vec![
            ("m-arm", "call", "span_containment"),
            ("m-lone-arm", "lone-arm", "file_line"),
            ("m-by-id", "ret", "seam_id"),
        ]
    );
    assert_eq!(
        tied(&report.ambiguous_file_line),
        vec![("m-no-span", vec!["pred", "ret"])]
    );
    assert!(report.ambiguous_span_overlap.is_empty());
}

/// A complete span fills a span-less duplicate; two different complete
/// spans for one mutant drop to line-only evidence and say so.
#[test]
fn merging_runtime_records_keeps_complete_spans_and_refuses_conflicts() -> Result<(), String> {
    let spanned = spanned_runtime("m1", "src/lib.rs", (4, 9), (4, 10));
    let mut bare = spanned.clone();
    bare.span = None;
    let mut other = spanned.clone();
    other.span = Some(RuntimeSpan {
        start: (4, 12),
        end: (4, 13),
    });

    let filled = merge_mutation_outcome_records(vec![bare.clone(), spanned.clone()]);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].span, spanned.span);
    assert!(!filled[0].span_conflict);

    let conflicting = merge_mutation_outcome_records(vec![spanned, other, bare]);
    assert_eq!(conflicting.len(), 1);
    assert_eq!(conflicting[0].span, None);
    assert!(conflicting[0].span_conflict);
    let json = mutation_outcome_json(&conflicting[0]);
    assert_eq!(json["span_status"], "conflicting_runtime_location");
    assert!(json.get("column").is_none());
    Ok(())
}

/// Conflicting or disagreeing duplicates fail closed: no span, and no
/// location join. A record with a file but no line has no location.
#[test]
fn untrusted_runtime_locations_stay_unmatched() {
    let spanned = spanned_runtime("m-conflict", "src/lib.rs", (4, 9), (4, 10));
    let mut moved = spanned.clone();
    moved.line = Some(5);
    moved.span = None;
    let merged = merge_mutation_outcome_records(vec![spanned, moved]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].span, None);
    assert!(merged[0].span_conflict, "a disagreeing line is a conflict");
    let in_a = spanned_runtime("m-file", "src/a.rs", (4, 9), (4, 10));
    let in_b = spanned_runtime("m-file", "src/b.rs", (4, 9), (4, 10));
    let files = merge_mutation_outcome_records(vec![in_a, in_b]);
    assert!(files[0].span_conflict, "a disagreeing file is a conflict");

    let mut no_line = runtime("m-no-line", None, Some("src/lib.rs"), None, "missed");
    no_line.span = None;
    let mut runtime_mutants = merged;
    runtime_mutants.push(no_line);
    let static_seams = vec![
        static_seam("line-only", "ungripped", "src/lib.rs", 4),
        spanned_seam("spanned", "src/lib.rs", (4, 1), (4, 20)),
    ];

    let report = build_mutation_calibration_report(static_seams, runtime_mutants);

    assert!(report.matched.is_empty(), "{report:?}");
    assert_eq!(
        unmatched(&report),
        vec![
            ("m-conflict", UNMATCHED_CONFLICTING_LOCATION),
            ("m-no-line", UNMATCHED_NO_LOCATION),
        ]
    );
}

/// Records without a mutant ID that differ only by span come out in the
/// same order whatever the input order.
#[test]
fn id_less_runtime_records_sort_independently_of_input_order() -> Result<(), String> {
    let first = r#"{"file": "src/a.rs", "span": {"start": {"line": 5, "column": 2}, "end": {"line": 5, "column": 3}}, "replacement": "-", "outcome": "missed"}"#;
    let second = r#"{"file": "src/a.rs", "span": {"start": {"line": 5, "column": 12}, "end": {"line": 5, "column": 13}}, "replacement": "-", "outcome": "missed"}"#;
    let exposure = r#"{"seams": [
  {"seam_id": "a", "kind": "predicate_boundary", "file": "src/a.rs", "line": 5, "column": 1, "end_line": 5, "end_column": 10, "grip_class": "ungripped"},
  {"seam_id": "b", "kind": "predicate_boundary", "file": "src/a.rs", "line": 5, "column": 10, "end_line": 5, "end_column": 20, "grip_class": "ungripped"}
]}"#;
    let order = |mutants: String| -> Result<Vec<String>, String> {
        let report = mutation_calibration_report_from_json(exposure, &mutants)?;
        Ok(report
            .matched
            .iter()
            .map(|record| record.seam.seam_id.clone())
            .collect())
    };

    let forward = order(format!("[{first}, {second}]"))?;
    let reverse = order(format!("[{second}, {first}]"))?;

    assert_eq!(forward, vec!["a", "b"]);
    assert_eq!(reverse, forward);
    Ok(())
}

#[test]
fn span_join_reads_cargo_mutants_columns_end_to_end() -> Result<(), String> {
    let exposure = r#"{"seams": [
  {"seam_id": "ret", "kind": "return_value", "file": "src/lib.rs", "line": 3, "column": 5, "end_line": 3, "end_column": 14, "grip_class": "strongly_gripped"},
  {"seam_id": "cmp", "kind": "predicate_boundary", "file": "src/lib.rs", "line": 3, "column": 5, "end_line": 3, "end_column": 10, "grip_class": "ungripped"},
  {"seam_id": "call", "kind": "call_presence", "file": "src/lib.rs", "line": 6, "column": 5, "end_line": 6, "end_column": 12, "grip_class": "ungripped"}
]}"#;
    let mutants = r#"[{
  "name": "src/lib.rs:3:7: replace > with >= in f",
  "file": "src/lib.rs",
  "span": {"start": {"line": 3, "column": 7}, "end": {"line": 3, "column": 8}},
  "replacement": ">=",
  "genre": "BinaryOperator",
  "summary": "MissedMutant"
}, {
  "name": "src/lib.rs:6:14: replace + with - in f",
  "file": "src/lib.rs",
  "span": {"start": {"line": 6, "column": 14}, "end": {"line": 6, "column": 15}},
  "replacement": "-",
  "genre": "BinaryOperator",
  "summary": "MissedMutant"
}]"#;

    let report = mutation_calibration_report_from_json(exposure, mutants)?;

    assert_eq!(report.matched.len(), 1, "{report:?}");
    assert_eq!(report.matched[0].seam.seam_id, "cmp");
    assert_eq!(report.matched[0].join_method, "span_containment");
    let json: Value = serde_json::from_str(&render_mutation_calibration_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(json["schema_version"], "0.3");
    let matched = &json["matches"][0];
    assert_eq!(matched["runtime"]["column"], 7);
    assert_eq!(matched["runtime"]["end_column"], 8);
    assert_eq!(matched["static"]["end_column"], 10);
    assert_eq!(json["metrics"]["join_method_counts"]["span_containment"], 1);
    assert_eq!(json["metrics"]["ambiguous_span_overlap_total"], 0);
    assert_eq!(
        json["unmatched_mutants"][0]["unmatched_reason"],
        UNMATCHED_NO_CONTAINING_SEAM
    );
    assert_eq!(
        json["metrics"]["unmatched_reason_counts"][UNMATCHED_NO_CONTAINING_SEAM],
        1
    );
    let refused = &json["unmatched_mutants"][0]["line_seams"][0];
    assert_eq!(refused["seam_id"], "call");
    assert_eq!(refused["column"], 5);
    assert_eq!(refused["end_column"], 12);
    Ok(())
}

#[test]
fn matched_and_unmatched_tables_render_genre_not_replacement() -> Result<(), String> {
    let repo = repo_json_for("seam-max", "strongly_gripped", "src/lib.rs", 101);
    let mutants = r#"{
  "outcomes": [
    {
      "scenario": {"Mutant": {
        "name": "src/lib.rs:101:9: replace values.iter().copied().max() with None",
        "file": "src/lib.rs",
        "span": {"start": {"line": 101, "column": 9}, "end": {"line": 101, "column": 40}},
        "replacement": "None",
        "genre": "FnValue"
      }},
      "summary": "MissedMutant"
    },
    {
      "scenario": {"Mutant": {
        "name": "src/lib.rs:200:1: replace leftover with ()",
        "file": "src/lib.rs",
        "span": {"start": {"line": 200, "column": 1}, "end": {"line": 200, "column": 2}},
        "replacement": "()",
        "genre": "FnValue"
      }},
      "summary": "MissedMutant"
    }
  ]
}"#;
    let report = mutation_calibration_report_from_json(&repo, mutants)?;
    let markdown = render_mutation_calibration_md(&report);
    let matched = markdown
        .split("## Matched Mutants")
        .nth(1)
        .and_then(|rest| rest.split("## ").next())
        .ok_or_else(|| "matched table missing".to_string())?;
    assert!(
        matched.contains("| FnValue | missed |"),
        "matched operator cell should be genre, got:\n{matched}"
    );
    assert!(
        !matched.contains("| None |"),
        "matched table must not render replacement None as the operator:\n{matched}"
    );
    let unmatched = markdown
        .split("## Unmatched Runtime Mutants")
        .nth(1)
        .and_then(|rest| rest.split("## ").next())
        .ok_or_else(|| "unmatched table missing".to_string())?;
    assert!(
        unmatched.contains("| FnValue | missed |"),
        "unmatched operator cell should be genre, got:\n{unmatched}"
    );
    assert!(
        !unmatched.contains("| () |"),
        "unmatched table must not render replacement () as the operator:\n{unmatched}"
    );
    Ok(())
}

fn spanned_seam(
    id: &str,
    file: &str,
    start: (usize, usize),
    end: (usize, usize),
) -> StaticSeamRecord {
    let mut seam = static_seam(id, "strongly_gripped", file, start.0);
    seam.column = Some(start.1);
    seam.end_line = Some(end.0);
    seam.end_column = Some(end.1);
    seam
}

fn spanned_runtime(
    id: &str,
    file: &str,
    start: (usize, usize),
    end: (usize, usize),
) -> MutationOutcomeRecord {
    let mut record = runtime(id, None, Some(file), Some(start.0), "missed");
    record.span = Some(RuntimeSpan { start, end });
    record
}

fn markdown_table_data_rows<'a>(markdown: &'a str, heading: &str) -> Vec<&'a str> {
    let Some(rest) = markdown.split(heading).nth(1) else {
        return Vec::new();
    };
    rest.lines()
        .take_while(|line| !line.starts_with("## ") && !line.starts_with("### "))
        .filter(|line| line.starts_with("| `"))
        .collect()
}

fn static_seam(id: &str, grip_class: &str, file: &str, line: usize) -> StaticSeamRecord {
    StaticSeamRecord {
        seam_id: id.to_string(),
        seam_kind: "predicate_boundary".to_string(),
        file: file.to_string(),
        line,
        column: None,
        end_line: None,
        end_column: None,
        seam_grip_class: grip_class.to_string(),
        oracle_kind: "exact_value".to_string(),
        oracle_strength: "unknown".to_string(),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
    }
}

fn runtime(
    id: &str,
    seam_id: Option<&str>,
    file: Option<&str>,
    line: Option<usize>,
    outcome: &str,
) -> MutationOutcomeRecord {
    MutationOutcomeRecord {
        mutant_id: Some(id.to_string()),
        seam_id: seam_id.map(str::to_string),
        file: file.map(str::to_string),
        line,
        span: None,
        span_conflict: false,
        mutation_operator: "replace".to_string(),
        runtime_outcome: outcome.to_string(),
        duration: None,
        test_command: None,
    }
}

/// Text of every table cell in `markdown` as GitHub would show it, one
/// `Vec` per row, read back through a CommonMark parser rather than by
/// matching the emitted bytes. Raw HTML found anywhere is an error.
fn rendered_table_rows(markdown: &str) -> Result<Vec<Vec<String>>, String> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut rows = Vec::new();
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<String> = None;
    for event in Parser::new_ext(markdown, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => row = Some(Vec::new()),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                rows.push(row.take().ok_or("row end without start")?);
            }
            Event::Start(Tag::TableCell) => cell = Some(String::new()),
            Event::End(TagEnd::TableCell) => {
                let text = cell.take().ok_or("cell end without start")?;
                row.as_mut().ok_or("cell outside a row")?.push(text);
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                return Err(format!("raw HTML reached the report: {html}"));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(cell) = cell.as_mut() {
                    cell.push_str(&text);
                }
            }
            _ => {}
        }
    }
    Ok(rows)
}

#[test]
fn markdown_tables_show_imported_text_literally() -> Result<(), String> {
    let exposure = r#"{"seams":[
            {"seam_id":"seam-a","kind":"predicate_boundary","file":"src/lib.rs","line":2,"grip_class":"ungripped"},
            {"seam_id":"seam-b","kind":"predicate_boundary","file":"src/lib.rs","line":9,"grip_class":"ungripped"},
            {"seam_id":"seam-c","kind":"predicate_boundary","file":"src/lib.rs","line":9,"grip_class":"ungripped"}
        ]}"#;
    let generic = "replace names -> Option<Vec<String>> with None";
    let hostile = "replace <T as Into<U>>::into with a|b @octocat <script>x</script>";
    let command = "cargo test -- 'a|b' <filter>";
    let mutants = serde_json::json!({"mutants":[
        {"id":"m1","file":"src/lib.rs","line":2,"operator":generic,"outcome":"missed"},
        {"id":"m|2","file":"src/absent.rs","line":7,"operator":hostile,"outcome":"missed","test_command":command},
        {"id":"m`3`","file":"src/lib.rs","line":9,"operator":"replace > with <","outcome":"missed"}
    ]})
    .to_string();
    let report = mutation_calibration_report_from_json(exposure, &mutants)?;
    assert_eq!(report.matched.len(), 1, "fixture: one file/line match");
    assert_eq!(report.unmatched_mutants.len(), 1, "fixture: one unmatched");
    assert_eq!(
        report.ambiguous_file_line.len(),
        1,
        "fixture: one ambiguous"
    );

    let markdown = render_mutation_calibration_md(&report);
    let rows = rendered_table_rows(&markdown)?;
    let row_with = |needle: &str| -> Result<&Vec<String>, String> {
        rows.iter()
            .find(|row| row.iter().any(|cell| cell == needle))
            .ok_or_else(|| format!("no rendered cell equals {needle:?}:\n{markdown}"))
    };

    // Matched table: the operator keeps its type arguments.
    let matched = row_with(generic)?;
    assert_eq!(
        matched.len(),
        7,
        "matched row keeps seven cells: {matched:?}"
    );
    assert_eq!(matched[0], "seam-a");

    // Unmatched table: pipes stay in their cell, HTML shows as text.
    let unmatched = row_with(command)?;
    assert_eq!(
        unmatched.len(),
        5,
        "unmatched row keeps five cells: {unmatched:?}"
    );
    assert_eq!(unmatched[0], "src/absent.rs:7");
    // The mention is shown but broken by a word joiner, so nobody is notified.
    assert_eq!(
        unmatched[1],
        hostile.replace("@octocat", "@\u{2060}octocat")
    );
    assert!(!markdown.contains("@octocat"), "live mention:\n{markdown}");

    // Ids with backticks or a pipe stay one whole code-span cell.
    let runtime_only = row_with("m|2")?;
    assert_eq!(
        runtime_only.len(),
        6,
        "runtime-signal row: {runtime_only:?}"
    );
    let ambiguous = row_with("m`3`")?;
    assert_eq!(
        ambiguous.len(),
        5,
        "ambiguous row keeps five cells: {ambiguous:?}"
    );
    assert_eq!(ambiguous[4], "seam-b, seam-c");
    Ok(())
}

/// #16890 review: a real gate decision has schema 0.1 and a `summary` object
/// of advisory/blocking counts, and an evidence-health report has schema 0.2
/// and a `metrics` object. Neither may pass as calibration, while a genuine
/// legacy `summary` with calibration totals and the committed calibration
/// fixture still do.
#[test]
fn calibration_shape_refuses_a_gate_decision_in_the_calibration_slot() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = root.join("fixtures/boundary_gap/expected/calibrated-gate/calibration-disagreement");
    let read = |name: &str| -> Result<Value, String> {
        let text = std::fs::read_to_string(dir.join(name)).map_err(|err| err.to_string())?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    };
    let gate = read("gate-decision.json")?;
    assert_eq!(gate["schema_version"], "0.1", "fixture premise");
    assert!(gate["summary"].is_object(), "fixture premise");
    let error = check_calibration_context_shape(&gate)
        .err()
        .ok_or("a gate decision must not pass as mutation calibration")?;
    assert!(error.contains("has no metrics object"), "{error}");

    check_calibration_context_shape(&read("mutation-calibration.json")?)?;
    let legacy = serde_json::json!({
        "schema_version": "0.2",
        "summary": {"matched_total": 2, "unmatched_mutants_total": 3}
    });
    check_calibration_context_shape(&legacy)?;
    let empty_summary = serde_json::json!({"schema_version": "0.1", "summary": {}});
    assert!(check_calibration_context_shape(&empty_summary).is_err());
    // An evidence-health report (schema 0.2) carries `metrics` of seam
    // counts, not calibration totals.
    let evidence_health = serde_json::json!({
        "schema_version": crate::output::evidence_health::EVIDENCE_HEALTH_SCHEMA_VERSION,
        "metrics": {"seams_total": 3, "exposed_total": 1}
    });
    assert!(check_calibration_context_shape(&evidence_health).is_err());
    Ok(())
}

/// #23777: a repair attempt's seam-file snapshot reads `run_status: complete`
/// but holds one production file's seams, so mutants in every other file
/// would be counted as unmatched. Calibration refuses it with the step that
/// produces a whole-repository file. Control: the same document with
/// `"scope": "repo"` is read.
#[test]
fn calibration_refuses_a_seam_file_snapshot() -> Result<(), String> {
    let document = |scope: &str| {
        format!(
            r#"{{
  "scope": {scope},
  "run_status": "complete",
  "seams": [
    {{
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 50,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "observed_values": [],
      "missing_discriminators": []
    }}
  ]
}}"#
        )
    };
    let whole = parse_repo_exposure_static_seams(&document(r#""repo""#))?;
    assert_eq!(whole.len(), 1);
    let Err(refusal) = parse_repo_exposure_static_seams(&document(
        r#""seam_file", "scope_file": "src/pricing.rs""#,
    )) else {
        return Err("a seam-file snapshot must not calibrate as the repository".to_string());
    };
    assert!(
        refusal.contains("covers only the seams of `src/pricing.rs`")
            && refusal.contains("unmatched")
            && refusal.contains("next step:")
            && refusal.contains("`ripr check --format repo-exposure-json`"),
        "{refusal}"
    );
    Ok(())
}
