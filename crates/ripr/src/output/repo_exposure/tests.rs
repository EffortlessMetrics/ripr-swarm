use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, TestGripEvidence};
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState, ValueFact,
};
use crate::output::markdown::{code_span, inline_prose_literal};
use std::collections::BTreeMap;

fn unique_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{:x}", std::process::id(), nanos)
}

fn make_tempdir(label: &str) -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("ripr-exposure-{label}-{}", unique_suffix()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    Ok(dir)
}

fn write_fixture_file(path: &std::path::Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
    }
    std::fs::write(path, content).map_err(|err| format!("write {}: {err}", path.display()))
}

fn list_compact_family_entries(root: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let layer = root
        .join("target")
        .join("ripr")
        .join("cache")
        .join("repo-compact-classified-seams");
    if !layer.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in walkdir_compact_layer(&layer)? {
        if entry.extension().is_some_and(|ext| ext == "json") {
            out.push(entry);
        }
    }
    out.sort();
    Ok(out)
}

fn walkdir_compact_layer(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut pending = vec![dir.to_path_buf()];
    let mut out = Vec::new();
    while let Some(path) = pending.pop() {
        for entry in
            std::fs::read_dir(&path).map_err(|err| format!("read {}: {err}", path.display()))?
        {
            let entry = entry.map_err(|err| format!("read entry: {err}"))?;
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// #19043: the compact-classified family has had no production reader since
/// #18294 (the summary renders from the complete classified report), so a
/// classified walk must not derive or publish it, cold or warm. #12506 made
/// the cold walk publish it for the summary reader that is now gone; the
/// derivation re-walked every seam's evidence for an entry no run read.
#[test]
fn classified_run_publishes_no_compact_family_and_summary_renders_from_the_full_report()
-> Result<(), String> {
    let root = make_tempdir("compact-not-published")?;
    struct OwnedRoot(std::path::PathBuf);
    impl Drop for OwnedRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _owned = OwnedRoot(root.clone());
    write_fixture_file(
        &root.join("Cargo.toml"),
        "[package]\nname = 'shop'\nversion = '0.1.0'\n",
    )?;
    write_fixture_file(
        &root.join("src/lib.rs"),
        r#"
pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }
pub fn surcharge(total: i32) -> Result<i32, String> {
    if total > 100 { Ok(total) } else { Err(String::from("too small")) }
}
#[cfg(test)] mod tests {
    use super::{discount, surcharge};
    #[test] fn asserts_discount_boundary() { assert!(discount(12, 10)); }
    #[test] fn asserts_surcharge_value() { assert_eq!(surcharge(200), Ok(200)); }
}
"#,
    )?;
    let config = crate::config::RiprConfig::default();

    let cold = crate::analysis::inventory_classified_seams_report_at_with_config(&root, &config)?;
    assert!(
        !cold.classified.is_empty(),
        "fixture must retain classified seams"
    );
    let cold_summary = render_repo_exposure_summary_json(&cold.classified, &root, None, "check");
    assert_eq!(
        list_compact_family_entries(&root)?,
        Vec::<std::path::PathBuf>::new(),
        "a cold classified walk must not publish a compact-family entry"
    );
    let sharded = root.join("target/ripr/cache/repo-compact-classified-seams-sharded");
    assert!(
        !sharded.exists(),
        "a cold classified walk must not publish a sharded compact generation"
    );

    let warm = crate::analysis::inventory_classified_seams_report_at_with_config(&root, &config)?;
    assert_eq!(
        render_repo_exposure_summary_json(&warm.classified, &root, None, "check"),
        cold_summary,
        "the warm classified hit must render the byte-identical summary"
    );
    assert_eq!(
        list_compact_family_entries(&root)?,
        Vec::<std::path::PathBuf>::new(),
        "a warm classified hit must not publish a compact-family entry"
    );
    assert!(!sharded.exists());
    Ok(())
}

/// A repair start classifies the same seams as the ordinary walk, and neither
/// derives the compact family (#19043: no production format reads it).
#[test]
fn repair_inventory_classifies_like_the_ordinary_walk_and_neither_publishes_compact()
-> Result<(), String> {
    let _seam_limit_mutators = crate::analysis::hold_seam_limit_mutators();
    if std::env::var_os(crate::analysis::REPO_EXPOSURE_SEAM_LIMIT_ENV).is_some() {
        return Ok(());
    }
    let config = crate::config::RiprConfig::default();
    let mut classified = Vec::new();
    let mut published = Vec::new();
    for repair in [false, true] {
        let root = make_tempdir(if repair {
            "compact-skip-repair"
        } else {
            "compact-skip-plain"
        })?;
        write_fixture_file(
            &root.join("Cargo.toml"),
            "[package]\nname = 'shop'\nversion = '0.1.0'\n",
        )?;
        write_fixture_file(
            &root.join("src/lib.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let report = if repair {
            crate::analysis::inventory_repair_seams_report(&root, &config, 20_000)?
        } else {
            crate::analysis::inventory_classified_seams_report_at_with_config(&root, &config)?
        };
        classified.push(
            report
                .classified
                .iter()
                .map(|entry| (entry.seam.id().as_str().to_string(), entry.class))
                .collect::<Vec<_>>(),
        );
        published.push(list_compact_family_entries(&root)?.len());
        let _ = std::fs::remove_dir_all(&root);
    }
    assert!(!classified[0].is_empty(), "fixture must classify a seam");
    assert_eq!(
        classified[0], classified[1],
        "repair must classify identically"
    );
    assert_eq!(published, vec![0, 0], "neither walk publishes compact");
    Ok(())
}

#[test]
fn refusal_document_keeps_the_format_contract_with_zeroed_metrics() -> Result<(), String> {
    // #7332: a refused repo-exposure run parses as repo-exposure-json —
    // the format's own run_status/limitations pair, zeroed metrics for
    // every grip class, and an empty seams array, never zero bytes.
    let notice =
        crate::core_error::CoreError::seam_id_unknown("agent packet seam_id s was not found")
            .refusal_notice(&crate::config::config_error_summary);
    let rendered = render_refusal_json(&notice);
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse refusal JSON: {err}"))?;
    for (pointer, expected) in [
        ("/schema_version", REPO_EXPOSURE_SCHEMA_VERSION),
        ("/scope", "repo"),
        ("/run_status", "refused"),
        ("/limitations/0/category", "seam_id_unknown"),
        ("/limitations/0/repair_route", "analysis/seam-inventory"),
    ] {
        let actual = value.pointer(pointer).and_then(serde_json::Value::as_str);
        if actual != Some(expected) {
            return Err(format!("{pointer}: expected {expected}, got {actual:?}"));
        }
    }
    if value["limitations"][0]["message"] != serde_json::Value::String(notice.message.clone()) {
        return Err(format!("limitation must echo the diagnostic: {value}"));
    }
    if value["seams"].as_array().map(Vec::len) != Some(0) {
        return Err(format!("seams must be empty: {value}"));
    }
    let metrics = value
        .pointer("/metrics")
        .ok_or("metrics object must be present")?;
    for class in SeamGripClass::ALL {
        if metrics[class.as_str()] != 0 {
            return Err(format!("metric {} must be zeroed: {value}", class.as_str()));
        }
    }
    if metrics["seams_total"] != 0 || metrics["headline_eligible"] != 0 {
        return Err(format!("totals must be zeroed: {value}"));
    }
    Ok(())
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn weakly_gripped_classified() -> ClassifiedSeam {
    classified_at(
        "src/pricing.rs",
        "pricing::discounted_total",
        42,
        SeamGripClass::WeaklyGripped,
    )
}

/// #5348: the writer renders each seam once and reuses it across the
/// subject, hash and write passes for the prefix that fits the budget,
/// and renders only the entries past it per pass. Every budget must emit
/// the same bytes, and the budget must be a real bound on the kept
/// prefix. Negative experiments: dropping the `total > budget_bytes`
/// check keeps all three entries under the smaller budgets; serving
/// `prefix[0]` for every index breaks byte equality; discarding the
/// prefix on overflow (the pre-review shape) makes the just-over-budget
/// prefix empty instead of two entries.
#[test]
fn prerendered_seam_json_matches_streamed_document_and_respects_budget() {
    let classified = vec![
        weakly_gripped_classified(),
        classified_at("src/b.rs", "b::gate", 7, SeamGripClass::Ungripped),
        classified_at("src/c.rs", "c::gate", 9, SeamGripClass::StronglyGripped),
    ];
    let disclosures = RepoExposureJsonDisclosures {
        ts_guidance: None,
        python_guidance: None,
        generated_skip: None,
        analysis_inputs: None,
        portable_workspace_identity: None,
        byte_bound: None,
        evidence_limitations: &[],
        owner_opt_outs: &RepoOwnerOptOuts::default(),
        seam_file_scope: None,
    };
    let document = |budget: usize| -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        write_repo_exposure_json_document(
            None,
            disclosures,
            None,
            None,
            &SeamJsons::new(&classified, budget, None.into()),
            &mut out,
        )
        .map_err(|err| err.to_string())?;
        Ok(out)
    };
    let all = SeamJsons::new(&classified, usize::MAX, None.into()).prefix;
    assert_eq!(all.len(), classified.len());
    assert!(
        all.windows(2).all(|pair| pair[0] != pair[1]),
        "fixture seams must render distinct entries"
    );
    let total: usize = all.iter().map(String::len).sum();
    let last = all.last().map_or(0, String::len);

    // The kept prefix is the longest run of entries within the budget.
    assert_eq!(SeamJsons::new(&classified, total, None.into()).prefix, all);
    assert_eq!(
        SeamJsons::new(&classified, total - 1, None.into()).prefix,
        all[..all.len() - 1].to_vec()
    );
    assert_eq!(
        SeamJsons::new(&classified, total - last, None.into())
            .prefix
            .len(),
        all.len() - 1
    );
    assert!(
        SeamJsons::new(&classified, 0, None.into())
            .prefix
            .is_empty()
    );

    // Full, partial and empty prefixes all write the same document.
    let streamed = document(0);
    assert_eq!(document(usize::MAX), streamed);
    assert_eq!(document(total - 1), streamed);
    assert_eq!(document(all[0].len()), streamed);
}

#[test]
fn source_subject_named_files_match_rendered_json_across_budgets() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-repo-exposure-subject-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("src/pricing.rs"), "fn p() {}\n").map_err(|err| err.to_string())?;
    std::fs::write(root.join("src/b.rs"), "fn b() {}\n").map_err(|err| err.to_string())?;
    std::fs::write(root.join("tests/pricing_tests.rs"), "fn t() {}\n")
        .map_err(|err| err.to_string())?;
    let classified = vec![
        weakly_gripped_classified(),
        classified_at("src/b.rs", "b::gate", 7, SeamGripClass::Ungripped),
    ];
    // Oracle: the pre-change parse-back over the rendered strings.
    let oracle_seams = SeamJsons::new(&classified, usize::MAX, None.into());
    let mut expected_files = BTreeSet::new();
    for pos in 0..oracle_seams.order.len() {
        let parsed: Result<serde_json::Value, String> = oracle_seams.with_entry(pos, |text| {
            serde_json::from_str(text).map_err(|err| err.to_string())
        });
        crate::output::gap_source_subject::named_files_in_value(
            &root,
            &parsed?,
            &mut expected_files,
        );
    }
    assert!(
        expected_files.contains("src/pricing.rs"),
        "fixture must name its seam file: {expected_files:?}"
    );
    assert!(
        expected_files.contains("tests/pricing_tests.rs"),
        "fixture must name its related test: {expected_files:?}"
    );
    let expected = crate::output::gap_source_subject::stamp_source_subject(&root, &expected_files)
        .and_then(|stamp| serde_json::to_value(stamp).map_err(|err| err.to_string()))?;
    // 0 = no prefix (tail path), 1 = partial prefix, MAX = full prefix.
    for budget in [0usize, 1, usize::MAX] {
        let seams = SeamJsons::new(&classified, budget, None.into());
        let subject = repo_exposure_source_subject(&seams, &root)
            .ok_or_else(|| format!("source subject missing at budget {budget}"))?;
        assert_eq!(subject, expected, "budget {budget}");
    }
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(())
}

fn ts_guidance(ts_file_count: usize) -> TsFullRepoGuidance {
    TsFullRepoGuidance {
        ts_file_count,
        readiness: TypeScriptRepoReadiness {
            source_file_count: ts_file_count.saturating_sub(1),
            test_file_count: 1,
            package_root_count: 1,
            package_confidence: "high".to_string(),
            runner_status: "resolved".to_string(),
            verify_command_count: 1,
            top_blocker: None,
        },
    }
}

fn classified_at(file: &str, owner: &str, line: usize, class: SeamGripClass) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        file,
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "below_threshold_has_no_discount".to_string(),
            file: std::path::PathBuf::from("tests/pricing_tests.rs"),
            line: 5,
            test_target: Some(
                crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                    "below_threshold_has_no_discount",
                    std::path::Path::new("tests/pricing_tests.rs"),
                    5,
                ),
            ),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact value assertion".to_string(),
            relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        })],
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: vec![
            ValueFact {
                line: 5,
                text: "discounted_total(50, 100)".to_string(),
                value: "50".to_string(),
                context: crate::domain::ValueContext::FunctionArgument,
            }
            .into(),
        ],
        missing_discriminators: vec![MissingDiscriminatorFact {
            value: "discount_threshold (equality boundary)".to_string(),
            reason: "observed values do not include the equality-boundary case".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    ClassifiedSeam {
        seam,
        evidence,
        class,
    }
}

#[test]
fn json_carries_schema_version_scope_and_metrics() {
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], None, None, None);
    for needle in [
        "\"schema_version\": \"0.5\"",
        "\"scope\": \"repo\"",
        "\"run_status\": \"complete\"",
        "\"seams_total\": 1",
        "\"headline_eligible\": 1",
        "\"weakly_gripped\": 1",
        "\"strongly_gripped\": 0",
    ] {
        assert!(json.contains(needle), "missing {needle:?} in json:\n{json}");
    }
    assert!(
        !json.contains("\"limitations\""),
        "limitations must be absent on complete run:\n{json}"
    );
}

#[test]
fn json_carries_span_coordinates_when_seam_has_span() {
    use crate::analysis::seams::SeamSpan;
    let mut entry = weakly_gripped_classified();
    entry.seam = entry.seam.with_span(SeamSpan {
        start_line: 42,
        start_column: 9,
        end_line: 42,
        end_column: 38,
    });
    let json = render_repo_exposure_json(&[entry], None, None, None);
    for needle in ["\"column\": 9", "\"end_line\": 42", "\"end_column\": 38"] {
        assert!(json.contains(needle), "missing {needle:?} in json:\n{json}");
    }
}

#[test]
fn json_omits_span_coordinates_when_seam_lacks_span() {
    // The seam header must go straight from "line" to "owner" when no
    // span geometry exists. (Nested projections such as evidence_record
    // carry their own end_line keys; this asserts the seam object shape.)
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], None, None, None);
    assert!(
        json.contains("\"line\": 42,\n      \"owner\""),
        "seam header grew span fields without geometry in json:\n{json}"
    );
}

#[test]
fn json_carries_run_status_complete_when_no_limit_applied() {
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], None, None, None);
    assert!(
        json.contains("\"run_status\": \"complete\""),
        "run_status complete missing in:\n{json}"
    );
    assert!(
        !json.contains("\"limitations\""),
        "limitations must be absent when no limit applied:\n{json}"
    );
}

#[test]
fn json_carries_run_status_and_limitations_when_limit_applied() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let info = SeamLimitInfo {
        analyzed: 1,
        total: 10,
        source: SeamLimitSource::Configured,
    };
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], Some(&info), None, None);
    assert!(
        json.contains("\"run_status\": \"seam_limit_applied\""),
        "run_status seam_limit_applied missing in:\n{json}"
    );
    assert!(
        json.contains("\"limitations\""),
        "limitations block missing in:\n{json}"
    );
    assert!(
        json.contains("\"category\": \"repo_seam_limit_applied\""),
        "category missing in:\n{json}"
    );
    assert!(
        json.contains("\"seams_analyzed\": 1"),
        "seams_analyzed missing in:\n{json}"
    );
    assert!(
        json.contains("\"seams_total\": 10"),
        "seams_total missing in:\n{json}"
    );
    assert!(
        json.contains("\"control\": \"RIPR_REPO_EXPOSURE_SEAM_LIMIT\""),
        "control missing in:\n{json}"
    );
}

#[test]
fn pilot_limit_disclosure_names_the_applied_cap() -> Result<(), String> {
    let classified = [weakly_gripped_classified()];
    for (source, source_name, route, markdown_line) in [
        (
            SeamLimitSource::Default,
            "default",
            "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget.",
            "> Partial scan: analyzed 1 of 3 seams (seam_limit_applied; set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget).",
        ),
        (
            SeamLimitSource::Configured,
            "configured",
            "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts.",
            "> Partial scan: analyzed 1 of 3 seams (seam_limit_applied; set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts).",
        ),
    ] {
        let info = SeamLimitInfo {
            analyzed: 1,
            total: 3,
            source,
        };
        let limit = Some(RepoExposureLimit::PilotBudget(&info));
        let json = render_repo_exposure_json_with_limit(&classified, limit, None, None, None);
        let artifact: Value = serde_json::from_str(&json)
            .map_err(|err| format!("parse pilot disclosure failed: {err}\n{json}"))?;
        assert_eq!(artifact["run_status"], "seam_limit_applied");
        assert_eq!(artifact["seams"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            artifact["limitations"],
            json!([{
                "category": "pilot_seam_budget_applied",
                "seams_analyzed": 1,
                "seams_total": 3,
                "limit_source": source_name,
                "control": "RIPR_PILOT_SEAM_BUDGET",
                "repair_route": route,
            }])
        );
        let md = render_repo_exposure_md_with_limit(&classified, limit, None, None, None, &[]);
        assert_eq!(
            md.lines().find(|line| line.starts_with("> Partial scan:")),
            Some(markdown_line)
        );
    }
    let json = render_repo_exposure_json_with_limit(&classified, None, None, None, None);
    let artifact: Value = serde_json::from_str(&json)
        .map_err(|err| format!("parse uncapped disclosure failed: {err}\n{json}"))?;
    assert_eq!(artifact["run_status"], "complete");
    assert_eq!(artifact["seams"].as_array().map(Vec::len), Some(1));
    assert!(artifact.get("limitations").is_none());
    let md = render_repo_exposure_md_with_limit(&classified, None, None, None, None, &[]);
    assert!(!md.contains("> Partial scan:"));
    Ok(())
}

#[test]
fn inventory_limit_routes_remain_unchanged() -> Result<(), String> {
    let classified = [weakly_gripped_classified()];
    for (source, route, markdown_line) in [
        (
            SeamLimitSource::Default,
            "Set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`).",
            "> Partial scan: analyzed 1 of 3 seams (seam_limit_applied; set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)).",
        ),
        (
            SeamLimitSource::Configured,
            "Remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`).",
            "> Partial scan: analyzed 1 of 3 seams (seam_limit_applied; remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)).",
        ),
    ] {
        let info = SeamLimitInfo {
            analyzed: 1,
            total: 3,
            source,
        };
        let json = render_repo_exposure_json(&classified, Some(&info), None, None);
        let artifact: Value = serde_json::from_str(&json)
            .map_err(|err| format!("parse inventory disclosure failed: {err}\n{json}"))?;
        assert_eq!(
            artifact["limitations"][0]["category"],
            "repo_seam_limit_applied"
        );
        assert_eq!(
            artifact["limitations"][0]["control"],
            "RIPR_REPO_EXPOSURE_SEAM_LIMIT"
        );
        assert_eq!(artifact["limitations"][0]["repair_route"], route);
        let md = render_repo_exposure_md(&classified, Some(&info), None, None);
        assert_eq!(
            md.lines().find(|line| line.starts_with("> Partial scan:")),
            Some(markdown_line)
        );
    }
    Ok(())
}

#[test]
fn json_marks_declined_rust_files_as_a_limited_run() -> Result<(), String> {
    // #9308: a parse-limit decline under-credits seams, so the run is not
    // "complete"; a seam cap still keeps its own status.
    let declined = vec![crate::analysis::DeclinedRustFile {
        path: PathBuf::from("src/deep.rs"),
        reason: "static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget".to_string(),
    }];
    let skip = GeneratedRustSkip::from_parts(Vec::new(), Vec::new(), declined)
        .ok_or_else(|| "declined files must produce a disclosure".to_string())?;
    let json = render_repo_exposure_json_with_generated_skip(
        &[weakly_gripped_classified()],
        None,
        None,
        None,
        Some(&skip),
    );
    let artifact: Value = serde_json::from_str(&json)
        .map_err(|err| format!("parse declined disclosure failed: {err}\n{json}"))?;
    assert_eq!(artifact["run_status"], "limited_declined_files", "{json}");
    let limitations = artifact["limitations"]
        .as_array()
        .ok_or_else(|| format!("limitations missing:\n{json}"))?;
    assert_eq!(limitations.len(), 1, "no generated entry without paths");
    assert_eq!(limitations[0]["category"], "rust_files_declined");
    assert_eq!(limitations[0]["declined_file_count"], 1);
    assert_eq!(limitations[0]["declined_files"][0]["path"], "src/deep.rs");
    let md = render_repo_exposure_md_with_generated_skip(
        &[weakly_gripped_classified()],
        None,
        None,
        None,
        Some(&skip),
        &[],
    );
    assert!(md.contains("rust_files_declined"), "{md}");
    assert!(!md.contains("generated_rust_source_skipped"), "{md}");

    let info = SeamLimitInfo {
        analyzed: 1,
        total: 3,
        source: SeamLimitSource::Default,
    };
    let capped = render_repo_exposure_json_with_generated_skip(
        &[weakly_gripped_classified()],
        Some(&info),
        None,
        None,
        Some(&skip),
    );
    let artifact: Value = serde_json::from_str(&capped)
        .map_err(|err| format!("parse capped disclosure failed: {err}\n{capped}"))?;
    assert_eq!(artifact["run_status"], "seam_limit_applied");
    assert_eq!(artifact["limitations"].as_array().map(Vec::len), Some(2));
    Ok(())
}

#[test]
fn json_discloses_generated_rust_skip_without_changing_run_status() -> Result<(), String> {
    let paths = vec![
        PathBuf::from("src/bindings.rs"),
        PathBuf::from("src/schema.rs"),
    ];
    let skip = GeneratedRustSkip::from_paths(paths.clone(), paths)
        .ok_or_else(|| "generated skip must be Some for nonempty paths".to_string())?;
    let json = render_repo_exposure_json_with_generated_skip(
        &[weakly_gripped_classified()],
        None,
        None,
        None,
        Some(&skip),
    );
    assert!(
        json.contains("\"run_status\": \"complete\""),
        "generated skip must not look like a truncated scan:\n{json}"
    );
    assert!(
        json.contains("\"category\": \"generated_rust_source_skipped\""),
        "category missing in:\n{json}"
    );
    assert!(
        json.contains("src/bindings.rs") && json.contains("src/schema.rs"),
        "skipped paths missing in:\n{json}"
    );
    assert!(
        !json.contains("src/lib.rs"),
        "hand-written files must not be listed as skipped:\n{json}"
    );
    let md = render_repo_exposure_md_with_generated_skip(
        &[weakly_gripped_classified()],
        None,
        None,
        None,
        Some(&skip),
        &[],
    );
    assert!(
        md.contains("generated_rust_source_skipped"),
        "markdown skip category missing in:\n{md}"
    );
    assert!(
        md.contains("src/bindings.rs"),
        "markdown skip path missing in:\n{md}"
    );
    for rendered in [&json, &md] {
        assert!(rendered.contains("handwritten_files"));
        assert!(rendered.contains("vendor markers remain excluded"));
    }
    let protected = GeneratedRustSkip::from_paths(vec![PathBuf::from("src/schema.rs")], Vec::new())
        .ok_or("protected skip required")?;
    assert!(
        protected
            .repair_route()
            .contains("handwritten_files cannot override")
    );
    assert!(!protected.repair_route().contains("declare exact"));
    Ok(())
}

#[test]
fn json_emits_ts_guidance_limitations_when_ts_workspace_and_empty_seams() {
    let guidance = ts_guidance(3);
    let json = render_repo_exposure_json(&[], None, Some(&guidance), None);
    assert!(
        json.contains("\"limitations\""),
        "limitations block missing in:\n{json}"
    );
    assert!(
        json.contains("\"category\": \"typescript_diff_first\""),
        "category typescript_diff_first missing in:\n{json}"
    );
    assert!(
        json.contains("\"ts_file_count\": 3"),
        "ts_file_count missing in:\n{json}"
    );
    assert!(
        json.contains("\"typescript_readiness\""),
        "typescript_readiness missing in:\n{json}"
    );
    assert!(
        json.contains("\"source_file_count\": 2"),
        "source_file_count missing in:\n{json}"
    );
    assert!(
        json.contains("\"test_file_count\": 1"),
        "test_file_count missing in:\n{json}"
    );
    assert!(
        json.contains("\"package_confidence\": \"high\""),
        "package_confidence missing in:\n{json}"
    );
    assert!(
        json.contains("\"runner_status\": \"resolved\""),
        "runner_status missing in:\n{json}"
    );
    assert!(
        json.contains("\"top_blocker\": null"),
        "top_blocker null missing in:\n{json}"
    );
    assert!(
        json.contains("run 'ripr check' or") && !json.contains("--base origin/main"),
        "repair_route missing in:\n{json}"
    );
    // run_status must still be complete (TS guidance does not change Rust scan status)
    assert!(
        json.contains("\"run_status\": \"complete\""),
        "run_status complete missing in:\n{json}"
    );
    // seams array must be empty — no fabricated TS seams
    assert!(json.contains("\"seams\": []"), "seams not empty:\n{json}");
}

#[test]
fn json_emits_ts_guidance_alongside_seam_limit_when_both_apply() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let info = SeamLimitInfo {
        analyzed: 0,
        total: 5,
        source: SeamLimitSource::Default,
    };
    let guidance = ts_guidance(2);
    let json = render_repo_exposure_json(&[], Some(&info), Some(&guidance), None);
    assert!(
        json.contains("\"category\": \"repo_seam_limit_applied\""),
        "seam_limit category missing in:\n{json}"
    );
    assert!(
        json.contains("\"category\": \"typescript_diff_first\""),
        "ts_guidance category missing in:\n{json}"
    );
}

#[test]
fn json_emits_python_guidance_when_python_workspace_and_empty_seams() -> Result<(), String> {
    let guidance = PythonRepoExposureGuidance {
        python_file_count: 2,
    };
    let json = render_repo_exposure_json(&[], None, None, Some(&guidance));
    assert!(json.contains("\"run_status\": \"complete\""), "{json}");
    assert!(
        json.contains("\"category\": \"python_diff_first\""),
        "{json}"
    );
    assert!(json.contains("\"python_file_count\": 2"), "{json}");
    assert!(
        json.contains("\"authority_boundary\": \"preview_advisory_only\""),
        "{json}"
    );
    assert!(
        json.contains("\"analysis_model\": \"diff_first\""),
        "{json}"
    );
    assert!(
        json.contains("does not render Python findings"),
        "repair_route missing in:\n{json}"
    );
    assert!(json.contains("\"seams\": []"), "seams not empty:\n{json}");
    assert!(
        !json.contains("\"category\": \"typescript_diff_first\""),
        "python-only guidance must not invent a TypeScript entry:\n{json}"
    );
    serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("python guidance JSON must parse: {err}\n{json}"))?;
    Ok(())
}

#[test]
fn json_emits_python_guidance_after_typescript_guidance() -> Result<(), String> {
    let ts = ts_guidance(1);
    let python = PythonRepoExposureGuidance {
        python_file_count: 4,
    };
    let json = render_repo_exposure_json(&[], None, Some(&ts), Some(&python));
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("parse combined guidance JSON failed: {err}\n{json}"))?;
    let limitations = value["limitations"]
        .as_array()
        .ok_or_else(|| format!("limitations missing: {json}"))?;
    let categories: Vec<&str> = limitations
        .iter()
        .filter_map(|item| item["category"].as_str())
        .collect();
    assert_eq!(
        categories,
        vec!["typescript_diff_first", "python_diff_first"]
    );
    Ok(())
}

#[test]
fn json_carries_full_classified_record() {
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], None, None, None);
    for needle in [
        "\"seam_id\":",
        "\"kind\": \"predicate_boundary\"",
        "\"grip_class\": \"weakly_gripped\"",
        "\"headline_eligible\": true",
        "\"reach\": \"yes\"",
        "\"discriminate\": \"weak\"",
        "\"evidence_record\":",
        "\"schema_version\":\"0.1\"",
        "\"canonical_gap_id\":\"gap:",
        "\"canonical_gap_group_size\":1",
        "\"canonical_gap_reason\":\"same owner, seam kind, flow sink, missing discriminator, and assertion shape\"",
        "\"raw_findings\":[",
        "\"canonical_item\":",
        "\"gap_state\":\"actionable\"",
        "\"actionability\":\"extend_related_test\"",
        "\"evidence_path\":",
        "\"actionable_related_test_extension\"",
        "\"agreement\":\"no_runtime_data\"",
        "below_threshold_has_no_discount",
        "exact_value",
        "discount_threshold (equality boundary)",
    ] {
        assert!(json.contains(needle), "missing {needle:?} in json:\n{json}");
    }
}

/// The keep-yes control for the #12415 reconcile: a `strongly_gripped`
/// seam with an empty missing list must still render the raw `yes`
/// oracle grade through this emitter (the agent packet surface never
/// queues strongly-gripped seams, so this is the unit-level witness).
#[test]
fn json_keeps_discriminate_yes_for_strongly_gripped_seam() {
    let mut strongly = classified_at(
        "src/pricing.rs",
        "pricing::discounted_total",
        42,
        SeamGripClass::StronglyGripped,
    );
    strongly.evidence.missing_discriminators.clear();
    let json = render_repo_exposure_json(&[strongly], None, None, None);
    assert!(
        json.contains("\"grip_class\": \"strongly_gripped\""),
        "missing strongly_gripped class in json:\n{json}"
    );
    assert!(
        json.contains("\"discriminate\": \"yes\""),
        "strongly_gripped must keep the bare yes grade in json:\n{json}"
    );
}

#[test]
fn json_emits_empty_seams_array_when_inventory_is_empty() {
    let json = render_repo_exposure_json(&[], None, None, None);
    assert!(json.contains("\"seams\": []"));
    assert!(json.contains("\"seams_total\": 0"));
}

#[test]
fn summary_json_contains_counts_and_omits_per_seam_payloads() -> Result<(), String> {
    let summary = render_repo_exposure_summary_json(
        &[weakly_gripped_classified()],
        std::path::Path::new("."),
        Some("origin/main"),
        "draft",
    );
    let value: serde_json::Value = serde_json::from_str(&summary)
        .map_err(|err| format!("parse summary JSON failed: {err}\n{summary}"))?;

    assert_eq!(value["schema_version"], "0.1");
    assert_eq!(value["format"], "repo-exposure-summary-json");
    assert_eq!(value["scope"], "repo");
    assert_eq!(value["basis"], "canonical_actionable_gap");
    assert_eq!(value["metadata"]["base"], "origin/main");
    assert_eq!(value["metadata"]["head"], "HEAD");
    assert_eq!(value["metrics"]["raw_seams"], 1);
    assert_eq!(value["metrics"]["headline_eligible_seams"], 1);
    assert_eq!(value["metrics"]["canonical_gap_records"], 1);
    assert_eq!(value["metrics"]["unsuppressed_exposure_gaps"], 1);
    assert_eq!(
        value["reason_breakdown"]["actionability"]["extend_related_test"],
        1
    );
    assert_eq!(value["reason_breakdown"]["grip_class"]["weakly_gripped"], 1);
    let top_files = value["top_files"]
        .as_array()
        .ok_or_else(|| format!("top_files is not an array: {value}"))?;
    assert_eq!(top_files.len(), 1);
    assert_eq!(top_files[0]["file"], "src/pricing.rs");
    assert_eq!(top_files[0]["unsuppressed_exposure_gaps"], 1);

    assert!(value.get("seams").is_none());
    for forbidden in [
        "\"evidence_record\"",
        "\"related_tests\"",
        "\"observed_values\"",
        "\"missing_discriminators\"",
    ] {
        assert!(
            !summary.contains(forbidden),
            "summary should omit {forbidden}: {summary}"
        );
    }
    Ok(())
}

#[test]
fn summary_json_bounds_top_files() -> Result<(), String> {
    let mut classified = Vec::new();
    for idx in 0..30 {
        classified.push(classified_at(
            &format!("src/file_{idx}.rs"),
            &format!("pricing::owner_{idx}"),
            idx + 1,
            SeamGripClass::WeaklyGripped,
        ));
    }

    let summary =
        render_repo_exposure_summary_json(&classified, std::path::Path::new("."), None, "ready");
    let value: serde_json::Value = serde_json::from_str(&summary)
        .map_err(|err| format!("parse summary JSON failed: {err}\n{summary}"))?;
    let top_files = value["top_files"]
        .as_array()
        .ok_or_else(|| format!("top_files is not an array: {value}"))?;

    assert_eq!(top_files.len(), 25);
    assert_eq!(value["limits"]["top_files_limit"], 25);
    assert_eq!(value["limits"]["top_files_total"], 30);
    assert_eq!(value["limits"]["top_files_truncated"], true);
    Ok(())
}

#[test]
fn markdown_renders_summary_table_and_top_gaps() {
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(md.contains("# ripr repo exposure report"));
    assert!(md.contains("## Summary"));
    assert!(md.contains("| seams_total | 1 |"));
    assert!(md.contains("| weakly_gripped | 1 |"));
    assert!(md.contains("## Top gaps"));
    assert!(md.contains("predicate_boundary"));
    assert!(md.contains("amount >= discount_threshold"));
    assert!(md.contains("discount_threshold (equality boundary)"));
}

fn top_gap_heading(md: &str) -> &str {
    md.lines()
        .find(|line| line.starts_with("### "))
        .unwrap_or("")
}

#[test]
fn markdown_top_gap_heading_puts_the_path_in_a_code_span() {
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    let heading = top_gap_heading(&md);
    assert_eq!(
        heading,
        format!(
            "### {}:{} {}",
            code_span("src/pricing.rs"),
            42,
            "predicate_boundary",
        ),
        "ordinary path must be a code span in the heading, like owner:\n{md}"
    );
    assert!(
        md.contains(&format!(
            "- owner: {}\n",
            code_span("pricing::discounted_total")
        )),
        "owner line remains a code span:\n{md}"
    );
    assert_ne!(
        heading,
        format!("### {}", code_span("src/pricing.rs:42 predicate_boundary")),
        "line and kind stay outside the path span:\n{md}"
    );
    assert_ne!(
        heading, "### src/pricing.rs:42 predicate_boundary",
        "bare path in the heading lets Markdown parse the file name:\n{md}"
    );
}

#[test]
fn markdown_top_gap_heading_code_span_holds_link_emphasis_and_backticks() {
    // Unix-legal name reachable through #[path]: inner backtick, emphasis,
    // and a Markdown link. #4473's inline_prose leaves [y](z) and * live
    // in a heading; wrapping the path in code_span (same owner as owner:)
    // is the heading-only fix (#4605).
    let path = "src/a|b`x]*[y](z).rs";
    let md = render_repo_exposure_md(
        &[classified_at(
            path,
            "odd::owner",
            2,
            SeamGripClass::WeaklyGripped,
        )],
        None,
        None,
        None,
    );
    let heading = top_gap_heading(&md);
    let expected = format!("### {}:{} {}", code_span(path), 2, "predicate_boundary");
    assert_eq!(
        heading, expected,
        "odd path must use the owner-line code-span fence:\n{md}"
    );
    assert_ne!(
        heading,
        format!("### {path}:2 predicate_boundary"),
        "bare [y](z) and * in the heading render as a link and emphasis:\n{md}"
    );
    assert_ne!(
        heading,
        format!("### {}:2 predicate_boundary", inline_prose_literal(path)),
        "literal-markup neutralization is not this heading's contract:\n{md}"
    );
    assert!(
        md.contains(&format!("- owner: {}\n", code_span("odd::owner"))),
        "owner line stays a code span for the odd owner too:\n{md}"
    );
}

#[test]
fn markdown_explains_when_inventory_is_empty() {
    let md = render_repo_exposure_md(&[], None, None, None);
    assert!(md.contains("repo seam inventory is empty"));
}

#[test]
fn markdown_explains_when_no_headline_gaps() {
    // A classification record with no headline-eligible class leaves
    // the Top gaps section empty.
    let mut entry = weakly_gripped_classified();
    entry.class = SeamGripClass::StronglyGripped;
    let md = render_repo_exposure_md(&[entry], None, None, None);
    assert!(md.contains("No headline-eligible seams"));
}

#[test]
fn markdown_uses_static_exposure_vocabulary() {
    // Pin seam evidence framing strings; the repo-wide
    // check-static-language gate enforces forbidden-token absence.
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(md.contains("ripr repo exposure report"));
    assert!(md.contains("Runtime confirmation"));
    assert!(md.contains("cargo-mutants"));
}

#[test]
fn markdown_emits_ts_guidance_section_when_ts_workspace_and_empty_seams() {
    let guidance = ts_guidance(5);
    let md = render_repo_exposure_md(&[], None, Some(&guidance), None);
    assert!(
        md.contains("typescript_diff_first"),
        "guidance category missing in:\n{md}"
    );
    assert!(
        md.contains("run 'ripr check' or") && !md.contains("--base origin/main"),
        "repair route missing in:\n{md}"
    );
    assert!(
        md.contains("ts_file_count: 5"),
        "ts_file_count missing in:\n{md}"
    );
    assert!(
        md.contains("TypeScript readiness (preview, advisory)"),
        "readiness card missing in:\n{md}"
    );
    assert!(
        md.contains("| source files | 4 |"),
        "source file count missing in:\n{md}"
    );
    assert!(
        md.contains("| package confidence | high |"),
        "package confidence missing in:\n{md}"
    );
    assert!(
        md.contains("| runner status | resolved |"),
        "runner status missing in:\n{md}"
    );
    // Must also contain the empty seams message
    assert!(
        md.contains("repo seam inventory is empty"),
        "empty seam message missing in:\n{md}"
    );
    // Must not use forbidden static-language words
    // ripr-allow: static-language: test guard checks that the prohibited term does not appear in rendered output
    assert!(!md.contains("untested"), "forbidden word 'untested': {md}"); // ripr-allow: static-language: guard string in test, not in output
    // ripr-allow: static-language: test guard checks that the prohibited term does not appear in rendered output
    assert!(!md.contains("proven"), "forbidden word 'proven': {md}"); // ripr-allow: static-language: guard string in test, not in output
}

#[test]
fn markdown_emits_python_guidance_when_python_workspace_and_empty_seams() {
    let guidance = PythonRepoExposureGuidance {
        python_file_count: 3,
    };
    let md = render_repo_exposure_md(&[], None, None, Some(&guidance));
    assert!(md.contains("python_diff_first"), "{md}");
    assert!(md.contains("python_file_count: 3"), "{md}");
    assert!(md.contains("does not render Python findings"), "{md}");
    assert!(md.contains("repo seam inventory is empty"), "{md}");
    assert!(!md.contains("typescript_diff_first"), "{md}");
    // ripr-allow: static-language: test guard checks that the prohibited term does not appear in rendered output
    assert!(!md.contains("untested"), "{md}"); // ripr-allow: static-language: guard string in test, not in output
    // ripr-allow: static-language: test guard checks that the prohibited term does not appear in rendered output
    assert!(!md.contains("proven"), "{md}"); // ripr-allow: static-language: guard string in test, not in output
}

#[test]
fn markdown_does_not_emit_ts_guidance_when_rust_seams_present() {
    // When seams exist (Rust workspace), guidance must not fire.
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(
        !md.contains("typescript_diff_first"),
        "guidance must not appear for Rust workspace: {md}"
    );
}

#[test]
fn markdown_discloses_seam_limit_when_cap_fires() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let info = SeamLimitInfo {
        analyzed: 5,
        total: 1000,
        source: SeamLimitSource::Default,
    };
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], Some(&info), None, None);
    assert!(
        md.contains("Partial scan"),
        "partial scan disclosure missing in:\n{md}"
    );
    assert!(
        md.contains("analyzed 5 of 1000 seams"),
        "seam counts missing in:\n{md}"
    );
    assert!(
        md.contains("seam_limit_applied"),
        "seam_limit_applied token missing in:\n{md}"
    );
    assert!(
        md.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT"),
        "control env var missing in:\n{md}"
    );
    assert!(
        md.contains("## Limitations"),
        "Limitations section header missing in:\n{md}"
    );
}

#[test]
fn markdown_does_not_disclose_seam_limit_when_no_cap_fires() {
    // Fail-closed: no limit_info → no partial-scan line.
    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(
        !md.contains("Partial scan"),
        "partial scan must not appear without a real cap: {md}"
    );
    assert!(
        !md.contains("seam_limit_applied"),
        "seam_limit_applied must not appear without a real cap: {md}"
    );
}

#[test]
fn markdown_discloses_seam_limit_configured_source() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let info = SeamLimitInfo {
        analyzed: 3,
        total: 500,
        source: SeamLimitSource::Configured,
    };
    let md = render_repo_exposure_md(&[], Some(&info), None, None);
    assert!(
        md.contains("Partial scan"),
        "partial scan disclosure missing in:\n{md}"
    );
    assert!(
        md.contains("analyzed 3 of 500 seams"),
        "seam counts missing in:\n{md}"
    );
}

#[test]
fn empty_markdown_report_names_a_next_step() {
    let md = render_repo_exposure_md(&[], None, None, None);
    assert!(md.contains("No classified seams."), "{md}");
    assert!(
        md.ends_with(REPO_EXPOSURE_EMPTY_NEXT_STEP),
        "empty report must end with a next step: {md}"
    );
    assert!(md.contains("ripr doctor --root <DIR>"), "{md}");
    // A non-empty report does not carry the empty-report next step.
    let populated = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(!populated.contains("Nothing was found to analyze"));
}

#[test]
fn seam_limit_hint_names_a_runnable_check_command() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    for source in [SeamLimitSource::Default, SeamLimitSource::Configured] {
        let info = SeamLimitInfo {
            analyzed: 3,
            total: 500,
            source,
        };
        for rendered in [
            render_repo_exposure_md(&[], Some(&info), None, None),
            render_repo_exposure_json(&[], Some(&info), None, None),
        ] {
            assert!(
                rendered.contains("`ripr check --base <REV>` (or `ripr check --diff <PATH>`)"),
                "hint must be runnable: {rendered}"
            );
            assert!(
                !rendered.contains("`ripr check --diff`"),
                "--diff without PATH is not runnable: {rendered}"
            );
        }
    }
}

#[test]
fn given_repo_exposure_related_tests_when_rendered_then_relation_reason_and_confidence_are_present()
{
    // Both JSON and Markdown emit the relation_reason +
    // relation_confidence fields per related test. Pinned by
    // schema bump 0.1 → 0.2.
    let json = render_repo_exposure_json(&[weakly_gripped_classified()], None, None, None);
    assert!(
        json.contains("\"relation_reason\": \"direct_owner_call\""),
        "JSON missing relation_reason: {json}"
    );
    assert!(
        json.contains("\"relation_confidence\": \"high\""),
        "JSON missing relation_confidence: {json}"
    );

    let md = render_repo_exposure_md(&[weakly_gripped_classified()], None, None, None);
    assert!(
        md.contains("direct_owner_call"),
        "Markdown missing direct_owner_call tag: {md}"
    );
    assert!(md.contains("high"), "Markdown missing confidence tag: {md}");
}

#[test]
fn repo_exposure_json_normalizes_seam_and_related_test_paths() -> Result<(), String> {
    let mut classified = classified_at(
        r"crates\faultline-app\src\lib.rs",
        "faultline_app::calculate",
        7,
        SeamGripClass::WeaklyGripped,
    );
    std::sync::Arc::make_mut(&mut classified.evidence.related_tests[0]).file =
        std::path::PathBuf::from(r"crates\faultline-app\tests\integration.rs");
    std::sync::Arc::make_mut(&mut classified.evidence.related_tests[0]).test_target = Some(
        crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
            "below_threshold_has_no_discount",
            std::path::Path::new(r"crates\faultline-app\tests\integration.rs"),
            5,
        ),
    );

    let json = render_repo_exposure_json(&[classified], None, None, None);
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("parse repo exposure JSON failed: {err}\n{json}"))?;
    let seam = value["seams"]
        .as_array()
        .and_then(|seams| seams.first())
        .ok_or_else(|| format!("repo exposure JSON missing first seam: {value}"))?;
    let seam_file = seam["file"]
        .as_str()
        .ok_or_else(|| format!("seam file is not a string: {seam}"))?;
    let related_file = seam["related_tests"][0]["file"]
        .as_str()
        .ok_or_else(|| format!("related test file is not a string: {seam}"))?;

    // A backslash is a separator on Windows and a file-name byte, spelled
    // `%5C`, on Unix (#15908).
    let host = |path: &str| {
        if cfg!(unix) {
            path.replace('/', "%5C")
        } else {
            path.to_string()
        }
    };
    if seam_file != host("crates/faultline-app/src/lib.rs") {
        return Err(format!("seam file must use the host spelling: {seam_file}"));
    }
    if related_file != host("crates/faultline-app/tests/integration.rs") {
        return Err(format!(
            "related test file must use the host spelling: {related_file}"
        ));
    }
    Ok(())
}

#[test]
fn given_repo_exposure_related_tests_when_helper_owner_call_then_additive_reason_is_emitted() {
    let mut classified = weakly_gripped_classified();
    std::sync::Arc::make_mut(&mut classified.evidence.related_tests[0]).relation_reason =
        crate::analysis::test_grip_evidence::RelationReason::HelperOwnerCall;

    let json = render_repo_exposure_json(&[classified.clone()], None, None, None);
    assert!(
        json.contains("\"relation_reason\": \"helper_owner_call\""),
        "JSON missing helper_owner_call relation_reason: {json}"
    );

    let md = render_repo_exposure_md(&[classified], None, None, None);
    assert!(
        md.contains("helper_owner_call"),
        "Markdown missing helper_owner_call tag: {md}"
    );
}

fn byte_bound_corpus() -> Vec<ClassifiedSeam> {
    (0..6)
        .map(|idx| {
            classified_at(
                &format!("src/f{idx}.rs"),
                &format!("f{idx}::gate"),
                idx + 1,
                SeamGripClass::Ungripped,
            )
        })
        .collect()
}

fn render_bounded(
    classified: &[ClassifiedSeam],
    limit: Option<RepoExposureLimit<'_>>,
    bound: Option<&RepoExposureByteBound>,
) -> Result<serde_json::Value, String> {
    let json =
        render_repo_exposure_json_bounded(classified, limit, None, None, None, bound, &[], None);
    serde_json::from_str(&json).map_err(|err| format!("bounded JSON did not parse: {err}"))
}

fn seam_files(document: &serde_json::Value) -> Vec<String> {
    document["seams"]
        .as_array()
        .map(|seams| {
            seams
                .iter()
                .filter_map(|seam| seam["file"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn byte_bound_cuts_seams_and_discloses_the_cut_in_the_document() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let canonical_gaps = canonical_gap_identities(&classified);
    let one = render_seam_json(&classified[0], &canonical_gaps, None.into())
        .0
        .len();
    // Room for exactly three entries.
    let budget = one * 3 + one / 2;
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((budget, SeamLimitSource::Configured)),
        |_| false,
        &[],
        None,
    )
    .ok_or("six entries over a three-entry budget must be cut")?;
    assert_eq!(bound.rendered(), 3);
    assert_eq!(bound.total, 6);
    assert!(bound.bytes <= budget, "{} > {budget}", bound.bytes);

    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(document["run_status"], REPO_EXPOSURE_BYTE_BOUND_RUN_STATUS);
    assert_eq!(document["seams"].as_array().map(Vec::len), Some(3));
    // The file's own metrics describe the file's own seams.
    assert_eq!(document["metrics"]["seams_total"], 3);
    assert!(
        document.get("artifact").is_none(),
        "a bounded document must carry no comparable identity: {document}"
    );
    let entry = &document["limitations"][0];
    assert_eq!(entry["category"], "pilot_repo_exposure_byte_bound_applied");
    assert_eq!(entry["seams_rendered"], 3);
    assert_eq!(entry["seams_total"], 6);
    assert_eq!(entry["seam_bytes_rendered"], bound.bytes);
    assert_eq!(entry["byte_budget"], budget);
    assert_eq!(entry["limit_source"], "configured");
    assert_eq!(entry["control"], "RIPR_PILOT_REPO_EXPOSURE_BYTES");
    assert!(
        entry["repair_route"]
            .as_str()
            .is_some_and(|route| route.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0")),
        "{entry}"
    );
    // Without `keep`, the cut is the inventory-order prefix.
    assert_eq!(
        seam_files(&document),
        ["src/f0.rs", "src/f1.rs", "src/f2.rs"]
    );
    Ok(())
}

#[test]
fn byte_bound_that_fits_changes_nothing() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let unbounded = render_repo_exposure_json_with_limit(&classified, None, None, None, None);
    // Exactly the entries' total: nothing is cut, so no bound exists and
    // the document is byte-identical to the unbounded one.
    let canonical_gaps = canonical_gap_identities(&classified);
    let total: usize = classified
        .iter()
        .map(|entry| {
            render_seam_json(entry, &canonical_gaps, None.into())
                .0
                .len()
        })
        .sum::<usize>()
        + (classified.len() - 1) * SEAM_SEPARATOR_BYTES;
    for budget in [Some((total, SeamLimitSource::Default)), None] {
        let bound = bound_repo_exposure_seams(&classified, budget, |_| false, &[], None);
        assert_eq!(bound, None);
        assert_eq!(
            render_repo_exposure_json_bounded(
                &classified,
                None,
                None,
                None,
                None,
                bound.as_ref(),
                &[],
                None
            ),
            unbounded
        );
    }
    let document: serde_json::Value =
        serde_json::from_str(&unbounded).map_err(|err| err.to_string())?;
    assert_eq!(document["run_status"], "complete");
    assert!(document.get("limitations").is_none(), "{document}");
    Ok(())
}

#[test]
fn byte_bound_keeps_the_current_change_seams_first() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let canonical_gaps = canonical_gap_identities(&classified);
    let one = render_seam_json(&classified[0], &canonical_gaps, None.into())
        .0
        .len();
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 2 + one / 2, SeamLimitSource::Default)),
        |entry| entry.seam.file().ends_with("f5.rs"),
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f0.rs", "src/f5.rs"]);
    assert_eq!(document["limitations"][0]["limit_source"], "default");
    Ok(())
}

#[test]
fn byte_bound_overflow_in_the_keep_group_ends_selection_for_both_groups() -> Result<(), String> {
    // f0, f1 are kept-group seams; f2.. are the rest. The budget fits one
    // kept seam but not both. The first overflow stops everything: the
    // smaller-or-equal rest seams must not fill leftover budget.
    let classified = byte_bound_corpus();
    let canonical_gaps = canonical_gap_identities(&classified);
    let one = render_seam_json(&classified[0], &canonical_gaps, None.into())
        .0
        .len();
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 3 / 2, SeamLimitSource::Configured)),
        |entry| {
            let file = entry.seam.file();
            file.ends_with("f0.rs") || file.ends_with("f1.rs")
        },
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f0.rs"]);
    Ok(())
}

/// The corpus with seam `big` replaced by one whose rendered entry is
/// larger than any test budget, so it can never fit.
fn corpus_with_oversized(big: usize) -> Vec<ClassifiedSeam> {
    let mut classified = byte_bound_corpus();
    classified[big] = classified_at(
        &format!("src/f{big}.rs"),
        &format!("f{big}::{}", "x".repeat(40_000)),
        big + 1,
        SeamGripClass::Ungripped,
    );
    classified
}

fn one_entry_bytes(classified: &[ClassifiedSeam]) -> usize {
    render_seam_json(
        &classified[0],
        &canonical_gap_identities(classified),
        None.into(),
    )
    .0
    .len()
}

/// #12151: an oversized seam in the middle of the current-change group is
/// skipped and counted, and the later current-change seam is kept. Negative
/// experiments: the pre-fix `break` keeps only `f0`; dropping the
/// stop-after-a-skipped-group rule lets the rest group fill the leftover.
#[test]
fn byte_bound_skips_an_oversized_seam_without_starving_later_ones_or_crossing_groups()
-> Result<(), String> {
    let classified = corpus_with_oversized(1);
    let one = one_entry_bytes(&classified);
    let budget = one * 7 / 2;
    let canonical_gaps = canonical_gap_identities(&classified);
    let big = render_seam_json(&classified[1], &canonical_gaps, None.into())
        .0
        .len();
    assert!(big > budget, "fixture: seam 1 must exceed the budget");
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((budget, SeamLimitSource::Configured)),
        |entry| {
            let file = entry.seam.file();
            file.ends_with("f0.rs") || file.ends_with("f1.rs") || file.ends_with("f2.rs")
        },
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    // f3 would still fit, but it is lower priority than the skipped seam.
    assert_eq!(seam_files(&document), ["src/f0.rs", "src/f2.rs"]);
    assert_eq!(bound.skipped_over_budget, 1);
    let entry = &document["limitations"][0];
    assert_eq!(entry["seams_rendered"], 2);
    assert_eq!(entry["seams_total"], 6);
    assert_eq!(entry["seams_skipped_over_budget"], 1);

    // Discriminating negative: with no oversized seam nothing is skipped,
    // and the rest group fills the budget.
    let plain = byte_bound_corpus();
    let bound = bound_repo_exposure_seams(
        &plain,
        Some((one * 7 / 2, SeamLimitSource::Configured)),
        |entry| entry.seam.file().ends_with("f0.rs"),
        &[],
        None,
    )
    .ok_or("must be cut")?;
    assert_eq!(bound.skipped_over_budget, 0);
    assert_eq!(bound.rendered(), 3);
    Ok(())
}

/// #12152: after the current change, the cut keeps seams by pilot rank,
/// not inventory order, and still writes the kept seams in inventory
/// order. Negative experiments: ignoring `ranked` keeps `f0`; writing in
/// rank order would list `f5` before `f4`.
#[test]
fn byte_bound_keeps_the_top_ranked_seam_even_when_it_is_last_in_inventory() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let ranked = [&classified[5], &classified[4]];
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 3 / 2, SeamLimitSource::Default)),
        |_| false,
        &ranked,
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f5.rs"]);
    assert_eq!(
        document["limitations"][0]["selection_order"],
        "current_change_then_pilot_rank_then_inventory"
    );

    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &ranked,
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f4.rs", "src/f5.rs"]);

    // The current change still leads the ranking.
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 3 / 2, SeamLimitSource::Default)),
        |entry| entry.seam.file().ends_with("f2.rs"),
        &ranked,
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f2.rs"]);

    // An oversized top-ranked seam is skipped, the next ranked seam is
    // kept, and the unranked seams behind them are not reached.
    let classified = corpus_with_oversized(5);
    let one = one_entry_bytes(&classified);
    let ranked = [&classified[5], &classified[4]];
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &ranked,
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(seam_files(&document), ["src/f4.rs"]);
    assert_eq!(bound.skipped_over_budget, 1);
    Ok(())
}

/// #12153: a bounded document names the population its `metrics` count
/// and carries the true total beside the kept count; an unbounded one is
/// unchanged.
#[test]
fn byte_bounded_metrics_name_their_population_and_the_true_total() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(document["metrics"]["seams_total"], 2);
    assert_eq!(document["metrics"]["population"], "byte_bound_kept_seams");
    assert_eq!(document["metrics"]["population_seams_total"], 6);

    let unbounded = render_bounded(&classified, None, None)?;
    assert!(unbounded["metrics"].get("population").is_none());
    assert!(unbounded["metrics"].get("population_seams_total").is_none());
    Ok(())
}

/// #12153: `SeamJsons` indexes `prefix` by position in `order`. Narrowing
/// to a subset must not keep the full set's prerendered entries, or
/// position 0 of the subset would render seam 0. Negative experiment:
/// setting `order` without clearing `prefix` writes `f0` for `f3`.
#[test]
fn seam_jsons_subset_never_serves_a_stale_prefix_entry() {
    let classified = byte_bound_corpus();
    let mut seams = SeamJsons::new(&classified, usize::MAX, None.into());
    assert_eq!(seams.prefix.len(), classified.len(), "fixture: prerendered");
    seams.restrict_to(&[3]);
    assert!(seams.prefix.is_empty());
    let rendered = seams.with_entry(0, str::to_string);
    assert!(rendered.contains("src/f3.rs"), "{rendered}");
    assert!(!rendered.contains("src/f0.rs"), "{rendered}");
}

#[test]
fn byte_bound_counts_the_separators_the_writer_adds_at_the_exact_threshold() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let canonical_gaps = canonical_gap_identities(&classified);
    let sizes: Vec<usize> = classified
        .iter()
        .map(|entry| {
            render_seam_json(entry, &canonical_gaps, None.into())
                .0
                .len()
        })
        .collect();
    let three = sizes[..3].iter().sum::<usize>() + 2 * SEAM_SEPARATOR_BYTES;
    for (budget, expect) in [(three, 3usize), (three - 1, 2)] {
        let bound = bound_repo_exposure_seams(
            &classified,
            Some((budget, SeamLimitSource::Configured)),
            |_| false,
            &[],
            None,
        )
        .ok_or("must be cut")?;
        assert_eq!(bound.rendered(), expect, "budget {budget}");
        assert!(bound.bytes <= budget);
        let document = render_bounded(&classified, None, Some(&bound))?;
        assert_eq!(document["seams"].as_array().map(Vec::len), Some(expect));
        let written: usize = bound.kept.iter().map(|i| sizes[*i]).sum::<usize>()
            + (expect - 1) * SEAM_SEPARATOR_BYTES;
        assert_eq!(written, bound.bytes);
    }
    Ok(())
}

#[test]
fn byte_bounded_predicate_reads_status_or_category_and_nothing_else() {
    use serde_json::json;
    assert!(is_byte_bounded_repo_exposure(
        &json!({"run_status": "limited_repo_exposure_bytes"})
    ));
    assert!(is_byte_bounded_repo_exposure(&json!({
        "run_status": "seam_limit_applied",
        "limitations": [{"category": "pilot_repo_exposure_byte_bound_applied"}]
    })));
    assert!(!is_byte_bounded_repo_exposure(&json!({
        "run_status": "seam_limit_applied",
        "limitations": [{"category": "pilot_seam_budget_applied"}]
    })));
    assert!(!is_byte_bounded_repo_exposure(
        &json!({"run_status": "complete"})
    ));
}

/// #12150: the seam-cut predicate reads what the writer really emits for
/// each limit shape, and nothing else. Negative experiments: matching on
/// `run_status` alone would flag a declined-files document; dropping the
/// category arm would lose the control name for `Both`.
#[test]
fn seam_limit_cut_controls_read_the_written_documents() -> Result<(), String> {
    let classified = vec![weakly_gripped_classified()];
    let info = SeamLimitInfo {
        analyzed: 1,
        total: 3,
        source: SeamLimitSource::Default,
    };
    let controls = |limit: Option<RepoExposureLimit<'_>>| -> Result<Vec<&'static str>, String> {
        let json = render_repo_exposure_json_with_limit(&classified, limit, None, None, None);
        let document: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
        Ok(seam_limit_cut_controls(&document))
    };
    assert_eq!(
        controls(Some(RepoExposureLimit::Inventory(&info)))?,
        vec!["RIPR_REPO_EXPOSURE_SEAM_LIMIT"]
    );
    assert_eq!(
        controls(Some(RepoExposureLimit::PilotBudget(&info)))?,
        vec!["RIPR_PILOT_SEAM_BUDGET"]
    );
    assert_eq!(
        controls(Some(RepoExposureLimit::Both(&info, &info)))?,
        vec!["RIPR_PILOT_SEAM_BUDGET", "RIPR_REPO_EXPOSURE_SEAM_LIMIT"]
    );
    // Discriminating negatives: an uncut document and a declined-files one.
    assert!(controls(None)?.is_empty());
    let declined = serde_json::json!({
        "run_status": "limited_declined_files",
        "limitations": [{"category": "rust_files_declined"}]
    });
    assert!(seam_limit_cut_controls(&declined).is_empty());
    // A cut file whose limitation entry is missing is still a cut.
    assert_eq!(
        seam_limit_cut_controls(&serde_json::json!({"run_status": "seam_limit_applied"})).len(),
        2
    );
    Ok(())
}

/// #12247: pilot seam budget, inventory seam limit, and byte bound all cut
/// the same document, for three-control refusal tests.
pub(crate) fn three_cuts_document_from_writer() -> Result<String, String> {
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("fixture: byte bound must cut")?;
    let info = SeamLimitInfo {
        analyzed: 6,
        total: 9,
        source: SeamLimitSource::Default,
    };
    Ok(render_repo_exposure_json_bounded(
        &classified,
        Some(RepoExposureLimit::Both(&info, &info)),
        None,
        None,
        None,
        Some(&bound),
        &[],
        None,
    ))
}

/// #12226: a document the real writer cut both ways (pilot seam budget and
/// byte bound), for the consumer refusal tests.
pub(crate) fn both_cuts_document_from_writer() -> Result<String, String> {
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("fixture: byte bound must cut")?;
    let info = SeamLimitInfo {
        analyzed: 6,
        total: 9,
        source: SeamLimitSource::Default,
    };
    Ok(render_repo_exposure_json_bounded(
        &classified,
        Some(RepoExposureLimit::PilotBudget(&info)),
        None,
        None,
        None,
        Some(&bound),
        &[],
        None,
    ))
}

/// #12226: the control list for a both-cuts file leads with the byte
/// budget and adds every seam control the real writer emitted; a byte-only
/// and a seam-only document are told apart by the caller's two predicates.
#[test]
fn both_cuts_document_lists_the_byte_and_seam_controls() -> Result<(), String> {
    let json = both_cuts_document_from_writer()?;
    let document: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert!(
        is_byte_bounded_repo_exposure(&document),
        "fixture: byte cut"
    );
    let seam_cut = seam_limit_cut_controls(&document);
    assert_eq!(
        seam_cut,
        vec!["RIPR_PILOT_SEAM_BUDGET"],
        "fixture: seam cut"
    );
    assert_eq!(
        byte_and_seam_cut_controls(&seam_cut),
        vec!["RIPR_PILOT_REPO_EXPOSURE_BYTES", "RIPR_PILOT_SEAM_BUDGET"]
    );
    // Negative: a byte-only document has no seam cut to add.
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let byte_only = render_bounded(&classified, None, Some(&bound))?;
    assert!(is_byte_bounded_repo_exposure(&byte_only));
    assert!(seam_limit_cut_controls(&byte_only).is_empty());
    Ok(())
}

/// #12247: when the pilot byte budget, both seam limits, and the byte bound
/// all cut, the shared control list and repair route name every control once.
#[test]
fn three_cuts_document_lists_every_control() -> Result<(), String> {
    let json = three_cuts_document_from_writer()?;
    let document: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert!(
        is_byte_bounded_repo_exposure(&document),
        "fixture: byte cut"
    );
    let seam_cut = seam_limit_cut_controls(&document);
    assert_eq!(
        seam_cut,
        vec!["RIPR_PILOT_SEAM_BUDGET", "RIPR_REPO_EXPOSURE_SEAM_LIMIT"],
        "fixture: both seam limits in limitations[] order"
    );
    let controls = byte_and_seam_cut_controls(&seam_cut);
    assert_eq!(
        controls,
        vec![
            "RIPR_PILOT_REPO_EXPOSURE_BYTES",
            "RIPR_PILOT_SEAM_BUDGET",
            "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
        ]
    );
    let repair = seam_limit_cut_repair(&controls);
    assert!(
        repair.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{repair}"
    );
    assert!(repair.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{repair}");
    assert!(
        repair.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT=0"),
        "{repair}"
    );
    // Regression: byte-only cut still yields the single-control message path.
    let classified = byte_bound_corpus();
    let one = one_entry_bytes(&classified);
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((one * 5 / 2, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let byte_only = render_bounded(&classified, None, Some(&bound))?;
    assert!(seam_limit_cut_controls(&byte_only).is_empty());
    assert_eq!(
        byte_and_seam_cut_controls(&[]),
        vec!["RIPR_PILOT_REPO_EXPOSURE_BYTES"]
    );
    // Seam-only cut must not pull in the pilot byte env via byte_and_seam_cut_controls.
    let seam_only = render_repo_exposure_json_with_limit(
        &byte_bound_corpus(),
        Some(RepoExposureLimit::Both(
            &SeamLimitInfo {
                analyzed: 6,
                total: 9,
                source: SeamLimitSource::Default,
            },
            &SeamLimitInfo {
                analyzed: 6,
                total: 9,
                source: SeamLimitSource::Default,
            },
        )),
        None,
        None,
        None,
    );
    let seam_only_doc: Value = serde_json::from_str(&seam_only).map_err(|err| err.to_string())?;
    assert!(!is_byte_bounded_repo_exposure(&seam_only_doc));
    let seam_only_cut = seam_limit_cut_controls(&seam_only_doc);
    assert_eq!(
        seam_only_cut,
        vec!["RIPR_PILOT_SEAM_BUDGET", "RIPR_REPO_EXPOSURE_SEAM_LIMIT"]
    );
    Ok(())
}

#[test]
fn byte_bound_zero_budget_keeps_no_seam_and_still_discloses() -> Result<(), String> {
    let classified = byte_bound_corpus();
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((1, SeamLimitSource::Configured)),
        |_| false,
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(&classified, None, Some(&bound))?;
    assert_eq!(document["seams"].as_array().map(Vec::len), Some(0));
    assert_eq!(document["limitations"][0]["seams_rendered"], 0);
    assert_eq!(document["run_status"], REPO_EXPOSURE_BYTE_BOUND_RUN_STATUS);
    Ok(())
}

#[test]
fn byte_bound_keeps_the_seam_limit_status_and_adds_its_own_entry() -> Result<(), String> {
    use crate::analysis::SeamLimitInfo;
    let classified = byte_bound_corpus();
    let info = SeamLimitInfo {
        analyzed: 6,
        total: 60,
        source: SeamLimitSource::Default,
    };
    let bound = bound_repo_exposure_seams(
        &classified,
        Some((1, SeamLimitSource::Default)),
        |_| false,
        &[],
        None,
    )
    .ok_or("must be cut")?;
    let document = render_bounded(
        &classified,
        Some(RepoExposureLimit::PilotBudget(&info)),
        Some(&bound),
    )?;
    assert_eq!(document["run_status"], "seam_limit_applied");
    let categories: Vec<&str> = document["limitations"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry["category"].as_str())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        categories,
        [
            "pilot_seam_budget_applied",
            "pilot_repo_exposure_byte_bound_applied"
        ]
    );
    Ok(())
}

#[test]
fn pilot_repo_exposure_byte_budget_resolves_default_configured_and_opt_out() {
    use std::env::VarError::NotPresent;
    assert_eq!(
        pilot_repo_exposure_byte_budget_from_env(Err(NotPresent)),
        Ok(Some((
            DEFAULT_PILOT_REPO_EXPOSURE_BYTES,
            SeamLimitSource::Default
        )))
    );
    assert_eq!(
        pilot_repo_exposure_byte_budget_from_env(Ok("4096".to_string())),
        Ok(Some((4096, SeamLimitSource::Configured)))
    );
    assert_eq!(
        pilot_repo_exposure_byte_budget_from_env(Ok("0".to_string())),
        Ok(None)
    );
    for invalid in ["many", "-1", "+0", "00", "", "1.5"] {
        assert!(
            pilot_repo_exposure_byte_budget_from_env(Ok(invalid.to_string()))
                .is_err_and(|error| error.starts_with("RIPR_PILOT_REPO_EXPOSURE_BYTES `")),
            "`{invalid}` must fail closed, not fall back to a default or the opt-out"
        );
    }
}

#[test]
fn path_scoped_limitation_does_not_discredit_readable_seams() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
    };
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "Restore read access.")?,
    )
    .with_path("src/locked.rs")?;
    let markdown = render_repo_exposure_md_with_limit(&[], None, None, None, None, &[limitation]);
    assert!(
        markdown.contains("`src/locked.rs` was skipped"),
        "{markdown}"
    );
    assert!(
        markdown.contains("the remaining seams were classified normally"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("the shared test-evidence pass failed"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("every seam carries opaque stand-in evidence"),
        "{markdown}"
    );
    Ok(())
}

/// #23777: the shared scope check every repository-wide reader calls. A
/// document with no `scope` member predates the field and is the repository;
/// `repo` is the repository; `seam_file` and any other value are refused with
/// a next step, naming the file when the document names one.
#[test]
fn require_repo_scope_admits_only_the_repository() -> Result<(), String> {
    require_repo_scope(&serde_json::json!({"seams": []}), "x")?;
    require_repo_scope(&serde_json::json!({"scope": "repo", "seams": []}), "x")?;
    // A null `scope_file` names no file, as the `agent verify` validator
    // reads it.
    require_repo_scope(
        &serde_json::json!({"scope": "repo", "scope_file": null, "seams": []}),
        "x",
    )?;
    require_repo_scope(&serde_json::json!({"scope_file": null, "seams": []}), "x")?;
    for (document, names) in [
        (
            serde_json::json!({"scope": "seam_file", "scope_file": "src/a.rs"}),
            "covers only the seams of `src/a.rs`",
        ),
        (
            serde_json::json!({"scope": "seam_file"}),
            "covers only the seams of `an unnamed file`",
        ),
        (
            serde_json::json!({"scope": "crate"}),
            "declares scope \"crate\"",
        ),
        (serde_json::json!({"scope": 7}), "declares scope 7"),
        // A `repo` document names no file; one that does is not a scope
        // `agent verify` accepts either.
        (
            serde_json::json!({"scope": "repo", "scope_file": "src/a.rs"}),
            "declares scope \"repo\" with a `scope_file`",
        ),
        (
            serde_json::json!({"scope_file": "src/a.rs"}),
            "declares scope none with a `scope_file`",
        ),
    ] {
        let Err(refusal) = require_repo_scope(&document, "the count would be one file's") else {
            return Err(format!("{document} must be refused"));
        };
        if !refusal.contains(names)
            || !refusal.contains("so the count would be one file's; next step:")
            // The step must work where these documents come from: a plain
            // check there writes a seam-limited file the readers refuse too.
            || !refusal.contains("`RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`")
        {
            return Err(format!("{document}: {refusal}"));
        }
    }
    Ok(())
}
