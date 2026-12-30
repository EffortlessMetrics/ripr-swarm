//! RIPR-SPEC-0456, rule 4 (#21669).
//! Exercise producer parsing, the real diff join, and all three report outputs.
//! Only the analyzer response is supplied here. In particular, we never build
//! a Record with the class that the report is supposed to select.
use super::*;
use synthetic_diff::{
    DEFAULT_MAX_MUTANTS, LanguageProfile, MutationSource, PYTHON, RUST, TYPESCRIPT, score_mutants,
};

fn assert_diff_headings(md: &str, title: &str) {
    // Both tables belong to the route, before the separate genre sections.
    let mut headings = md
        .lines()
        .skip_while(|line| !line.starts_with(title))
        .skip(1)
        .filter(|line| line.starts_with('#'));
    assert_eq!(headings.next(), Some("### Strict join by class and owner"));
    assert_eq!(headings.next(), Some("### Best class on the mutated lines"));
}

fn check(path: &str, line: u64, tokens: &[&str]) -> Value {
    json!({
        "analysis_outcome": {"analysis_complete": true},
        "findings": tokens.iter().map(|token| json!({
            "classification": token, "probe": {"file": path, "line": line, "owner": "f"}
        })).collect::<Vec<_>>()
    })
}

fn run(
    profile: LanguageProfile,
    (sources, tool): (Vec<MutationSource>, Value),
    max_mutants: usize,
    checks: Vec<Value>,
) -> Result<RepoRun, String> {
    let read = |file: &str| {
        sources
            .iter()
            .find(|s| s.path == file)
            .map(|s| s.source.clone())
    };
    let mut checks = checks.into_iter();
    let scored = score_mutants(
        &profile,
        &sources,
        &read,
        &mut |_, edit| {
            assert!(!edit.diff.is_empty());
            checks
                .next()
                .ok_or_else(|| synthetic_diff::CheckError::Fatal("unexpected check".into()))
        },
        max_mutants,
    )?;
    assert!(checks.next().is_none(), "missing check");
    let mut repo = repo_run(scored.records);
    repo.language = if profile.language == "rust" {
        RUST_DIFF_MODE
    } else {
        profile.language
    }
    .into();
    repo.synthetic =
        Some(json!({"agreement_method": synthetic_diff::AGREEMENT_METHOD, "mutation_tool": tool}));
    Ok(repo)
}

#[test]
fn rust_missed_mixed_mutant_stays_ambiguous_but_shows_the_false_credit() -> Result<(), String> {
    let mutants = json!([{
        "file": "src/lib.rs", "name": "replace wrapper", "genre": "FnValue",
        "span": {"start": {"line": 2, "column": 5}},
        "diff": "--- src/lib.rs\n+++ replace wrapper\n@@ -1,3 +1,3 @@\n fn f() -> String {\n-    g()\n+    String::new()\n }\n"
    }]);
    let outcomes = json!({"outcomes": [
        {"scenario": {"Mutant": {"name": "replace wrapper"}}, "summary": "MissedMutant"}
    ]});
    let sources = cargo_mutants_diff::rust_mutation_sources(&mutants, &outcomes, &|_| {
        Some("fn f() -> String {\n    g()\n}\n".into())
    });
    let document = check("./src/lib.rs", 2, &["weakly_exposed", "exposed", "exposed"]);
    let diff = run(
        RUST,
        (sources, json!({"name":"cargo-mutants"})),
        DEFAULT_MAX_MUTANTS,
        vec![document],
    )?;
    let span = repo_run(vec![span_join_record("strongly_gripped", "missed")]);
    let repos = [span, diff];
    let report = build_report(&repos, 1, "ripr test");
    let section = &report[RUST_DIFF_MODE_SECTION];
    assert_eq!(section["records_total"], 1);
    assert_eq!(section["excluded"], json!({"ambiguous_verdict": 1}));
    assert_eq!(section["canonical_precise"], 0);
    assert_eq!(
        section["scored_families"]["claims_discriminator"]["mutants_scored"],
        0
    );
    assert_eq!(
        report["recall_of_missed"]["by_language"][RUST_DIFF_MODE]["missed_total"],
        1
    );
    assert_eq!(report["recall_of_missed"]["missed_total"], 1);
    assert!(report.get("synthetic_diff_verdict").is_none());
    assert_eq!(
        section["best_class"]["exposed_on_missed"],
        json!({
            "missed_with_exposed": 1, "mutants_with_exposed": 1, "missed_total": 1, "share_of_exposed": 1.0
        })
    );
    let rows = records_jsonl(&repos)
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| err.to_string())?;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].get("best_class").is_none());
    assert_eq!(rows[1]["disposition"], "ambiguous_verdict");
    assert_eq!(rows[1]["verdict_token"], "");
    assert_eq!(rows[1]["best_class"], "exposed");
    assert_eq!(rows[1]["outcome"], "missed");
    let md = spot_check_markdown(&report);
    assert_diff_headings(&md, "## Rust diff-mode verdicts");
    assert!(md.contains("| `ambiguous_verdict` | 1 |"));
    assert!(md.contains("| `exposed` | 0 | 1 |"));
    Ok(())
}

#[test]
fn stryker_counts_mutants_once_and_keeps_both_denominators() -> Result<(), String> {
    const PATH: &str = "a.ts";
    const CAUGHT: &str = "Killed"; // ripr-allow: static-language: Stryker status
    const MISSED: &str = "Survived"; // ripr-allow: static-language: Stryker status
    // Different mutants can share a line. Duplicate findings on one mutant
    // do not increase either count, even when the owners differ.
    let at = |tokens: &[&str]| check(PATH, 1, tokens);
    let mut owners = at(&["exposed", "exposed"]);
    owners["findings"][1]["probe"]["owner"] = json!("g");
    let mut elsewhere = check(PATH, 2, &["exposed"]);
    elsewhere["findings"] = json!([
        elsewhere["findings"][0],
        check("other.ts", 1, &["exposed"])["findings"][0]
    ]);
    let mut incomplete = at(&["exposed"]);
    incomplete["analysis_outcome"]["analysis_complete"] = json!(false);
    let cases = [
        ("NoCoverage", at(&["weakly_exposed", "exposed", "exposed"])),
        (CAUGHT, at(&["exposed", "exposed"])),
        (CAUGHT, at(&["exposed", "static_unknown"])),
        (MISSED, at(&["exposed"])),
        (CAUGHT, owners),
        (MISSED, elsewhere),
        (MISSED, at(&["static_unknown"])),
        (MISSED, incomplete),
        (CAUGHT, at(&["no_static_path", "infection_unknown"])),
        (CAUGHT, at(&["propagation_unknown", "weakly_exposed"])),
        (CAUGHT, at(&["no_static_path", "reachable_unrevealed"])),
        (MISSED, at(&["future_class"])),
    ];
    // A producer status outside the supported outcomes must never run a check.
    let mutants = cases
        .iter()
        .map(|(status, _)| *status)
        .chain(["Unexpected"])
        .enumerate()
        .map(|(i, status)| {
            json!({
                "id": format!("{i:02}"), "mutatorName": "NumberLiteral", "status": status,
                "replacement": (i+1).to_string(),
                "location": {"start": {"line": 1, "column": 11}, "end": {"line": 1, "column": 12}}
            })
        })
        .collect::<Vec<_>>();
    let parsed = stryker::parse_stryker_report(&json!({
        "files": {"a.ts": {"source": "const a = 0;\n", "mutants": mutants}}
    }))?;
    // The cap selects only the first mutant. Other misses remain in the
    // runtime population, with no class to add to the exposed denominator.
    let sampled = run(TYPESCRIPT, parsed.clone(), 1, vec![cases[0].1.clone()])?;
    let capped = build_report(&[sampled], 1, "ripr test");
    let limited = &capped["synthetic_diff_verdict"]["best_class"];
    assert_eq!(
        limited["excluded"],
        json!({"over_mutant_cap":11, "unscoreable_outcome":1})
    );
    assert_eq!(
        limited["exposed_on_missed"],
        json!({
            "missed_with_exposed":1, "mutants_with_exposed":1, "missed_total":6, "share_of_exposed":1.0
        })
    );

    let ts = run(
        TYPESCRIPT,
        parsed,
        DEFAULT_MAX_MUTANTS,
        cases.into_iter().map(|(_, doc)| doc).collect(),
    )?;
    let report = build_report(&[ts], 1, "ripr test");
    let section = &report["synthetic_diff_verdict"];
    assert_eq!(section["records_total"], 13);
    assert_eq!(section["canonical_precise"], 4);
    assert_eq!(section["excluded"]["ambiguous_verdict"], 6);
    assert_eq!(
        section["verdict_tokens_by_outcome"]["future_class"]["missed"],
        1
    );
    assert_eq!(
        section["verdict_tokens_by_outcome"]["exposed"],
        json!({"caught":1, "missed":1})
    );
    assert_eq!(
        section["scored_families"]["claims_discriminator"]["mutants_scored"],
        2
    );
    assert_eq!(
        report["recall_of_missed"]["by_language"]["typescript"]["missed_total"],
        6
    );
    let best = &section["best_class"];
    assert_eq!(best["classified"], 9);
    assert_eq!(best["from_ambiguous_verdict"], 6);
    assert_eq!(
        best["excluded"],
        json!({
            "analysis_incomplete":1, "no_finding_on_mutated_lines":1,
            "unscoreable_outcome":1, "unrecognized_classification":1
        })
    );
    assert_eq!(
        best["verdict_tokens_by_outcome"],
        json!({
            "exposed":{"caught":3,"missed":2}, "static_unknown":{"missed":1},
            "infection_unknown":{"caught":1}, "weakly_exposed":{"caught":1},
            "reachable_unrevealed":{"caught":1}
        })
    );
    assert_eq!(
        best["exposed_on_missed"],
        json!({
            "missed_with_exposed":2, "mutants_with_exposed":5, "missed_total":6, "share_of_exposed":0.4
        })
    );
    let md = spot_check_markdown(&report);
    assert_diff_headings(&md, "## Synthetic-diff verdicts");
    assert!(md.contains("with any `exposed` finding is 2 of 5 (40.0%)."));
    assert!(md.contains(
        "**Records with outcome `missed` in this section** 6 (including those without a class)."
    ));
    assert!(md.contains(concat!(
        "| Static class | Caught | Missed |\n| --- | --- | --- |\n",
        "| `exposed` | 3 | 2 |\n",
        "| `weakly_exposed` | 1 | 0 |\n",
        "| `infection_unknown` | 1 | 0 |\n",
        "| `propagation_unknown` | 0 | 0 |\n",
        "| `static_unknown` | 0 | 1 |\n",
        "| `reachable_unrevealed` | 1 | 0 |\n",
        "| `no_static_path` | 0 | 0 |\n"
    )));
    Ok(())
}

const PY_SOURCE: &str = "def f(x):\n    return x > 1\n";
const PY_DIFF: &str =
    "--- m.py\n+++ m.py\n@@ -1,2 +1,2 @@\n def f(x):\n-    return x > 1\n+    return x < 1\n";
const PY_MISSED: &str = "survived"; // ripr-allow: static-language: Python mutation tool status

#[test]
fn mutmut_keeps_missing_diffs_outside_both_views() -> Result<(), String> {
    // The raw status is the same for all three rows. The adapter records
    // one as missed, one without a diff and one as unlocatable.
    let stale = PY_DIFF.replace("return x > 1", "return x > 42");
    let dump = [PY_DIFF, "", &stale]
        .iter()
        .enumerate()
        .map(|(i, diff)| {
            json!({"name":format!("m.x_f__mutmut_{i}"),"status":PY_MISSED,"diff":diff}).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = mutmut::parse_mutmut_dump(&dump, &|_| Some(PY_SOURCE.into()), None)?;
    let doc = check("m.py", 2, &["no_static_path", "exposed"]);
    let repo = run(PYTHON, parsed, DEFAULT_MAX_MUTANTS, vec![doc])?;
    let report = build_report(&[repo], 1, "ripr test");
    assert_eq!(
        report["repos"][0]["mutation_tool"]["records_without_diff"][PY_MISSED],
        1
    );
    assert_eq!(report["repos"][0]["mutation_tool"]["records"], 3);
    let section = &report["synthetic_diff_verdict"];
    assert_eq!(section["records_total"], 2);
    assert_eq!(
        section["excluded"],
        json!({"ambiguous_verdict":1, "unscoreable_outcome":1})
    );
    assert_eq!(
        section["outcomes_by_disposition_and_grip_class"]["unscoreable_outcome"]["no_joined_seam"]
            ["unlocatable_diff"],
        1
    );
    assert_eq!(
        section["best_class"]["excluded"],
        json!({"unscoreable_outcome":1})
    );
    assert_eq!(
        section["best_class"]["exposed_on_missed"],
        json!({
            "missed_with_exposed":1, "mutants_with_exposed":1, "missed_total":1, "share_of_exposed":1.0
        })
    );
    Ok(())
}

#[test]
fn cosmic_ray_preserves_unknowns_and_limits_without_an_exposed_denominator() -> Result<(), String> {
    let dump = ["<", ">="].iter().enumerate().map(|(i, op)| json!([
        {"job_id": i.to_string(), "mutations":[{"module_path":"m.py","operator_name":"Replace",
            "start_pos":[2,13], "end_pos":[2,14]}]},
        {"worker_outcome":"normal", "test_outcome":PY_MISSED, "diff":PY_DIFF.replace("x <",&format!("x {op}"))}
    ]).to_string()).collect::<Vec<_>>().join("\n");
    let parsed = cosmic_ray::parse_cosmic_ray_dump(&dump, &|_| Some(PY_SOURCE.into()), None)?;
    let mut limited = check("m.py", 2, &["no_static_path"]);
    limited["findings"][0]["stop_reasons"] = json!(["transitive_reach_unresolved"]);
    let mixed = check("m.py", 2, &["static_unknown", "propagation_unknown"]);
    let repo = run(PYTHON, parsed, DEFAULT_MAX_MUTANTS, vec![limited, mixed])?;
    let report = build_report(&[repo], 1, "ripr test");
    let section = &report["synthetic_diff_verdict"];
    assert_eq!(section["excluded"]["python_transitive_reach_unresolved"], 1);
    let best = &section["best_class"];
    assert_eq!(
        best["excluded"],
        json!({"python_transitive_reach_unresolved":1})
    );
    assert_eq!(
        best["verdict_tokens_by_outcome"],
        json!({"propagation_unknown":{"missed":1}})
    );
    assert_eq!(
        best["exposed_on_missed"],
        json!({
            "missed_with_exposed":0, "mutants_with_exposed":0, "missed_total":2, "share_of_exposed":null
        })
    );
    assert!(spot_check_markdown(&report).contains("with any `exposed` finding is n/a"));
    Ok(())
}
