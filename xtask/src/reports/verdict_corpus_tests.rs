use super::*;
use serde_json::json;

fn finding(class: &str, line: u64, currentness: &str) -> Value {
    json!({
        "classification": class,
        "source_currentness": currentness,
        "probe": {"file": "./src/lib.rs", "line": line},
        "related_tests_total": 1,
        "related_tests": [{"name": "t"}],
        "ripr": {"reach": {"state": "yes"}, "discriminate": {"state": "no"}},
    })
}

fn anchor() -> Anchor {
    Anchor {
        file: "src/lib.rs".to_string(),
        line: 10,
    }
}

fn repo_corpus_dir() -> PathBuf {
    crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR)
}

#[test]
fn score_follows_the_truth_table_in_both_error_directions() {
    use Outcome::*;
    use TruthState::*;
    use Verdict::*;
    let table = [
        (Discriminated, Credited, Ideal),
        (Discriminated, Limited, Abstained),
        (Discriminated, Silent, Abstained),
        (Discriminated, Gap, FalseActionable),
        (NotDiscriminated, Gap, Ideal),
        (NotDiscriminated, Limited, Abstained),
        (NotDiscriminated, Credited, FalseExposed),
        (NotDiscriminated, Silent, FalseSilent),
        (PartiallyDiscriminated, Gap, Ideal),
        (PartiallyDiscriminated, Limited, Abstained),
        (PartiallyDiscriminated, Credited, FalseExposed),
        (PartiallyDiscriminated, Silent, FalseSilent),
    ];
    for (truth, observed, expected) in table {
        assert_eq!(score(truth, observed), expected, "{truth:?} x {observed:?}");
    }
}

#[test]
fn finding_verdict_mirrors_triage_classes_and_named_limits() {
    assert_eq!(
        finding_verdict(&finding("exposed", 10, "candidate_current")),
        Verdict::Credited
    );
    assert_eq!(
        finding_verdict(&finding("weakly_exposed", 10, "candidate_current")),
        Verdict::Gap
    );
    assert_eq!(
        finding_verdict(&finding("reachable_unrevealed", 10, "candidate_current")),
        Verdict::Gap
    );
    for class in [
        "no_static_path",
        "infection_unknown",
        "propagation_unknown",
        "static_unknown",
    ] {
        assert_eq!(
            finding_verdict(&finding(class, 10, "candidate_current")),
            Verdict::Limited
        );
    }
    // A producer-named limitation keeps a reachable_unrevealed class limited.
    let mut limited = finding("reachable_unrevealed", 10, "candidate_current");
    limited["static_limit_kind"] = json!("rust_integration_public_api_path_unresolved");
    assert_eq!(finding_verdict(&limited), Verdict::Limited);
    let mut null_limit = finding("reachable_unrevealed", 10, "candidate_current");
    null_limit["static_limit_kind"] = Value::Null;
    assert_eq!(finding_verdict(&null_limit), Verdict::Gap);
}

#[test]
fn anchored_findings_keep_only_candidate_current_findings_on_the_anchor() {
    let check = json!({"findings": [
        finding("exposed", 10, "candidate_current"),
        finding("reachable_unrevealed", 10, "base_deleted"),
        finding("reachable_unrevealed", 11, "candidate_current"),
    ]});
    let anchored = anchored_findings(&check, &anchor(), None, false);
    assert_eq!(anchored.len(), 1);
    assert_eq!(case_verdict(&anchored), Verdict::Credited);
    let other = Anchor {
        file: "src/other.rs".to_string(),
        line: 10,
    };
    assert_eq!(
        case_verdict(&anchored_findings(&check, &other, None, false)),
        Verdict::Silent
    );
}

#[test]
fn opted_in_rows_distinguish_named_limits_and_missing_discriminators() -> Result<(), String> {
    let mut case = load_corpus(&python_corpus_dir())?
        .cases
        .into_iter()
        .find(|case| case.case_id == "py-spec0201-ex02-same-class-name-from-other-module")
        .ok_or("missing Python silent control")?;
    case.anchor = anchor();
    let project = |case: &Case, findings: Value| {
        case_row(
            case,
            SubjectOrigin::Authored,
            &json!({"findings": findings}),
            None,
            &BTreeSet::new(),
        )
        .map(|row| json!(row))
    };
    let silent = finding("no_static_path", 10, "candidate_current");
    let mut named = silent.clone();
    named["static_limit_kind"] = json!("python_transitive_reach_unresolved");
    let mut stale = named.clone();
    stale["source_currentness"] = json!("base_deleted");
    let mut other = named.clone();
    other["probe"]["line"] = json!(11);
    let empty = project(&case, json!([silent, stale, other]))?;
    let limited = project(&case, json!([named, named]))?;
    assert_eq!(empty["observed_verdict"], limited["observed_verdict"]);
    assert_eq!(
        empty["observed_classifications"],
        limited["observed_classifications"]
    );
    assert_eq!(empty["observed_evidence"]["static_limit_kinds"], json!([]));
    assert_eq!(
        limited["observed_evidence"]["static_limit_kinds"],
        json!(["python_transitive_reach_unresolved"])
    );

    let mut route = finding("weakly_exposed", 10, "candidate_current");
    route["activation"] = json!({"missing_discriminators": [
        {"value": "response.status_code == 422"}, {"value": "body == 'expired'"}
    ]});
    let gap = project(&case, json!([route, route]))?;
    assert_eq!(
        gap["observed_evidence"]["missing_discriminators"],
        json!(["body == 'expired'", "response.status_code == 422"])
    );
    case.record_evidence = false;
    let legacy = project(&case, json!([route]))?;
    assert!(legacy.get("observed_evidence").is_none());
    Ok(())
}

#[test]
fn reach_evidence_keeps_each_state_with_its_claim_and_count() -> Result<(), String> {
    let mut limited = finding("static_unknown", 10, "candidate_current");
    limited["ripr"]["reach"] = json!({"state": "unknown", "summary": "may be reached"});
    limited["related_tests_total"] = json!(0);
    let mut direct = finding("exposed", 10, "candidate_current");
    direct["ripr"]["reach"]["summary"] = json!("one direct call");
    let observations = observed_reach(&[&direct, &limited, &limited])?;
    assert_eq!(observations.len(), 2);
    direct["ripr"]["reach"]["summary"] = json!("may be reached");
    limited["ripr"]["reach"]["summary"] = json!("one direct call");
    assert_ne!(observations, observed_reach(&[&direct, &limited])?);
    limited["ripr"]["reach"]["summary"] = Value::Null;
    assert_eq!(
        observed_reach(&[&limited]).err().as_deref(),
        Some("anchored finding lacks reach evidence at /ripr/reach/summary")
    );
    Ok(())
}

#[test]
fn declared_binding_reads_only_a_let_declaration() {
    assert_eq!(
        declared_binding("    let end = input.rfind(delim).map_or(0, |i| i);"),
        Some("end".to_string())
    );
    assert_eq!(
        declared_binding("let mut total_cents: u64 = 0;"),
        Some("total_cents".to_string())
    );
    assert_eq!(declared_binding("    end == 0"), None);
    assert_eq!(declared_binding("    letter = 1;"), None);
    assert_eq!(declared_binding("let (a, b) = pair;"), None);
    assert_eq!(declared_binding("let Some(x) = maybe;"), None);
    assert_eq!(declared_binding("let Point { x, y } = p;"), None);
    assert_eq!(declared_binding("let ref x = y;"), None);
    assert_eq!(declared_binding("let r#type = 1;"), None);
}

#[test]
fn retarget_relation_matches_an_initializer_containing_backticks() {
    let relation = "binding_predicate_relation: changed binding `cut` initializer `input.find('`')` -> `input.rfind('`')` flows into predicate operand at line 13";
    assert!(is_anchor_relation(
        relation,
        "    let cut = input.rfind('`');",
        "cut"
    ));
    assert!(!is_anchor_relation(
        relation,
        "    let cut = input.find('`');",
        "cut"
    ));
    assert!(!is_anchor_relation(
        relation,
        "    let cut = input.rfind('`');",
        "end"
    ));
    // Only the declaration's own initializer counts, not text after a later
    // `=` inside it.
    let tail_eq = "binding_predicate_relation: changed binding `ok` initializer `b` flows into predicate operand at line 13";
    assert!(!is_anchor_relation(tail_eq, "    let ok = a == b;", "ok"));
    assert_eq!(let_initializer("let ok = a == b"), Some("a == b"));
    assert_eq!(let_initializer("let x: Vec<u8> = g()"), Some("g()"));
    assert_eq!(let_initializer("let x = |a| a >= 1"), Some("|a| a >= 1"));
    assert_eq!(
        let_initializer("let it: Box<dyn Iterator<Item = u32>> = b()"),
        Some("b()")
    );
    assert_eq!(let_initializer("let f: fn(u8) -> u8 = g"), Some("g"));
    assert_eq!(
        let_initializer("let end: Option<usize>=Some(text.len())"),
        Some("Some(text.len())")
    );
    assert_eq!(let_initializer("let x: Vec<Vec<u8>>= v"), Some("v"));
    assert_eq!(let_initializer("let ok = a <= b"), Some("a <= b"));
    // #12118: the changed-`let` suffix does not break anchor matching.
    let suffixed = "binding_predicate_relation: changed binding `cut` initializer `input.find('`')` -> `input.rfind('`')` flows into predicate operand at line 13 (changed `let cut` declared at line 9)";
    assert!(is_anchor_relation(
        suffixed,
        "    let cut = input.rfind('`');",
        "cut"
    ));
    // Without a distinct old initializer the relation names the new one alone.
    let single = "binding_predicate_relation: changed binding `cut` initializer `input.rfind('`')` flows into predicate operand at line 13";
    assert!(is_anchor_relation(
        single,
        "    let cut = input.rfind('`');",
        "cut"
    ));
    assert!(!is_anchor_relation(
        single,
        "    let cut = input.find('`');",
        "cut"
    ));
}

#[test]
fn anchored_findings_follow_a_retarget_only_for_the_anchor_binding() {
    let relation = "binding_predicate_relation: changed binding `end` initializer `a.find(d)` -> `a.rfind(d)` flows into predicate operand at line 13";
    let anchor_line = "    let end = a.rfind(d);";
    let mut retargeted = finding("weakly_exposed", 13, "candidate_current");
    retargeted["evidence"] = json!([relation]);
    let mut other_binding = finding("exposed", 14, "candidate_current");
    other_binding["evidence"] = json!([
        "binding_predicate_relation: changed binding `start` initializer `a` -> `b` flows into predicate operand at line 14"
    ]);
    let mut other_file = finding("exposed", 13, "candidate_current");
    other_file["evidence"] = json!([relation]);
    other_file["probe"]["file"] = json!("src/other.rs");
    let check = json!({"findings": [retargeted, other_binding, other_file]});
    // Without a `let` anchor the anchor line alone counts, and nothing sits
    // there.
    assert!(anchored_findings(&check, &anchor(), None, false).is_empty());
    assert!(anchored_findings(&check, &anchor(), Some("    end == 0"), false).is_empty());
    // A same-named `let` elsewhere in the diff has another initializer.
    assert!(anchored_findings(&check, &anchor(), Some("    let end = a.len();"), false).is_empty());
    let followed = anchored_findings(&check, &anchor(), Some(anchor_line), false);
    assert_eq!(followed.len(), 1, "{followed:#?}");
    assert_eq!(
        followed[0].pointer("/probe/line").and_then(Value::as_u64),
        Some(13)
    );
    assert_eq!(case_verdict(&followed), Verdict::Gap);
}

#[test]
fn case_verdict_ranks_gap_over_credit_over_limit() {
    let gap = finding("weakly_exposed", 10, "candidate_current");
    let credit = finding("exposed", 10, "candidate_current");
    let limit = finding("static_unknown", 10, "candidate_current");
    assert_eq!(case_verdict(&[&credit, &gap, &limit]), Verdict::Gap);
    assert_eq!(case_verdict(&[&limit, &credit]), Verdict::Credited);
    assert_eq!(case_verdict(&[&limit]), Verdict::Limited);
    assert_eq!(case_verdict(&[]), Verdict::Silent);
}

#[test]
fn contradictions_flag_each_internal_inconsistency_and_pass_a_clean_finding() {
    let clean = finding("reachable_unrevealed", 10, "candidate_current");
    assert!(finding_contradictions(&clean).is_empty());

    let mut reach = clean.clone();
    reach["related_tests_total"] = json!(0);
    reach["related_tests"] = json!([]);
    assert_eq!(
        finding_contradictions(&reach),
        vec!["reach_yes_without_related_tests"]
    );

    let mut no_path = clean.clone();
    no_path["classification"] = json!("no_static_path");
    no_path["ripr"]["reach"]["state"] = json!("no");
    no_path["related_tests_total"] = json!(81);
    // Since #5424, examined proximity-linked tests are listed with why they
    // miss; that agrees with "no path". A calling test does not.
    no_path["related_tests"] = json!([
        {"name": "same_file", "relation_reason": "same_test_file", "miss": "no_call_path"},
        {"name": "seam", "relation_reason": "seam_callee_call", "miss": "no_call_path"},
    ]);
    assert!(finding_contradictions(&no_path).is_empty());
    no_path["related_tests"][1]["relation_reason"] = json!("direct_owner_call");
    assert_eq!(
        finding_contradictions(&no_path),
        vec!["no_static_path_with_related_tests"]
    );
    // #7531: a relation string ripr does not know fails closed.
    no_path["related_tests"][1]["relation_reason"] = json!("renamed_relation");
    assert_eq!(
        finding_contradictions(&no_path),
        vec!["no_static_path_with_related_tests"]
    );
    // #5335 / #7531: name, import and fixture affinity never reach, so a
    // `no_static_path` finding listing them is consistent.
    for relation in [
        "same_module",
        "weak_token_substring",
        "owner_named_test",
        "import_path_affinity",
        "fixture_owner_affinity",
    ] {
        no_path["related_tests"][1]["relation_reason"] = json!(relation);
        assert!(finding_contradictions(&no_path).is_empty(), "{relation}");
    }

    let mut exposed = clean.clone();
    exposed["classification"] = json!("exposed");
    assert_eq!(
        finding_contradictions(&exposed),
        vec!["exposed_without_discriminator"]
    );
    exposed["ripr"]["discriminate"]["state"] = json!("yes");
    assert!(finding_contradictions(&exposed).is_empty());

    let mut listed = clean;
    listed["related_tests"] = json!([{"name": "a"}, {"name": "b"}]);
    assert_eq!(
        finding_contradictions(&listed),
        vec!["related_tests_listed_exceed_total"]
    );
}

#[test]
fn summary_contradictions_compare_counts_with_the_findings_list() {
    let consistent = json!({
        "summary": {"findings": 1, "exposed": 0, "reachable_unrevealed": 1},
        "findings": [finding("reachable_unrevealed", 10, "candidate_current")],
    });
    assert!(summary_contradictions(&consistent).is_empty());
    let drifted = json!({
        "summary": {"findings": 2, "exposed": 1, "reachable_unrevealed": 1},
        "findings": [finding("reachable_unrevealed", 10, "candidate_current")],
    });
    assert_eq!(
        summary_contradictions(&drifted),
        vec![
            "summary_findings_count_mismatch".to_string(),
            "summary_exposed_count_mismatch".to_string()
        ]
    );
}

#[test]
fn ratio_text_is_fixed_precision_and_names_an_empty_denominator() {
    assert_eq!(ratio(3, 21).rate, "0.1429");
    assert_eq!(ratio(1, 3).rate, "0.3333");
    assert_eq!(ratio(2, 3).rate, "0.6667");
    assert_eq!(ratio(1, 1).rate, "1.0000");
    assert_eq!(ratio(0, 5).rate, "0.0000");
    assert_eq!(ratio(0, 0).rate, "n/a");
}

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,3 +2,3 @@ fn f() {\n one\n-    if n >= 100 {\n+    if n > 99 {\n three\n";

#[test]
fn apply_patch_rewrites_the_anchored_line_and_reports_it_as_added() -> Result<(), String> {
    let patches = parse_patch(PATCH)?;
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].path, "src/lib.rs");
    assert_eq!(patches[0].added_lines(), BTreeSet::from([3]));
    let original = "zero\none\n    if n >= 100 {\nthree\nfour\n";
    let patched = apply_patch(original, &patches[0])?;
    assert_eq!(patched, "zero\none\n    if n > 99 {\nthree\nfour\n");
    Ok(())
}

#[test]
fn apply_patch_refuses_drifted_context() -> Result<(), String> {
    let patches = parse_patch(PATCH)?;
    let drifted = "zero\none\n    if n >= 101 {\nthree\n";
    let error = apply_patch(drifted, &patches[0]).err().unwrap_or_default();
    assert!(
        error.contains("does not match the patch context"),
        "{error}"
    );
    Ok(())
}

#[test]
fn parse_patch_refuses_renames_and_empty_input() {
    let rename = "--- a/src/a.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-a\n+b\n";
    let rename_error = parse_patch(rename).err().unwrap_or_default();
    assert!(rename_error.contains("rename"), "{rename_error}");
    let empty_error = parse_patch("").err().unwrap_or_default();
    assert!(
        empty_error.contains("no `---`/`+++` file patches"),
        "{empty_error}"
    );
}

#[test]
fn parse_patch_holds_hunks_to_their_declared_counts_and_starts() {
    // A new start that does not follow from the old start would move the
    // anchor off the line the edit really adds.
    let shifted = PATCH.replace("+2,3 @@", "+52,3 @@");
    let shifted_error = parse_patch(&shifted).err().unwrap_or_default();
    assert!(
        shifted_error.contains("does not follow from old start 2"),
        "{shifted_error}"
    );
    // A truncated hunk is refused rather than applied partially.
    let truncated = PATCH.strip_suffix(" three\n").unwrap_or_default();
    let truncated_error = parse_patch(truncated).err().unwrap_or_default();
    assert!(
        truncated_error.contains("hunk ends early"),
        "{truncated_error}"
    );
    // Pure insertions and deletions cannot pin the anchor, so they are refused.
    let insertion = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -769,0 +820,1 @@\n+x\n";
    let insertion_error = parse_patch(insertion).err().unwrap_or_default();
    assert!(
        insertion_error.contains("only inserts or only deletes"),
        "{insertion_error}"
    );
    // A second file header is never swallowed as a removed line.
    let two_files = format!(
        "{}--- a/src/two.rs\n+++ b/src/two.rs\n@@ -1 +1 @@\n-x\n+y\n",
        PATCH
    );
    let patches = parse_patch(&two_files).unwrap_or_default();
    assert_eq!(
        patches.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        vec!["src/lib.rs", "src/two.rs"]
    );
}

#[test]
fn summary_contradictions_account_for_suppressed_findings() {
    let suppressed = json!({
        "summary": {"findings": 2, "reachable_unrevealed": 1, "exposed": 0, "suppressed_by_policy": 1},
        "findings": [
            finding("reachable_unrevealed", 10, "candidate_current"),
            finding("reachable_unrevealed", 11, "candidate_current"),
        ],
    });
    assert!(
        summary_contradictions(&suppressed).is_empty(),
        "{:?}",
        summary_contradictions(&suppressed)
    );
    let mut drifted = suppressed.clone();
    drifted["summary"]["suppressed_by_policy"] = json!(0);
    assert_eq!(
        summary_contradictions(&drifted),
        vec!["summary_suppression_count_mismatch".to_string()]
    );
}

#[test]
fn committed_corpus_is_valid_and_measures_both_error_directions() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let violations = validate(&corpus, &dir);
    assert!(violations.is_empty(), "{violations:#?}");
    assert!(
        corpus.cases.len() >= 20,
        "corpus shrank to {}",
        corpus.cases.len()
    );
    let subjects: BTreeSet<&str> = corpus
        .subjects
        .iter()
        .map(|s| s.subject_id.as_str())
        .collect();
    assert!(subjects.len() >= 5, "{subjects:?}");
    assert!(corpus.cases.iter().any(|c| c.hard_case.is_some()));
    // The serde 256-value loop is the named hard case this corpus exists to keep.
    assert!(
        corpus
            .cases
            .iter()
            .any(|c| c.case_id == "serde-format-u8-hundreds"
                && c.truth.state == TruthState::Discriminated)
    );
    Ok(())
}

/// Position of the first committed case matching `matches`, in assembled order.
fn case_index(matches: impl Fn(&Value) -> bool) -> Result<usize, String> {
    let raw = corpus_value(&repo_corpus_dir())?;
    raw["cases"]
        .as_array()
        .and_then(|cases| cases.iter().position(matches))
        .ok_or_else(|| "the committed corpus has no matching case".to_string())
}

fn tampered(edit: impl Fn(&mut Value)) -> Result<Vec<String>, String> {
    let dir = repo_corpus_dir();
    let mut raw = corpus_value(&dir)?;
    edit(&mut raw);
    let corpus: Corpus = serde_json::from_value(raw).map_err(|err| err.to_string())?;
    Ok(validate(&corpus, &dir))
}

#[test]
fn process_kill_requires_a_failed_command_without_a_failing_test() -> Result<(), String> {
    let dir = typescript_corpus_dir();
    let corpus: Corpus =
        serde_json::from_value(corpus_value(&dir)?).map_err(|err| err.to_string())?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.case_id == "jest-spec0246-ex09-async-foreach")
        .ok_or("missing async forEach control")?;
    let subject = corpus
        .subjects
        .iter()
        .find(|s| s.subject_id == case.subject_id)
        .ok_or("missing subject")?;
    assert_eq!(case.truth.mutants[0].kill_kind, Some(KillKind::Process));
    assert!(case_violations(case, subject, &dir).is_empty());
    let check = |kind, outcome, title: Option<&str>| {
        let mut case = case.clone();
        let mutant = &mut case.truth.mutants[0];
        mutant.kill_kind = kind;
        mutant.outcome = outcome;
        mutant.failing_test = title.map(str::to_owned);
        case_violations(&case, subject, &dir)
    };
    let failed = MutantOutcome::TestsFailed;
    assert!(check(Some(KillKind::Test), failed, Some("tickPrice")).is_empty());
    assert!(
        check(Some(KillKind::Process), failed, Some("tickPrice"))
            .iter()
            .any(|v| v.contains("must name one failing test"))
    );
    assert!(
        check(None, failed, None)
            .iter()
            .any(|v| v.contains("must name one failing test"))
    );
    assert!(
        check(Some(KillKind::Process), MutantOutcome::TestsPassed, None)
            .iter()
            .any(|v| v.contains("records a kill_kind"))
    );
    Ok(())
}

#[test]
fn validator_rejects_a_label_that_contradicts_its_mutant_outcomes() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["cases"][0]["truth"]["mutants"][0]["outcome"] = json!("tests_passed");
        raw["cases"][0]["truth"]["mutants"][0]["failing_test"] = Value::Null;
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("does not follow from")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_requires_a_replayable_mutated_line_that_changes_the_anchor() -> Result<(), String> {
    // The split layout assembles cases in file-name order, so locate the
    // serde case by id rather than by position.
    let i = case_index(|case| case["case_id"] == json!("serde-format-u8-hundreds"))?;
    let missing = tampered(|raw| {
        if let Some(mutant) = raw["cases"][i]["truth"]["mutants"][0].as_object_mut() {
            mutant.remove("mutated_line");
        }
    })?;
    assert!(
        missing.iter().any(|v| v.contains("has no mutated_line")),
        "{missing:#?}"
    );
    // The serde case edits `if n >= 100 {` to `if n > 99 {`; replaying that same
    // line is a mutant that changes nothing.
    let no_op = tampered(|raw| {
        raw["cases"][i]["truth"]["mutants"][0]["mutated_line"] = json!("if n > 99 {");
    })?;
    assert!(
        no_op
            .iter()
            .any(|v| v.contains("equals the edited anchor line")),
        "{no_op:#?}"
    );
    let listed = tampered(|raw| {
        raw["cases"][i]["truth"]["mutants"][0]["failing_test"] = json!("a, b (+3 more)");
    })?;
    assert!(
        listed.iter().any(|v| v.contains("is not one test name")),
        "{listed:#?}"
    );
    // Each half of the rule separately: an interior newline, and padding
    // that would slip a no-op past the trimmed-anchor comparison.
    for bad in ["if n > 100 {\nx", " if n > 99 {"] {
        let shaped = tampered(|raw| {
            raw["cases"][i]["truth"]["mutants"][0]["mutated_line"] = json!(bad);
        })?;
        assert!(
            shaped
                .iter()
                .any(|v| v.contains("must be one trimmed line")),
            "{bad:?}: {shaped:#?}"
        );
    }
    Ok(())
}

#[test]
fn validator_refuses_a_test_command_the_replay_cannot_run() -> Result<(), String> {
    for command in [
        "cargo test --manifest-path /elsewhere/Cargo.toml",
        "make test",
    ] {
        let refused = tampered(|raw| {
            raw["cases"][0]["truth"]["test_command"] = json!(command);
        })?;
        assert!(
            refused.iter().any(|v| v.contains("cannot be replayed")),
            "{command}: {refused:#?}"
        );
    }
    Ok(())
}

#[test]
fn validator_refuses_a_mutated_line_on_a_behavior_change() -> Result<(), String> {
    let index = case_index(|case| case["edit_kind"] == json!("behavior_change"))?;
    let violations = tampered(|raw| {
        raw["cases"][index]["truth"]["mutants"][0]["mutated_line"] = json!("x");
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("whose mutant is the edit itself")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_rejects_an_expected_verdict_outside_the_truth_table() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["cases"][0]["expected"]["ideal_verdict"] = json!("gap");
        raw["cases"][0]["expected"]["acceptable_verdicts"] = json!(["gap", "credited"]);
    })?;
    assert!(
        violations.iter().any(|v| v.contains("contradicts truth")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("drift from the truth table")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_rejects_a_retained_file_whose_digest_moved() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["subjects"][0]["retained_files"][0]["sha256"] = json!("0".repeat(64));
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("does not match its pinned sha256")),
        "{violations:#?}"
    );
    Ok(())
}

fn subject_by_id<'a>(raw: &'a mut Value, id: &str) -> Result<&'a mut Value, String> {
    raw["subjects"]
        .as_array_mut()
        .and_then(|subjects| {
            subjects
                .iter_mut()
                .find(|subject| subject["subject_id"] == json!(id))
        })
        .ok_or_else(|| format!("corpus has no subject `{id}`"))
}

#[test]
fn validator_rejects_a_tampered_retained_lockfile() -> Result<(), String> {
    let violations = tampered(|raw| {
        if let Ok(subject) = subject_by_id(raw, "authored-spec-confirm")
            && let Some(files) = subject["retained_files"].as_array_mut()
            && let Some(lock) = files.iter_mut().find(|file| file["path"] == "Cargo.lock")
        {
            lock["sha256"] = json!("0".repeat(64));
        }
    })?;
    assert!(
        violations.iter().any(|v| {
            v.contains("authored-spec-confirm")
                && v.contains("Cargo.lock")
                && v.contains("does not match its pinned sha256")
        }),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_requires_a_lockfile_on_authored_registry_subjects() -> Result<(), String> {
    let violations = tampered(|raw| {
        if let Ok(subject) = subject_by_id(raw, "authored-spec-confirm")
            && let Some(files) = subject["retained_files"].as_array_mut()
        {
            files.retain(|file| file["path"] != "Cargo.lock");
        }
    })?;
    assert!(
        violations.iter().any(|v| {
            v.contains("authored-spec-confirm")
                && v.contains("pins a registry crate")
                && v.contains("Cargo.lock")
        }),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn manifest_pins_registry_crate_reads_version_pins_not_path_deps() {
    assert_eq!(
        manifest_pins_registry_crate(
            "[package]\nname = \"confirm\"\n\n[dependencies]\nlog = \"=0.4.34\"\n"
        ),
        Ok(true)
    );
    assert_eq!(
        manifest_pins_registry_crate(
            "[dev-dependencies]\nassert_cmd = \"=2.2.2\"\nlibtest-mimic = \"=0.8.2\"\n"
        ),
        Ok(true)
    );
    assert_eq!(
        manifest_pins_registry_crate("[dependencies]\nlog = { version = \"=0.4.34\" }\n"),
        Ok(true)
    );
    assert_eq!(
        manifest_pins_registry_crate("[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n"),
        Ok(true)
    );
    assert_eq!(
        manifest_pins_registry_crate("[dependencies]\npricing = { path = \"../pricing\" }\n"),
        Ok(false)
    );
    assert_eq!(
        manifest_pins_registry_crate("[package]\nname = \"authored-pricing\"\n\n[dependencies]\n"),
        Ok(false)
    );
}

#[test]
fn manifest_pins_registry_crate_ignores_dotted_features_and_multiline_path_tables() {
    assert_eq!(
        manifest_pins_registry_crate("[dependencies.pricing]\nfeatures = [\"std\"]\n"),
        Ok(false)
    );
    assert_eq!(
        manifest_pins_registry_crate("[dependencies]\npricing = {\n  path = \"../pricing\"\n}\n"),
        Ok(false)
    );
    assert_eq!(
        manifest_pins_registry_crate(
            "[dependencies]\nfoo = { git = \"https://example.com/foo.git\" }\n"
        ),
        Ok(false)
    );
    assert_eq!(
        manifest_pins_registry_crate("[dependencies]\nfoo = { workspace = true }\n"),
        Ok(false)
    );
    assert_eq!(
        manifest_pins_registry_crate("[dependencies]\nfoo = { version = { workspace = true } }\n"),
        Ok(false)
    );
}

#[test]
fn manifest_pins_registry_crate_fails_closed_on_invalid_toml() {
    let result = manifest_pins_registry_crate("[dependencies\nlog = \"1\"\n");
    assert!(
        matches!(&result, Err(err) if err.contains("not valid TOML")),
        "unclosed table must not look like a non-pin: {result:?}"
    );
}

#[test]
fn validator_rejects_a_case_that_borrows_another_cases_diff() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["cases"][0]["diff"] = raw["cases"][1]["diff"].clone();
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("diff `cases/") && v.contains("` is not `cases/")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_rejects_an_anchor_the_diff_does_not_add() -> Result<(), String> {
    let violations = tampered(|raw| {
        let line = raw["cases"][0]["anchor"]["line"].as_u64().unwrap_or(0);
        raw["cases"][0]["anchor"]["line"] = json!(line + 1);
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("diff does not add line")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_rejects_ids_that_are_not_one_safe_path_segment() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["cases"][0]["case_id"] = json!("../escape");
        raw["subjects"][0]["subject_id"] = json!("a/b");
        raw["cases"][1]["case_id"] = json!(".cache");
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("case id `.cache` is not a single safe path segment")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("case id `../escape` is not a single safe path segment")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("subject id `a/b` is not a single safe path segment")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_rejects_a_diff_that_patches_an_unretained_path() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let mut raw = corpus_value(&dir)?;
    let case_diff = raw["cases"][0]["diff"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let original = read(&dir.join(&case_diff))?;
    let escape = "diff --git a/../../Cargo.toml b/../../Cargo.toml\n--- a/../../Cargo.toml\n+++ b/../../Cargo.toml\n@@ -1,1 +1,1 @@\n-[workspace]\n+[package]\n";
    let scratch =
        std::env::temp_dir().join(format!("verdict-corpus-escape-{}", std::process::id()));
    fs::create_dir_all(scratch.join("cases")).map_err(|err| err.to_string())?;
    fs::write(
        scratch.join("cases/escape.diff"),
        format!("{original}{escape}"),
    )
    .map_err(|err| err.to_string())?;
    raw["cases"][0]["diff"] = json!("cases/escape.diff");
    let corpus: Corpus = serde_json::from_value(raw).map_err(|err| err.to_string())?;
    let case = &corpus.cases[0];
    let subject = corpus
        .subjects
        .iter()
        .find(|s| s.subject_id == case.subject_id)
        .ok_or("subject")?;
    let violations = case_violations(case, subject, &scratch);
    let _ = fs::remove_dir_all(&scratch);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("diff patches `../../Cargo.toml`, which is unsafe or not retained")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn validator_requires_both_truth_directions() -> Result<(), String> {
    let violations = tampered(|raw| {
        if let Some(cases) = raw["cases"].as_array_mut() {
            cases.retain(|c| c["truth"]["state"] != json!("not_discriminated"));
        }
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("no `not_discriminated` case")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn checkout_module_path_oracle_is_described_as_same_file() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.case_id == "checkout-daily-limit-imported-const")
        .ok_or("missing checkout module-path boundary case")?;
    let source = read(&dir.join("subjects/authored-checkout/src/limits.rs.txt"))?;
    assert!(source.contains(
        "pub mod config {\n    pub const DAILY_LIMIT: u32 = 10;\n}\n\nuse config::DAILY_LIMIT;"
    ));
    assert!(source.contains("assert!(over_daily_limit(DAILY_LIMIT));"));
    assert!(source.contains("assert!(!over_daily_limit(DAILY_LIMIT - 1));"));

    // The descriptive contract is independent of the analyzer verdict.
    // Pin the rendered value literally: case and golden agreeing on the old
    // cross-file-looking label must not make this regression pass.
    let row = case_row(
        case,
        SubjectOrigin::Authored,
        &json!({"findings": []}),
        None,
        &BTreeSet::new(),
    )?;
    let rendered: Value =
        serde_json::from_str(&render_row_json(&row)?).map_err(|err| err.to_string())?;
    assert_eq!(
        rendered["test_shape"],
        json!("boundary_via_module_path_const")
    );
    let expected = parse_json(&dir.join("expected/rows/checkout-daily-limit-imported-const.json"))?;
    assert_eq!(
        expected["test_shape"],
        json!("boundary_via_module_path_const")
    );
    assert_eq!(expected["truth"], json!("discriminated"));
    assert_eq!(expected["observed_verdict"], json!("credited"));
    assert_eq!(case.subject_id, "authored-checkout");
    assert_eq!(case.truth.state, TruthState::Discriminated);
    Ok(())
}

#[test]
fn case_row_carries_sorted_unique_stop_reasons_from_anchored_findings() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.case_id == "checkout-daily-limit-imported-const")
        .ok_or("missing checkout module-path boundary case")?;
    let file = &case.anchor.file;
    let finding = |line, reasons: &[&str]| {
        json!({
            "probe": {"file": file, "line": line},
            "source_currentness": "candidate_current",
            "classification": "static_unknown",
            "stop_reasons": reasons,
            "evidence": [],
        })
    };
    let check = json!({"findings": [
        finding(case.anchor.line, &["transitive_reach_unresolved", "static_probe_unknown", "transitive_reach_unresolved"]),
        finding(case.anchor.line, &["fixture_opaque"]),
        finding(case.anchor.line + 1, &["proc_macro_opaque"]),
    ]});
    let row = case_row(
        case,
        SubjectOrigin::Authored,
        &check,
        None,
        &BTreeSet::new(),
    )?;
    assert_eq!(
        row.stop_reasons,
        [
            "fixture_opaque",
            "static_probe_unknown",
            "transitive_reach_unresolved"
        ]
    );
    Ok(())
}

#[test]
fn expected_report_rows_agree_with_corpus_labels() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let rows_dir = dir.join("expected").join(ROWS_DIR);
    let row_files = files_under(&rows_dir)?;
    assert_eq!(row_files.len(), corpus.cases.len(), "{row_files:?}");
    for case in &corpus.cases {
        let row: Value =
            serde_json::from_str(&read(&rows_dir.join(format!("{}.json", case.case_id)))?)
                .map_err(|err| err.to_string())?;
        assert_eq!(row["case_id"], json!(case.case_id));
        assert_eq!(row["truth"], json!(case.truth.state.as_str()));
        let observed: Verdict =
            serde_json::from_value(row["observed_verdict"].clone()).map_err(|e| e.to_string())?;
        assert_eq!(
            row["outcome"],
            json!(score(case.truth.state, observed).as_str()),
            "{}",
            case.case_id
        );
    }
    Ok(())
}

#[test]
fn build_report_counts_rates_over_the_right_denominators() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    // Every case observed as a gap: discriminated cases become false
    // actionable, the rest are ideal.
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .map(|case| {
            let mut f = finding(
                "weakly_exposed",
                case.anchor.line as u64,
                "candidate_current",
            );
            f["probe"]["file"] = json!(case.anchor.file);
            (case.case_id.clone(), json!({"findings": [f]}))
        })
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    let discriminated = corpus
        .cases
        .iter()
        .filter(|c| c.truth.state == TruthState::Discriminated)
        .count();
    assert_eq!(report.false_actionable_rate.numerator, discriminated);
    assert_eq!(report.false_actionable_rate.denominator, discriminated);
    assert_eq!(report.false_exposed_rate.numerator, 0);
    assert_eq!(report.false_verdict_rate.numerator, discriminated);
    assert_eq!(
        report.ideal_rate.numerator,
        corpus.cases.len() - discriminated
    );
    let missing = build_report(&corpus, &checks[1..], &BTreeMap::new(), &BTreeSet::new())
        .err()
        .unwrap_or_default();
    assert!(missing.contains("no ripr result for case"), "{missing}");
    Ok(())
}

#[test]
fn validator_holds_each_subject_origin_to_its_own_provenance() -> Result<(), String> {
    // An upstream subject must still name its pinned repository.
    let violations = tampered(|raw| {
        raw["subjects"][0]["upstream"] = Value::Null;
        raw["subjects"][0]["commit"] = Value::Null;
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("upstream is not an https URL")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("commit is not a 40-hex sha")),
        "{violations:#?}"
    );
    // An upstream excerpt relabeled as authored but still naming its
    // upstream repository is refused.
    let violations = tampered(|raw| {
        raw["subjects"][0]["origin"] = json!("authored");
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("names an upstream, commit or shared corpus entry")),
        "{violations:#?}"
    );
    // Authored code is this repository's code, under its license.
    let violations = tampered(|raw| {
        raw["subjects"][0]["origin"] = json!("authored");
        raw["subjects"][0]["license"] = json!("MIT");
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("license is not `MIT OR Apache-2.0`")),
        "{violations:#?}"
    );
    // A full relabel that drops the upstream fields still fails: authored ids
    // carry the `authored-` prefix and retain no LICENSE file. Renaming the
    // subject and every case that names it is the remaining route, and that
    // shows in review, not in this validator.
    let violations = tampered(|raw| {
        raw["subjects"][0]["origin"] = json!("authored");
        raw["subjects"][0]["upstream"] = Value::Null;
        raw["subjects"][0]["commit"] = Value::Null;
        raw["subjects"][0]["shared_corpus"] = Value::Null;
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("must be named `authored-<name>`")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("retains a LICENSE file")),
        "{violations:#?}"
    );
    // An upstream subject cannot take the authored prefix.
    let violations = tampered(|raw| {
        raw["subjects"][0]["subject_id"] = json!("authored-serde");
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("reserved for authored subjects")),
        "{violations:#?}"
    );
    // An unknown origin is a parse error, not a silent default.
    let unknown = tampered(|raw| {
        raw["subjects"][0]["origin"] = json!("borrowed");
    });
    assert!(unknown.is_err(), "{unknown:?}");
    Ok(())
}

#[test]
fn report_keeps_authored_rates_apart_from_upstream_rates() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let mut corpus = load_corpus(&dir)?;
    // Start from the upstream cases only, so the authored side holds exactly
    // the one case this test moves there.
    let upstream: BTreeSet<String> = corpus
        .subjects
        .iter()
        .filter(|s| s.origin == SubjectOrigin::Upstream)
        .map(|s| s.subject_id.clone())
        .collect();
    corpus.cases.retain(|c| upstream.contains(&c.subject_id));
    // Cases load in file-name order; move a discriminated one to the front.
    let Some(at) = corpus
        .cases
        .iter()
        .position(|c| c.truth.state == TruthState::Discriminated)
    else {
        return Err("committed corpus has no discriminated upstream case".to_string());
    };
    corpus.cases.swap(0, at);
    let first = corpus.cases[0].clone();
    // One discriminated case moves to an authored subject; every case is
    // observed as a gap, so it is false actionable on the authored side only.
    let mut authored_subject = corpus
        .subjects
        .iter()
        .find(|s| s.subject_id == first.subject_id)
        .cloned()
        .ok_or("first case has no subject")?;
    authored_subject.subject_id = "authored-probe".to_string();
    authored_subject.origin = SubjectOrigin::Authored;
    corpus.subjects.push(authored_subject);
    corpus.cases[0].subject_id = "authored-probe".to_string();
    assert_eq!(corpus.cases[0].truth.state, TruthState::Discriminated);
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .map(|case| {
            let mut f = finding(
                "weakly_exposed",
                case.anchor.line as u64,
                "candidate_current",
            );
            f["probe"]["file"] = json!(case.anchor.file);
            (case.case_id.clone(), json!({"findings": [f]}))
        })
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    let authored = report
        .by_origin
        .get("authored")
        .ok_or("no authored rates")?;
    let upstream = report
        .by_origin
        .get("upstream")
        .ok_or("no upstream rates")?;
    assert_eq!(authored.cases_total, 1);
    assert_eq!(
        (
            authored.false_actionable_rate.numerator,
            authored.false_actionable_rate.denominator
        ),
        (1, 1)
    );
    assert_eq!(upstream.cases_total, corpus.cases.len() - 1);
    assert_eq!(
        upstream.false_actionable_rate.numerator + authored.false_actionable_rate.numerator,
        report.false_actionable_rate.numerator
    );
    assert_eq!(report.rows[0].origin, SubjectOrigin::Authored);
    let markdown = render_report_markdown(&report, "rust");
    assert!(
        markdown.contains("| authored | 1 | 1/1 | 1/1 |"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn relativize_probe_files_strips_only_the_run_root() {
    let mut check = json!({"findings": [
        {"source_currentness": "candidate_current", "probe": {"file": "/work/case/src/lib.rs", "line": 10}},
        {"source_currentness": "candidate_current", "probe": {"file": "./src/lib.rs", "line": 10}},
        {"source_currentness": "candidate_current", "probe": {"file": "/elsewhere/src/lib.rs", "line": 10}},
    ]});
    relativize_probe_files(&mut check, Path::new("/work/case"));
    assert_eq!(check["findings"][0]["probe"]["file"], json!("src/lib.rs"));
    assert_eq!(check["findings"][1]["probe"]["file"], json!("./src/lib.rs"));
    assert_eq!(
        check["findings"][2]["probe"]["file"],
        json!("/elsewhere/src/lib.rs")
    );
    // `./src/lib.rs` already reads as root-relative; the foreign root does not.
    assert_eq!(anchored_findings(&check, &anchor(), None, false).len(), 2);
}

#[test]
fn contradiction_counts_use_one_per_finding_unit() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let mut contradicted = finding("reachable_unrevealed", 10, "candidate_current");
    contradicted["related_tests_total"] = json!(0);
    contradicted["related_tests"] = json!([]);
    let mut other_line = contradicted.clone();
    other_line["probe"]["line"] = json!(99);
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .enumerate()
        .map(|(i, case)| {
            let findings = if i == 0 {
                json!([contradicted, other_line])
            } else {
                json!([])
            };
            (case.case_id.clone(), json!({"findings": findings}))
        })
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    // Two contradicted findings in one case: the rate and the per-code count
    // agree, while the row lists the code once.
    assert_eq!(report.contradiction_rate.numerator, 2);
    assert_eq!(report.contradiction_rate.denominator, 2);
    assert_eq!(
        report
            .contradictions_by_code
            .get("reach_yes_without_related_tests"),
        Some(&2)
    );
    assert_eq!(
        report.rows[0].contradictions,
        vec!["reach_yes_without_related_tests".to_string()]
    );
    Ok(())
}

#[test]
fn stored_paths_keep_vendored_rust_out_of_the_workspace() {
    assert_eq!(stored_path("src/lib.rs"), "src/lib.rs.txt");
    assert_eq!(stored_path("Cargo.toml"), "Cargo.toml");
    assert_eq!(
        logical_path("src/lib.rs.txt").as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(logical_path("LICENSE-MIT").as_deref(), Some("LICENSE-MIT"));
    // A bare `.rs` file under subjects is refused, not silently copied.
    assert_eq!(logical_path("src/lib.rs"), None);
}

/// A minimal on-disk corpus in the per-record layout: header, one subject
/// record, and one case record per id.
fn per_record_corpus(name: &str, case_ids: &[&str]) -> Result<PathBuf, String> {
    let source = repo_corpus_dir();
    let mut raw = corpus_value(&source)?;
    let dir = crate::tests::temp_dir(name);
    let case = raw["cases"][0].clone();
    let subject_id = case["subject_id"].as_str().unwrap_or_default().to_string();
    let subject = raw["subjects"]
        .as_array()
        .and_then(|all| all.iter().find(|s| s["subject_id"] == json!(subject_id)))
        .cloned()
        .ok_or("committed corpus has no subject for its first case")?;
    if let Some(fields) = raw.as_object_mut() {
        fields.remove("subjects");
        fields.remove("cases");
    }
    crate::tests::write(&dir.join("corpus.json"), &format!("{raw:#}"));
    crate::tests::write(
        &dir.join("subjects").join(format!("{subject_id}.json")),
        &format!("{subject:#}"),
    );
    for id in case_ids {
        let mut copy = case.clone();
        copy["case_id"] = json!(id);
        crate::tests::write(
            &dir.join("cases").join(format!("{id}.json")),
            &format!("{copy:#}"),
        );
    }
    Ok(dir)
}

#[test]
fn in_file_name_order_sorts_a_shuffled_listing() {
    let shuffled = [
        "z-ord.json",
        "m-ord.json",
        "a-ord.json",
        "y-ord.json",
        "b-ord.json",
        "n-ord.json",
        "x-ord.json",
        "c-ord.json",
        "w-ord.json",
        "v-ord.json",
        "u-ord.json",
        "t-ord.json",
        "s-ord.json",
        "h-ord.json",
        "g-ord.json",
        "f-ord.json",
        "r-ord.json",
        "q-ord.json",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    let mut expected = shuffled.clone();
    expected.sort();
    assert_ne!(
        shuffled, expected,
        "fixture names must start unsorted so a missing sort is visible"
    );
    assert_eq!(in_file_name_order(shuffled), expected);
}

#[test]
fn corpus_records_load_in_file_name_order_and_must_match_their_ids() -> Result<(), String> {
    // Enough mixed names that a missing sort in `in_file_name_order` still
    // shows up on filesystems whose readdir is unsorted (#6945).
    let ids = [
        "z-ord", "m-ord", "a-ord", "y-ord", "b-ord", "n-ord", "x-ord", "c-ord", "w-ord", "v-ord",
        "u-ord", "t-ord", "s-ord", "h-ord", "g-ord", "f-ord", "r-ord", "q-ord",
    ];
    let dir = per_record_corpus("verdict-order", &ids)?;
    // NTFS and some other filesystems already return sorted names, so a
    // readdir `assert_ne!` would fail even with the sort present. The
    // shuffled-path helper is the filesystem-independent discriminator;
    // load_corpus must still emit file-name order.
    let corpus = load_corpus(&dir)?;
    let loaded: Vec<&str> = corpus.cases.iter().map(|c| c.case_id.as_str()).collect();
    let mut expected = ids.to_vec();
    expected.sort();
    assert_eq!(loaded, expected);
    // A copied file that keeps the original id is refused, so two files can
    // never carry one id.
    let mut copy: Value = serde_json::from_str(&read(&dir.join("cases/a-ord.json"))?)
        .map_err(|err| err.to_string())?;
    copy["case_id"] = json!("z-ord");
    crate::tests::write(&dir.join("cases/dup-case.json"), &format!("{copy:#}"));
    let err = load_corpus(&dir).err().unwrap_or_default();
    assert!(
        err.contains("dup-case.json") && err.contains("`z-ord`"),
        "{err}"
    );
    // A mistyped record name or a diff without its record would drop a case
    // silently; validate names both.
    fs::remove_file(dir.join("cases/dup-case.json")).map_err(|err| err.to_string())?;
    crate::tests::write(&dir.join("cases/d-case.JSON"), "{}\n");
    crate::tests::write(&dir.join("cases/e-case.diff"), "");
    fs::create_dir_all(dir.join("subjects/orphan")).map_err(|err| err.to_string())?;
    let corpus = load_corpus(&dir)?;
    let violations = validate(&corpus, &dir);
    for stray in [
        "cases/d-case.JSON",
        "cases/e-case.diff",
        "subjects/orphan belongs",
    ] {
        assert!(
            violations.iter().any(|v| v.starts_with(stray)),
            "{stray}: {violations:#?}"
        );
    }
    assert!(
        !violations.iter().any(|v| v.starts_with("cases/a-ord")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn check_all_finds_every_language_corpus_and_refuses_one_without_a_header() -> Result<(), String> {
    let fixtures = crate::tests::temp_dir("verdict-dirs");
    for name in ["rust-verdict-corpus", "perl-verdict-corpus"] {
        crate::tests::write(&fixtures.join(name).join("corpus.json"), "{}\n");
    }
    crate::tests::write(&fixtures.join("other-corpus/corpus.json"), "{}\n");
    let ok: Vec<PathBuf> = corpus_dirs(&fixtures)?
        .into_iter()
        .collect::<Result<_, _>>()?;
    let names: Vec<String> = ok
        .iter()
        .filter_map(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    assert_eq!(names, ["perl-verdict-corpus", "rust-verdict-corpus"]);
    // Rust keeps its report path; every language owns its run directory.
    assert_eq!(default_out(&ok[1])?, PathBuf::from(DEFAULT_OUT));
    assert_eq!(default_out(&ok[0])?, Path::new(DEFAULT_OUT).join("perl"));
    assert_eq!(work_root(&ok[0])?, Path::new(WORK_ROOT).join("perl"));
    assert_eq!(work_root(&ok[1])?, Path::new(WORK_ROOT).join("rust"));
    // A language that would leave the run workspace is refused, so a case
    // directory can never be deleted outside it.
    for escaping in [
        "fixtures/..-verdict-corpus",
        "fixtures/.cache-verdict-corpus",
        ".",
    ] {
        assert!(work_root(Path::new(escaping)).is_err(), "{escaping}");
        assert!(default_out(Path::new(escaping)).is_err(), "{escaping}");
    }

    // Entries that cannot be a corpus fail in place instead of dropping out.
    fs::create_dir_all(fixtures.join("python-verdict-corpus")).map_err(|err| err.to_string())?;
    crate::tests::write(&fixtures.join("notes-verdict-corpus"), "a file\n");
    crate::tests::write(&fixtures.join("-verdict-corpus/corpus.json"), "{}\n");
    crate::tests::write(&fixtures.join("..-verdict-corpus/corpus.json"), "{}\n");
    let entries = corpus_dirs(&fixtures)?;
    let errors: Vec<String> = entries.iter().filter_map(|e| e.clone().err()).collect();
    for expected in [
        "python-verdict-corpus has no corpus.json",
        "notes-verdict-corpus is not a directory",
        "/-verdict-corpus names no usable language",
        "/..-verdict-corpus names no usable language",
    ] {
        assert!(
            errors.iter().any(|e| e.contains(expected)),
            "{expected}: {errors:?}"
        );
    }

    // One broken or drifted corpus does not stop the others being checked,
    // and every failure is reported.
    let seen = std::cell::RefCell::new(Vec::new());
    let result = check_each(entries, |dir| {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        seen.borrow_mut().push(name.clone());
        if name == "perl-verdict-corpus" {
            Err("perl drifted".to_string())
        } else {
            Ok(())
        }
    });
    assert_eq!(
        *seen.borrow(),
        ["perl-verdict-corpus", "rust-verdict-corpus"]
    );
    let err = result.err().unwrap_or_default();
    assert!(
        err.contains("perl drifted") && err.contains("has no corpus.json"),
        "{err}"
    );
    assert_eq!(
        check_each(vec![Ok(fixtures.join("rust-verdict-corpus"))], |_| Ok(()))?,
        1
    );

    let empty = crate::tests::temp_dir("verdict-no-dirs");
    let none = corpus_dirs(&empty).err().unwrap_or_default();
    assert!(none.contains("no *-verdict-corpus directory"), "{none}");
    Ok(())
}

#[test]
fn split_moves_the_one_file_layout_into_records_without_loss() -> Result<(), String> {
    // The whole committed corpus, upstream and authored subjects alike, as a
    // pre-split branch would carry it in one corpus.json.
    let before = corpus_value(&repo_corpus_dir())?;
    let dir = crate::tests::temp_dir("verdict-split");
    for sub in ["subjects", "cases"] {
        fs::create_dir_all(dir.join(sub)).map_err(|err| err.to_string())?;
    }
    let mut legacy = before.clone();
    legacy["corpus_version"] = json!("2026-10-04.5");
    crate::tests::write(&dir.join("corpus.json"), &format!("{legacy:#}"));
    let refused = corpus_value(&dir).err().unwrap_or_default();
    assert!(
        refused.contains("verdict-corpus split") && refused.contains("corpus_version"),
        "{refused}"
    );
    // An unsafe id is refused before anything is written.
    let mut escaping = legacy.clone();
    if let Some(last) = escaping["cases"].as_array_mut().and_then(|c| c.last_mut()) {
        last["case_id"] = json!("../escape");
    }
    crate::tests::write(&dir.join("corpus.json"), &format!("{escaping:#}"));
    let err = split(&dir).err().unwrap_or_default();
    assert!(err.contains("`../escape`"), "{err}");
    assert!(files_under(&dir.join("cases"))?.is_empty());
    assert!(files_under(&dir.join("subjects"))?.is_empty());
    assert!(!dir.join("escape.json").exists());
    crate::tests::write(&dir.join("corpus.json"), &format!("{legacy:#}"));
    split(&dir)?;
    assert_eq!(corpus_value(&dir)?, before);

    // A hand-written record that leaves out an optional key is the same
    // record, not a conflict.
    let Some(case) = before["cases"]
        .as_array()
        .and_then(|cases| cases.iter().find(|c| c["hard_case"].is_null()))
        .cloned()
    else {
        return Err("committed corpus has no case without a hard-case note".to_string());
    };
    let id = case["case_id"].as_str().unwrap_or_default().to_string();
    let mut sparse = case.clone();
    if let Some(fields) = sparse.as_object_mut() {
        fields.remove("hard_case");
    }
    crate::tests::write(
        &dir.join("cases").join(format!("{id}.json")),
        &format!("{sparse:#}"),
    );
    crate::tests::write(&dir.join("corpus.json"), &format!("{legacy:#}"));
    split(&dir)?;

    // A record that exists with other content is kept and named.
    let mut changed = legacy.clone();
    if let Some(cases) = changed["cases"].as_array_mut()
        && let Some(target) = cases.iter_mut().find(|c| c["case_id"] == json!(id))
    {
        target["reasoning"] = json!("edited on this branch");
    }
    crate::tests::write(&dir.join("corpus.json"), &format!("{changed:#}"));
    let err = split(&dir).err().unwrap_or_default();
    assert!(err.contains(&format!("{id}.json")), "{err}");
    // corpus.json keeps the branch's copy until the conflict is reconciled.
    let kept = parse_json(&dir.join("corpus.json"))?;
    assert_eq!(kept, changed);
    Ok(())
}

fn scored_report(corpus: &Corpus) -> Result<Report, String> {
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .map(|case| (case.case_id.clone(), json!({"findings": []})))
        .collect();
    build_report(corpus, &checks, &BTreeMap::new(), &BTreeSet::new())
}

#[test]
fn drift_names_moved_missing_and_stale_rows_and_a_subset_compares_only_its_rows()
-> Result<(), String> {
    let dir = per_record_corpus("verdict-drift", &["a-case", "b-case"])?;
    let corpus = load_corpus(&dir)?;
    let report = scored_report(&corpus)?;
    let expected = dir.join("expected");
    bless(&expected, &report)?;
    assert!(expected_drift(&expected, &report, true)?.is_empty());

    // A moved verdict is named by case.
    let mut moved = report.clone();
    moved.rows[1].observed_verdict = Verdict::Gap;
    let drift = expected_drift(&expected, &moved, true)?;
    assert!(
        drift.iter().any(|d| d.starts_with("case `b-case`")),
        "{drift:?}"
    );

    // A `--cases a-case` run reads only that row, so b-case's move is out of
    // its scope.
    let mut subset = corpus.clone();
    select_cases(&mut subset, &["a-case".to_string()])?;
    let mut subset_report = scored_report(&subset)?;
    assert!(expected_drift(&expected, &subset_report, false)?.is_empty());
    subset_report.rows[0].observed_verdict = Verdict::Credited;
    assert_eq!(expected_drift(&expected, &subset_report, false)?.len(), 1);

    // A whole-corpus run also needs every row present and no extra files; a
    // committed summary is one of them, since the summary is derived.
    fs::remove_file(expected.join("rows/a-case.json")).map_err(|err| err.to_string())?;
    crate::tests::write(&expected.join("rows/gone-case.json"), "{}\n");
    crate::tests::write(&expected.join("report.json"), "{}\n");
    crate::tests::write(&expected.join("summary.json"), "{}\n");
    let drift = expected_drift(&expected, &report, true)?;
    assert!(
        drift.iter().any(|d| d.contains("no expected row")),
        "{drift:?}"
    );
    assert!(
        drift.iter().any(|d| d.contains("rows/gone-case.json")),
        "{drift:?}"
    );
    assert!(
        drift.iter().any(|d| d.contains("expected/report.json")),
        "{drift:?}"
    );
    assert!(
        drift
            .iter()
            .any(|d| d.contains("expected/summary.json is not part of the expected state")),
        "{drift:?}"
    );

    // bless restores exactly the expected state and writes no summary.
    bless(&expected, &report)?;
    assert!(expected_drift(&expected, &report, true)?.is_empty());
    assert!(!expected.join("summary.json").exists());
    let unknown = select_cases(&mut corpus.clone(), &["no-such-case".to_string()])
        .err()
        .unwrap_or_default();
    assert!(unknown.contains("no-such-case"), "{unknown}");
    // An empty selection would score nothing and pass, so it is refused.
    let empty = select_cases(&mut corpus.clone(), &[])
        .err()
        .unwrap_or_default();
    assert!(empty.contains("names no case"), "{empty}");
    Ok(())
}

#[test]
fn one_test_name_accepts_a_doctest_name_and_refuses_lists() {
    for good in [
        "tests::x",
        "x",
        "src/lib.rs - read_u16 (line 8)",
        "src/lib.rs - Codec::decode (line 120)",
        "src/lib.rs - Foo<T>::bar (line 3)",
        "src/lib.rs - (line 1)",
        "src/lib.rs - read_u16 (line 8) - compile fail",
    ] {
        assert!(is_one_test_name(good), "{good}");
    }
    for bad in [
        "",
        "a, b (+3 more)",
        "a b",
        "src/lib.rs - read_u16 (line )",
        "src/lib.rs - read_u16 (line 8x)",
        "src/lib.rs - read u16 (line 8)",
        "src/lib.rs - a, b (line 8)",
        " - read_u16 (line 8)",
        "src/lib.rs - HashMap<K, V>::get (line 4)",
        "src/lib.rs - a (line 1), src/lib.rs - b (line 2)",
        "src/lib.rs - (line 1) - compile fail - compile fail",
        "src/lib.rs - (line )",
    ] {
        assert!(!is_one_test_name(bad), "{bad:?}");
    }
}

#[test]
fn expected_report_rejects_rows_that_change_scoring_definition() -> Result<(), String> {
    let dir = per_record_corpus("verdict-definition-integrity", &["a-case"])?;
    let corpus = load_corpus(&dir)?;
    let case = corpus.cases.first().ok_or("fixture has no case")?;
    assert_eq!(case.truth.state, TruthState::Discriminated);
    let mut gap = finding(
        "weakly_exposed",
        case.anchor.line as u64,
        "candidate_current",
    );
    gap["probe"]["file"] = json!(case.anchor.file);
    let report = build_report(
        &corpus,
        &[(case.case_id.clone(), json!({"findings": [gap]}))],
        &BTreeMap::new(),
        &BTreeSet::new(),
    )?;
    bless(&dir.join("expected"), &report)?;
    let valid = expected_report(&dir)?;
    assert_eq!(valid.false_actionable_rate.numerator, 1);
    assert_eq!(valid.false_actionable_rate.denominator, 1);
    assert_eq!(valid.rows[0].origin, SubjectOrigin::Authored);
    let path = dir.join("expected/rows/a-case.json");
    let original = parse_json(&path)?;
    let mut accepted = Vec::new();
    for (field, value) in [
        ("outcome", json!("ideal")),
        ("truth", json!("not_discriminated")),
        ("origin", json!("upstream")),
        ("subject_id", json!("unrelated-subject")),
        ("anchor", json!("other.rs:99")),
        ("ideal_verdict", json!("gap")),
        ("packet_provenance", json!("producer")),
        ("observed_reach", json!([])),
        (
            "observed_evidence",
            json!({"static_limit_kinds": [], "missing_discriminators": []}),
        ),
    ] {
        let mut changed = original.clone();
        changed[field] = value;
        crate::tests::write(&path, &format!("{changed:#}"));
        match expected_report(&dir) {
            Ok(_) => accepted.push(field),
            Err(err) => assert!(
                err.contains("a-case") && err.contains("scoring definition"),
                "{field}: {err}"
            ),
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted inconsistent fields: {accepted:?}"
    );
    crate::tests::write(&path, &format!("{original:#}"));
    assert_eq!(
        render_report_json(&expected_report(&dir)?)?,
        render_report_json(&valid)?
    );
    // Definitions, not the row's copied subject id, establish origin.
    let case_path = dir.join("cases/a-case.json");
    let mut missing_subject = parse_json(&case_path)?;
    missing_subject["subject_id"] = json!("missing-subject");
    crate::tests::write(&case_path, &format!("{missing_subject:#}"));
    let err = expected_report(&dir)
        .err()
        .ok_or("accepted a missing subject")?;
    assert!(
        err.contains("a-case") && err.contains("missing-subject"),
        "{err}"
    );
    Ok(())
}

#[test]
fn summary_derived_from_blessed_rows_equals_the_run_summary() -> Result<(), String> {
    let dir = per_record_corpus("verdict-derived-summary", &["a-case", "b-case"])?;
    let corpus = load_corpus(&dir)?;
    // One case carries a self-contradicting finding and a summary-count
    // mismatch, so the contradiction rate and per-code counts are non-trivial.
    let clean = finding("reachable_unrevealed", 10, "candidate_current");
    let mut exposed = clean.clone();
    exposed["classification"] = json!("exposed");
    let contradicted = json!({
        "summary": {"findings": 3},
        "findings": [clean, exposed],
    });
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .enumerate()
        .map(|(index, case)| {
            let check = if index == 0 {
                contradicted.clone()
            } else {
                json!({"findings": []})
            };
            (case.case_id.clone(), check)
        })
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    assert!(
        report.contradiction_rate.denominator > 0 && !report.contradictions_by_code.is_empty(),
        "fixture must exercise the contradiction counts: {:?}",
        report.contradictions_by_code
    );
    bless(&dir.join("expected"), &report)?;
    let derived = expected_report(&dir)?;
    assert_eq!(
        render_report_json(&derived)?,
        render_report_json(&report)?,
        "the summary rebuilt from the row files must equal the run's"
    );
    // A row that drops its counts no longer parses, so a stale row cannot
    // silently zero the contradiction rate.
    let row_path = dir.join("expected/rows/a-case.json");
    let mut row = parse_json(&row_path)?;
    if let Some(object) = row.as_object_mut() {
        object.remove("findings_scored");
    }
    crate::tests::write(
        &row_path,
        &serde_json::to_string_pretty(&row).map_err(|err| err.to_string())?,
    );
    let err = expected_report(&dir).err().unwrap_or_default();
    assert!(err.contains("findings_scored"), "{err}");

    // A case without its row fails instead of shrinking the denominators.
    bless(&dir.join("expected"), &report)?;
    fs::remove_file(dir.join("expected/rows/b-case.json")).map_err(|err| err.to_string())?;
    let err = expected_report(&dir).err().unwrap_or_default();
    assert!(
        err.contains("missing rows") && err.contains("b-case"),
        "{err}"
    );
    Ok(())
}

fn typescript_corpus_dir() -> PathBuf {
    crate::dogfood::repo_rooted_fixture_path("fixtures/typescript-verdict-corpus")
}

#[test]
fn committed_typescript_corpus_is_valid_and_its_rows_agree_with_its_labels() -> Result<(), String> {
    // The coverage read requires the spec-example ledger, so deleting
    // `spec-coverage.toml` fails here instead of silently ungating the
    // TypeScript corpus in `check-all`.
    let dir = typescript_corpus_dir();
    let coverage = coverage::spec_example_coverage_for_corpus(&dir)?;
    assert_eq!(
        coverage.ledger,
        "fixtures/typescript-verdict-corpus/spec-coverage.toml"
    );
    assert!(
        coverage.locked_examples >= 109 && coverage.locked_examples <= coverage.covered_examples,
        "typescript ledger floor {} against {} covered",
        coverage.locked_examples,
        coverage.covered_examples
    );
    // Every RIPR-SPEC-0243 example has a case. The example count is not
    // pinned: a PR that adds an example would otherwise renumber against
    // every concurrent one (#9859). A new example nobody cites shows up in
    // `uncovered`, and a lost citation does the same.
    let spec = coverage
        .by_spec
        .iter()
        .find(|row| row.spec == "RIPR-SPEC-0243")
        .ok_or("RIPR-SPEC-0243 is not in scope in the typescript ledger")?;
    assert_eq!(spec.uncovered, Vec::<coverage::ExampleKey>::new());
    assert_eq!(spec.waived, 0);
    let corpus = load_corpus(&dir)?;
    assert!(
        corpus.cases.len() >= 40,
        "typescript corpus shrank to {}",
        corpus.cases.len()
    );
    assert!(
        corpus
            .subjects
            .iter()
            .all(|s| s.subject_id.starts_with("authored-ts-")),
        "typescript subjects are authored-ts-<lib>-<name>"
    );
    for library in ["jest", "vitest", "mocha", "nodetest"] {
        assert!(
            corpus
                .subjects
                .iter()
                .any(|s| s.subject_id.starts_with(&format!("authored-ts-{library}-"))),
            "no {library} subject"
        );
    }
    for truth in [TruthState::Discriminated, TruthState::NotDiscriminated] {
        assert!(
            corpus.cases.iter().any(|case| case.truth.state == truth),
            "typescript corpus has no {} case",
            truth.as_str()
        );
    }
    let rows_dir = dir.join("expected").join(ROWS_DIR);
    assert_eq!(files_under(&rows_dir)?.len(), corpus.cases.len());
    for case in &corpus.cases {
        let row: Value =
            serde_json::from_str(&read(&rows_dir.join(format!("{}.json", case.case_id)))?)
                .map_err(|err| err.to_string())?;
        assert_eq!(row["truth"], json!(case.truth.state.as_str()));
        let observed: Verdict =
            serde_json::from_value(row["observed_verdict"].clone()).map_err(|e| e.to_string())?;
        assert_eq!(
            row["outcome"],
            json!(score(case.truth.state, observed).as_str()),
            "{}",
            case.case_id
        );
    }
    Ok(())
}

fn python_corpus_dir() -> PathBuf {
    crate::dogfood::repo_rooted_fixture_path("fixtures/python-verdict-corpus")
}

#[test]
fn committed_python_corpus_is_valid_and_covers_each_test_library() -> Result<(), String> {
    // The coverage read requires the spec-example ledger, so deleting
    // `spec-coverage.toml` fails here instead of silently ungating the
    // Python corpus in `check-all`.
    let dir = python_corpus_dir();
    let coverage = coverage::spec_example_coverage_for_corpus(&dir)?;
    let corpus = load_corpus(&dir)?;
    assert_eq!(
        coverage.ledger,
        "fixtures/python-verdict-corpus/spec-coverage.toml"
    );
    assert!(
        corpus.cases.len() >= 65,
        "python corpus shrank to {}",
        corpus.cases.len()
    );
    // Every RIPR-SPEC-0238 acceptance example keeps a case citing it;
    // example 10 is in the numpy subject (#7819). Examples 1 to 34 have `py-spec0233-exNN-` cases (the prefix of the
    // spec's draft number, RIPR-SPEC-0233); 35 to 40 were written from the
    // library cases that cite them, 41 from `py-fixtures-deposit` and 42 from
    // `py-fixtures-fee-boundary`, 43 from the `py-coarse-*` cases.
    let spec = coverage
        .by_spec
        .iter()
        .find(|row| row.spec == "RIPR-SPEC-0238")
        .ok_or("RIPR-SPEC-0238 is not in scope in the python ledger")?;
    assert!(spec.uncovered.is_empty(), "uncovered: {:?}", spec.uncovered);
    assert_eq!(spec.waived, 0);
    assert!(
        coverage.locked_examples >= 40 && coverage.locked_examples <= coverage.covered_examples,
        "python ledger floor {} against {} covered",
        coverage.locked_examples,
        coverage.covered_examples
    );
    for example in (1..=34).filter(|&n| n != 10) {
        let prefix = format!("py-spec0233-ex{example:02}-");
        let cited = format!("RIPR-SPEC-0238#{example}");
        assert!(
            corpus
                .cases
                .iter()
                .any(|c| c.case_id.starts_with(&prefix) && c.spec_examples.contains(&cited)),
            "no case citing RIPR-SPEC-0238 example {example}"
        );
    }
    // Every test library the corpus exists to cover keeps cases in both
    // error directions: discriminated cases measure false actionable, the
    // rest measure false exposed and false silent. A library whose subject
    // stays listed after its cases are dropped fails here.
    for library in ["pytest", "unittest", "hypothesis"] {
        let prefix = format!("authored-py-{library}-");
        let states: Vec<TruthState> = corpus
            .cases
            .iter()
            .filter(|c| c.subject_id.starts_with(&prefix))
            .map(|c| c.truth.state)
            .collect();
        assert!(
            states.contains(&TruthState::Discriminated),
            "no discriminated {library} case"
        );
        assert!(
            states.iter().any(|s| *s != TruthState::Discriminated),
            "no {library} case that is not fully discriminated"
        );
    }
    Ok(())
}

#[test]
fn python_expected_rows_agree_with_corpus_labels() -> Result<(), String> {
    let dir = python_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let rows_dir = dir.join("expected").join(ROWS_DIR);
    assert_eq!(files_under(&rows_dir)?.len(), corpus.cases.len());
    for case in &corpus.cases {
        let row: Value =
            serde_json::from_str(&read(&rows_dir.join(format!("{}.json", case.case_id)))?)
                .map_err(|err| err.to_string())?;
        assert_eq!(row["truth"], json!(case.truth.state.as_str()));
        let observed: Verdict =
            serde_json::from_value(row["observed_verdict"].clone()).map_err(|e| e.to_string())?;
        assert_eq!(
            row["outcome"],
            json!(score(case.truth.state, observed).as_str()),
            "{}",
            case.case_id
        );
    }
    Ok(())
}

#[test]
fn coverage_mode_follows_the_ledger_file() -> Result<(), String> {
    // The ledger declares coverage: no file, no gate. Presence alone decides,
    // so a present-but-unreadable ledger fails loudly instead of un-gating.
    let dir = crate::tests::temp_dir("verdict-coverage-mode");
    assert_eq!(corpus_coverage_mode(&dir), CorpusCoverage::Ungated);
    crate::tests::write(&dir.join(coverage::LEDGER_FILE), "schema_version = \"x\"\n");
    assert_eq!(corpus_coverage_mode(&dir), CorpusCoverage::Gated);
    Ok(())
}

#[test]
fn language_names_its_own_corpus_directory_and_nothing_else() -> Result<(), String> {
    let fixtures = crate::dogfood::repo_rooted_fixture_path("fixtures");
    assert_eq!(
        language_corpus_dir_in(&fixtures, "typescript")?,
        fixtures.join("typescript-verdict-corpus")
    );
    assert_eq!(
        language_corpus_dir_in(&fixtures, "rust")?,
        fixtures.join("rust-verdict-corpus")
    );
    // The name is pasted into re-bless hints, so shell metacharacters,
    // spaces and option-like names are refused before any path is built.
    for bad in [
        "..",
        "",
        "type/script",
        "x;touch PWN",
        "x y",
        "$(id)",
        "-rf",
        "TypeScript",
    ] {
        let err = language_corpus_dir_in(&fixtures, bad)
            .err()
            .ok_or(format!("`{bad}` was accepted"))?;
        assert!(err.contains("not a usable language name"), "{bad}: {err}");
    }
    let err = language_corpus_dir_in(&fixtures, "cobol")
        .err()
        .ok_or("a language with no corpus was accepted")?;
    assert!(err.contains("names no corpus"), "{err}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn language_refuses_a_symlinked_corpus_directory() -> Result<(), String> {
    let fixtures = crate::tests::temp_dir("verdict-language-symlink");
    let elsewhere = crate::tests::temp_dir("verdict-language-symlink-target");
    crate::tests::write(&elsewhere.join("corpus.json"), "{}\n");
    crate::tests::write(&fixtures.join("go-verdict-corpus/corpus.json"), "{}\n");
    std::os::unix::fs::symlink(&elsewhere, fixtures.join("perl-verdict-corpus"))
        .map_err(|e| format!("symlink failed: {e}"))?;
    let err = language_corpus_dir_in(&fixtures, "perl")
        .err()
        .ok_or("a symlinked corpus directory was accepted")?;
    assert!(err.contains("is a symlink"), "{err}");
    // A real directory beside it still resolves.
    assert_eq!(
        language_corpus_dir_in(&fixtures, "go")?,
        fixtures.join("go-verdict-corpus")
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn split_refuses_symlinks_below_the_corpus_directory() -> Result<(), String> {
    // #6686 review: split writes subjects/, cases/ and back to
    // corpus.json, so a link at any of them would redirect writes
    // outside the corpus. Each link is refused before anything is read.
    let legacy = corpus_value(&repo_corpus_dir())?;
    let elsewhere = crate::tests::temp_dir("verdict-split-symlink-target");
    for name in ["subjects", "cases", "corpus.json"] {
        let dir = crate::tests::temp_dir(&format!("verdict-split-symlink-{name}"));
        if name == "corpus.json" {
            std::os::unix::fs::symlink(elsewhere.join("corpus.json"), dir.join("corpus.json"))
                .map_err(|err| format!("symlink failed: {err}"))?;
        } else {
            crate::tests::write(&dir.join("corpus.json"), &format!("{legacy:#}"));
            std::os::unix::fs::symlink(&elsewhere, dir.join(name))
                .map_err(|err| format!("symlink failed: {err}"))?;
        }
        let err = split(&dir)
            .err()
            .ok_or_else(|| format!("split followed a symlinked {name}"))?;
        assert!(err.contains("is a symlink"), "{err}");
    }
    // A dangling record-level link fails `exists`, so only the write-time
    // refusal stops split from creating the file the link names outside
    // the corpus (#6686 review). The record directories exist, so the
    // subjects and the other cases write normally and the run reaches the
    // linked record.
    let dir = crate::tests::temp_dir("verdict-split-symlink-record");
    crate::tests::write(&dir.join("corpus.json"), &format!("{legacy:#}"));
    fs::create_dir_all(dir.join("subjects")).map_err(|err| err.to_string())?;
    fs::create_dir_all(dir.join("cases")).map_err(|err| err.to_string())?;
    let case_id = legacy["cases"][0]["case_id"]
        .as_str()
        .ok_or("the legacy corpus has a first case id")?
        .to_string();
    let record = dir.join("cases").join(format!("{case_id}.json"));
    std::os::unix::fs::symlink(elsewhere.join(format!("{case_id}.json")), &record)
        .map_err(|err| format!("symlink failed: {err}"))?;
    let err = split(&dir)
        .err()
        .ok_or("split wrote through a dangling record symlink")?;
    assert!(err.contains("is a symlink"), "{err}");
    Ok(())
}

#[test]
fn ledgerless_corpus_validates_without_the_coverage_gate() -> Result<(), String> {
    // A language with cases but no spec ledger still passes structural
    // validation; only the spec-example gate is skipped.
    let dir = crate::tests::temp_dir("verdict-no-ledger");
    crate::tests::copy_dir_recursive(&repo_corpus_dir(), &dir)?;
    fs::remove_file(dir.join(coverage::LEDGER_FILE)).map_err(|err| err.to_string())?;
    assert_eq!(corpus_coverage_mode(&dir), CorpusCoverage::Ungated);
    // Without the ledger nothing gates an `expected_oracle` label, so the
    // copied Rust labels are refused until they are removed.
    let refused = validated_corpus_without_coverage(&dir)
        .err()
        .ok_or("a ledgerless corpus accepted oracle labels")?;
    assert!(refused.contains("carries expected_oracle"), "{refused}");
    for entry in fs::read_dir(dir.join("cases")).map_err(|err| err.to_string())? {
        let path = entry.map_err(|err| err.to_string())?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let mut case = parse_json(&path)?;
        if let Some(fields) = case.as_object_mut()
            && fields.remove("expected_oracle").is_some()
        {
            let text = serde_json::to_string_pretty(&case).map_err(|err| err.to_string())?;
            fs::write(&path, format!("{text}\n")).map_err(|err| err.to_string())?;
        }
    }
    let corpus = validated_corpus_without_coverage(&dir)?;
    assert!(!corpus.cases.is_empty());
    Ok(())
}

#[test]
fn only_a_rust_corpus_holds_labels_to_cargo_commands_and_rust_test_names() -> Result<(), String> {
    for (name, rust) in [
        ("rust-verdict-corpus", true),
        ("copied-corpus", true),
        ("Rust-verdict-corpus", true),
        ("go-verdict-corpus", true),
        ("typescript-verdict-corpus", false),
    ] {
        assert_eq!(
            is_rust_corpus(&Path::new("fixtures").join(name)),
            rust,
            "{name}"
        );
    }
    let dir = typescript_corpus_dir();
    let raw = corpus_value(&dir)?;
    let i = raw["cases"]
        .as_array()
        .and_then(|cases| {
            cases
                .iter()
                .position(|case| case["truth"]["mutants"][0]["outcome"] == json!("tests_failed"))
        })
        .ok_or("no typescript case with a failing first mutant")?;
    let validate_with = |title: &str| -> Result<Vec<String>, String> {
        let mut raw = raw.clone();
        raw["cases"][i]["truth"]["mutants"][0]["failing_test"] = json!(title);
        let corpus: Corpus = serde_json::from_value(raw).map_err(|err| err.to_string())?;
        Ok(validate(&corpus, &dir))
    };
    // A jest title has spaces and may have commas; its npx command is
    // recorded, not replayed.
    assert_eq!(
        validate_with("rounds 1, 2 and 3 cents down")?,
        Vec::<String>::new()
    );
    for bad in ["two\nlines", "first\rsecond", " padded", ""] {
        assert!(
            validate_with(bad)?
                .iter()
                .any(|v| v.contains("is not one test name")),
            "{bad:?}"
        );
    }
    // The same title on a Rust corpus is not one Rust test name.
    let rust = tampered(|raw| {
        raw["cases"][0]["truth"]["mutants"][0]["failing_test"] = json!("rounds 1, 2 and 3");
    })?;
    assert!(
        rust.iter().any(|v| v.contains("is not one test name")),
        "{rust:#?}"
    );
    Ok(())
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn language_option_parses_in_any_position_and_refuses_misuse() -> Result<(), String> {
    for given in [
        args(&["--language", "typescript"]),
        args(&["check", "--language", "typescript"]),
        args(&["--language", "typescript", "check"]),
    ] {
        let parsed = parse_corpus_args(&given)?;
        assert_eq!(parsed.sub, "check", "{given:?}");
        assert_eq!(parsed.language.as_deref(), Some("typescript"), "{given:?}");
    }
    // A leading --language keeps the subcommand that follows it.
    for sub in ["validate", "report", "bless", "split"] {
        let parsed = parse_corpus_args(&args(&["--language", "typescript", sub]))?;
        assert_eq!(parsed.sub, sub);
        assert_eq!(parsed.language.as_deref(), Some("typescript"), "{sub}");
    }
    assert_eq!(parse_corpus_args(&[])?.sub, "check");
    for (given, refusal) in [
        (
            args(&["check-all", "--language", "typescript"]),
            "drop --language",
        ),
        (
            args(&["check", "--language", "typescript", "--language", "rust"]),
            "given twice",
        ),
        (
            args(&["bless", "--language", "typescript", "--out", "x"]),
            "takes only --language",
        ),
        (args(&["check", "--language"]), "needs a corpus language"),
        (args(&["check", "bless"]), "unknown argument `bless`"),
        (
            args(&["--language", "typescript", "check-all"]),
            "drop --language",
        ),
    ] {
        let err = parse_corpus_args(&given)
            .err()
            .ok_or(format!("{given:?} was accepted"))?;
        assert!(err.contains(refusal), "{given:?}: {err}");
    }
    Ok(())
}

#[test]
fn check_affected_parser_accepts_one_source_and_refuses_misuse() -> Result<(), String> {
    for given in [
        args(&["check-affected", "--paths", "a.rs,b.py"]),
        args(&["check-affected", "--paths-file", "paths.txt"]),
        args(&["check-affected", "--paths-file", "-"]),
        args(&["--paths", "a.rs", "check-affected"]),
    ] {
        let parsed = parse_corpus_args(&given)?;
        assert_eq!(parsed.sub, "check-affected", "{given:?}");
    }
    for (given, refusal) in [
        (args(&["check-affected"]), "exactly one"),
        (
            args(&["check-affected", "--paths", "a.rs", "--paths", "b.rs"]),
            "twice",
        ),
        (
            args(&["check-affected", "--paths-file", "x", "--paths-file", "y"]),
            "twice",
        ),
        (
            args(&["check-affected", "--paths", "a.rs", "--paths-file", "x"]),
            "exactly one",
        ),
        (
            args(&["check-affected", "--paths", "a.rs", "--language", "rust"]),
            "--language",
        ),
        (
            args(&["check-affected", "--paths", "a.rs", "--out", "x"]),
            "--out",
        ),
        (
            args(&["check-affected", "--paths", "a.rs", "--cases", "c1"]),
            "--cases",
        ),
        (args(&["check", "--paths", "a.rs"]), "check-affected"),
        (args(&["check-affected", "--paths"]), "--paths needs"),
    ] {
        let err = parse_corpus_args(&given)
            .err()
            .ok_or(format!("{given:?} was accepted"))?;
        assert!(err.contains(refusal), "{given:?}: {err}");
    }
    Ok(())
}

#[test]
fn check_affected_normalization_refuses_no_changed_paths() {
    for raw in [Vec::new(), args(&["", "  ", "./"]), args(&[","])] {
        let err = normalize_affected_paths(&raw).err().unwrap_or_default();
        assert!(err.contains("no changed paths"), "{raw:?}: {err}");
    }
    assert_eq!(
        normalize_affected_paths(&args(&[
            "./crates\\ripr\\src\\lib.rs",
            "crates/ripr/src/lib.rs"
        ])),
        Ok(vec!["crates/ripr/src/lib.rs".to_string()])
    );
}

#[test]
fn check_affected_classification_matrix() {
    use AffectedPath::{All, Ignored, Language};
    let lang = |name: &str| Language(name.to_string());
    for (path, expected) in [
        ("fixtures/rust-verdict-corpus/cases/a.json", lang("rust")),
        (
            "fixtures/typescript-verdict-corpus/cases/a.json",
            lang("typescript"),
        ),
        (
            "fixtures/python-verdict-corpus/cases/a.json",
            lang("python"),
        ),
        // Perl packets are JSON but route to Perl by corpus, never by a
        // global *.json rule.
        ("fixtures/perl-verdict-corpus/packets/a.json", lang("perl")),
        ("fixtures/go-verdict-corpus/cases/a.json", All),
        (
            "crates/ripr/src/analysis/language/rust/mod.rs",
            lang("rust"),
        ),
        (
            "crates/ripr/src/analysis/language/typescript/mod.rs",
            lang("typescript"),
        ),
        (
            "crates/ripr/src/analysis/language/python.rs",
            lang("python"),
        ),
        (
            "crates/ripr/src/analysis/language/python/mod.rs",
            lang("python"),
        ),
        (
            "crates/ripr/src/analysis/language/perl/mod.rs",
            lang("perl"),
        ),
        ("crates/ripr/src/analysis/language/mod.rs", All),
        ("crates/ripr/src/analysis/language/router.rs", All),
        ("crates/ripr/src/analysis/language/adapter.rs", All),
        ("crates/ripr/src/analysis/language/id.rs", All),
        ("crates/ripr/src/analysis/language/other/mod.rs", All),
        ("src/lib.rs", lang("rust")),
        ("tools/tool.py", lang("python")),
        ("web/app.tsx", lang("typescript")),
        ("web/app.mjs", lang("typescript")),
        ("web/app.cts", lang("typescript")),
        ("lib/Mod.pm", lang("perl")),
        ("t/test.t", lang("perl")),
        ("app.psgi", lang("perl")),
        ("script.pl", lang("perl")),
        // Extensions are case-sensitive per production route().
        ("src/LIB.RS", All),
        ("data.json", All),
        ("main.go", All),
        ("no_extension", All),
        ("crates/ripr/src/domain/model.rs", All),
        ("crates/ripr-contract/src/analysis/source_kind.rs", All),
        ("crates/ripr/src/analysis/classifier.rs", All),
        ("crates/ripr/src/output/human.rs", All),
        ("crates/ripr/src/app/check.rs", All),
        ("crates/ripr/src/cli/mod.rs", All),
        ("crates/ripr/src/config/mod.rs", All),
        ("Cargo.toml", All),
        ("crates/ripr/Cargo.lock", All),
        ("crates/ripr/build.rs", All),
        ("rust-toolchain.toml", All),
        (".cargo/config.toml", All),
        ("xtask/src/corpus_identity.rs", All),
        ("xtask/src/corpus_identity/tests.rs", All),
        ("xtask/src/reports/verdict_corpus_records.rs", All),
        ("xtask/src/reports/verdict_corpus.rs", All),
        ("xtask/src/reports/verdict_corpus_tests.rs", All),
        ("xtask/src/reports/fixtures.rs", All),
        ("xtask/src/reports/fixtures/preparation.rs", All),
        ("xtask/src/run.rs", All),
        ("xtask/src/run/cargo_output.rs", All),
        ("xtask/src/main.rs", All),
        ("xtask/src/command.rs", All),
        ("xtask/src/dispatch.rs", All),
        ("docs/specs/RIPR-SPEC-0001.md", All),
        (".github/workflows/rust-gates.yml", All),
        ("schemas/report.json", All),
        ("docs/guide.md", Ignored),
        ("editors/vscode/src/main.ts", Ignored),
        ("plugins/ripr/tool.rs", Ignored),
        ("README.md", Ignored),
        ("CHANGELOG.md", Ignored),
        ("badges/coverage.svg", Ignored),
        ("metrics/report.json", Ignored),
        ("examples/demo.rs", Ignored),
        // The ignored allowlist is root-anchored: a nested segment in a
        // source tree still selects its language.
        ("xtask/src/metrics/foo.rs", lang("rust")),
        ("crates/x/examples/y.rs", lang("rust")),
        ("tools/metrics/x.py", lang("python")),
        // Crate-root and cross-language helpers feed every corpus.
        ("crates/ripr/src/bounded_input.rs", All),
        ("crates/ripr/src/lsp/backend.rs", All),
        ("crates/ripr/src/lib.rs", All),
        ("fixtures/some-fixture/input.rs", Ignored),
    ] {
        assert_eq!(classify_affected_path(path), expected, "{path}");
    }
}

#[test]
fn check_affected_selection_and_output_lines() {
    let selected = select_affected(&args(&["src/a.rs", "docs/guide.md", "tools/b.py"]));
    assert_eq!(
        selected,
        AffectedSelection::Languages(BTreeSet::from(["python".to_string(), "rust".to_string()]))
    );
    let discovered = args(&["perl", "python", "rust", "typescript"]);
    assert_eq!(
        affected_lines(&selected, &discovered, 2),
        vec![
            "verdict-corpus: check-affected selected: python, rust".to_string(),
            "verdict-corpus: checked 2 corpora".to_string(),
            "verdict-corpus: perl, typescript not run (not a pass)".to_string(),
        ]
    );
    let widened = select_affected(&args(&["src/a.rs", "crates/ripr/src/domain/model.rs"]));
    assert_eq!(
        affected_lines(&widened, &discovered, 4)
            .first()
            .map(String::as_str),
        Some(
            "verdict-corpus: check-affected selected: all (widened: crates/ripr/src/domain/model.rs)"
        )
    );
    let none = select_affected(&args(&["docs/guide.md"]));
    assert_eq!(
        affected_lines(&none, &discovered, 0),
        vec![
            "verdict-corpus: check-affected selected: none".to_string(),
            "verdict-corpus: checked 0 corpora".to_string(),
            "verdict-corpus: perl, python, rust, typescript not run (not a pass)".to_string(),
        ]
    );
}

#[test]
fn a_report_and_its_rebless_hint_name_the_corpus_language() -> Result<(), String> {
    let corpus = load_corpus(&typescript_corpus_dir())?;
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .map(|case| (case.case_id.clone(), json!({"findings": []})))
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    assert!(
        render_report_markdown(&report, "typescript")
            .starts_with("# TypeScript verdict corpus report\n"),
        "typescript title"
    );
    assert!(
        render_report_markdown(&report, "rust").starts_with("# Rust verdict corpus report\n"),
        "rust title"
    );
    assert_eq!(language_flag("typescript"), " --language typescript");
    assert_eq!(language_flag("rust"), "");
    // A corpus directory found by check-all names the language in the hint;
    // a name that would need shell quoting is refused instead of printed.
    assert_eq!(
        corpus_language(Path::new("fixtures/typescript-verdict-corpus"))?,
        "typescript"
    );
    let err = corpus_language(Path::new("fixtures/x;touch PWN-verdict-corpus"))
        .err()
        .ok_or("a hostile corpus directory name was accepted")?;
    assert!(err.contains("names no usable language"), "{err}");
    Ok(())
}

#[test]
fn present_but_invalid_ledger_still_fails() -> Result<(), String> {
    // Opting in is strict: a corrupt ledger is a loud failure, never a
    // silent fallback to the un-gated path.
    let dir = crate::tests::temp_dir("verdict-bad-ledger");
    crate::tests::copy_dir_recursive(&repo_corpus_dir(), &dir)?;
    crate::tests::write(&dir.join(coverage::LEDGER_FILE), "schema_version = 42\n");
    assert_eq!(corpus_coverage_mode(&dir), CorpusCoverage::Gated);
    let err = validated_corpus(&dir).err().unwrap_or_default();
    assert!(err.contains(coverage::LEDGER_FILE), "{err}");
    Ok(())
}

#[test]
fn out_inside_a_sibling_corpus_expected_directory_is_refused() -> Result<(), String> {
    // `--language typescript --out <rust expected>` must fail: only `bless`
    // writes expected state, for the selected corpus and every sibling.
    let root = crate::tests::temp_dir("verdict-sibling-out");
    let fixtures = root.join("fixtures");
    for language in ["rust", "typescript"] {
        crate::tests::write(
            &fixtures.join(format!("{language}-verdict-corpus/corpus.json")),
            "{}\n",
        );
    }
    let selected = fixtures.join("typescript-verdict-corpus");
    let sibling_expected = fixtures.join("rust-verdict-corpus/expected");
    let err = refuse_any_expected_out(&sibling_expected, &selected)
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("rust-verdict-corpus"),
        "sibling expected dir must be named: {err}"
    );
    // The selected corpus keeps its own guard, and a neutral directory
    // still passes.
    let own_expected = selected.join("expected");
    let err = refuse_any_expected_out(&own_expected, &selected)
        .err()
        .unwrap_or_default();
    assert!(err.contains("typescript-verdict-corpus"), "{err}");
    refuse_any_expected_out(&root.join("reports"), &selected)?;
    Ok(())
}

#[test]
fn a_sibling_that_names_no_usable_language_does_not_abort_the_guard() -> Result<(), String> {
    // Discovery accepts `Bad`/`x;y` via safe_id but corpus_language refuses
    // them; the shared --out guard must skip such siblings instead of
    // aborting the selected corpus's run. Their errors still fail check-all
    // through corpus_dirs/check_each.
    let root = crate::tests::temp_dir("verdict-malformed-sibling");
    let fixtures = root.join("fixtures");
    for language in ["rust", "typescript", "Bad", "x;y"] {
        crate::tests::write(
            &fixtures.join(format!("{language}-verdict-corpus/corpus.json")),
            "{}\n",
        );
    }
    let selected = fixtures.join("typescript-verdict-corpus");
    refuse_any_expected_out(&root.join("reports"), &selected)?;
    // The valid sibling's guard still holds.
    let sibling_expected = fixtures.join("rust-verdict-corpus/expected");
    let err = refuse_any_expected_out(&sibling_expected, &selected)
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("rust-verdict-corpus"),
        "sibling expected dir must be named: {err}"
    );
    Ok(())
}

fn corpus_args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

#[test]
fn validate_spellings_parse_language_without_out_or_cases() -> Result<(), String> {
    // Both advertised `validate --language` spellings parse to a language
    // with no `--out`/`--cases`; the parser refuses the option forms, so
    // the dispatch arm only branches on the coverage declaration.
    for words in [
        ["validate", "--language", "typescript"].as_slice(),
        ["--language", "typescript", "validate"].as_slice(),
    ] {
        let parsed = parse_corpus_args(&corpus_args(words))?;
        assert_eq!(parsed.sub, "validate");
        assert_eq!(parsed.language.as_deref(), Some("typescript"));
        assert!(parsed.out.is_none() && parsed.cases.is_none());
    }
    for words in [
        ["validate", "--out", "reports"].as_slice(),
        ["validate", "--cases", "a-case"].as_slice(),
    ] {
        let err = parse_corpus_args(&corpus_args(words))
            .err()
            .unwrap_or_default();
        assert!(err.contains("takes only --language"), "{err}");
    }
    Ok(())
}

#[test]
fn declared_validation_keeps_every_ledger_mandatory() -> Result<(), String> {
    // The declared funnel requires every committed corpus's spec-example
    // ledger (#6686 review for Rust, #7650 for TypeScript and Python, #8775
    // for Perl): deleting that ledger fails instead of dropping the coverage
    // floor from `check-all`. (Full gated validation needs the repo-relative
    // specs tree, so the `validate` and `check-all` CLI runs prove it, not
    // a unit test.)
    for (name, source) in [
        ("verdict-declared-rust-ledger", repo_corpus_dir()),
        ("verdict-declared-ts-ledger", typescript_corpus_dir()),
        ("verdict-declared-py-ledger", python_corpus_dir()),
        ("verdict-declared-perl-ledger", perl_corpus_dir()),
    ] {
        // Keep the source directory name: the coverage mode is keyed on it,
        // so a copy named anything else would read as the Rust corpus.
        let leaf = source.file_name().ok_or("corpus dir has no name")?;
        let copy = crate::tests::temp_dir(name).join(leaf);
        crate::tests::copy_dir_recursive(&source, &copy)?;
        fs::remove_file(copy.join(coverage::LEDGER_FILE)).map_err(|err| err.to_string())?;
        let err = validated_corpus_declared(&copy)
            .err()
            .ok_or_else(|| format!("{name}: a corpus without its spec-example ledger validated"))?;
        assert!(err.contains(coverage::LEDGER_FILE), "{name}: {err}");
    }
    Ok(())
}

fn gap_checks(corpus: &Corpus) -> Vec<(String, Value)> {
    corpus
        .cases
        .iter()
        .map(|case| {
            let mut f = finding(
                "weakly_exposed",
                case.anchor.line as u64,
                "candidate_current",
            );
            f["probe"]["file"] = json!(case.anchor.file);
            (case.case_id.clone(), json!({"findings": [f]}))
        })
        .collect()
}

fn perl_corpus_dir() -> PathBuf {
    crate::dogfood::repo_rooted_fixture_path("fixtures/perl-verdict-corpus")
}

fn tampered_perl(edit: impl Fn(&mut Value)) -> Result<Vec<String>, String> {
    let dir = perl_corpus_dir();
    let mut raw = corpus_value(&dir)?;
    edit(&mut raw);
    let corpus: Corpus = serde_json::from_value(raw).map_err(|err| err.to_string())?;
    Ok(validate(&corpus, &dir))
}

#[test]
fn committed_perl_corpus_is_valid_and_covers_each_test_library() -> Result<(), String> {
    // Like the Python corpus test: resolve spec examples from the repository
    // that owns fixtures/perl-verdict-corpus/, not from CWD (#7134).
    let dir = perl_corpus_dir();
    let _coverage = coverage::spec_example_coverage_for_corpus(&dir)?;
    let corpus = load_corpus(&dir)?;
    for library in ["testmore", "test2", "testexception"] {
        assert!(
            corpus.subjects.iter().any(|s| s
                .subject_id
                .starts_with(&format!("authored-perl-{library}-"))),
            "no {library} subject"
        );
    }
    for truth in [TruthState::Discriminated, TruthState::NotDiscriminated] {
        assert!(
            corpus.cases.iter().any(|case| case.truth.state == truth),
            "perl corpus has no {} case",
            truth.as_str()
        );
    }
    let provenances: BTreeSet<&str> = corpus
        .cases
        .iter()
        .filter_map(|c| c.perl_facts.as_ref())
        .map(|f| f.provenance.as_str())
        .collect();
    assert_eq!(provenances, BTreeSet::from(["edited_producer", "producer"]));
    Ok(())
}

#[test]
fn perl_expected_rows_agree_with_corpus_labels() -> Result<(), String> {
    let dir = perl_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let rows_dir = dir.join("expected").join(ROWS_DIR);
    assert_eq!(files_under(&rows_dir)?.len(), corpus.cases.len());
    for case in &corpus.cases {
        let row: Value =
            serde_json::from_str(&read(&rows_dir.join(format!("{}.json", case.case_id)))?)
                .map_err(|err| err.to_string())?;
        assert_eq!(row["truth"], json!(case.truth.state.as_str()));
        let provenance = case.perl_facts.as_ref().map(|f| f.provenance.as_str());
        assert_eq!(
            row["packet_provenance"],
            json!(provenance),
            "{}",
            case.case_id
        );
        let observed: Verdict =
            serde_json::from_value(row["observed_verdict"].clone()).map_err(|e| e.to_string())?;
        assert_eq!(
            row["outcome"],
            json!(score(case.truth.state, observed).as_str()),
            "{}",
            case.case_id
        );
    }
    Ok(())
}

/// The first committed Perl case whose packet is the producer's own output;
/// a fresh key when there is none, so the tamper finds no violation and the
/// subtest fails naming itself.
fn producer_case(raw: &mut Value) -> &mut Value {
    let index = raw["cases"].as_array().and_then(|cases| {
        cases
            .iter()
            .position(|case| case["perl_facts"]["provenance"] == json!("producer"))
    });
    match index {
        Some(index) => &mut raw["cases"][index],
        None => &mut raw["no_producer_case"],
    }
}

#[test]
fn validator_holds_perl_packets_to_their_pins_and_provenance() -> Result<(), String> {
    let cases = [
        (
            "packet without facts",
            Box::new(|raw: &mut Value| raw["cases"][0]["perl_facts"] = Value::Null)
                as Box<dyn Fn(&mut Value)>,
            "has no `perl_facts`",
        ),
        (
            "moved packet",
            Box::new(|raw: &mut Value| {
                raw["cases"][0]["perl_facts"]["sha256"] = json!("0".repeat(64));
            }),
            "does not match its pinned sha256",
        ),
        (
            "packet outside packets/",
            Box::new(|raw: &mut Value| {
                raw["cases"][0]["perl_facts"]["packet"] = json!("cases/x.json");
            }),
            "is not a safe path under packets/",
        ),
        (
            "edited packet without edits",
            Box::new(|raw: &mut Value| {
                producer_case(raw)["perl_facts"]["provenance"] = json!("edited_producer");
            }),
            "does not say what was edited",
        ),
        (
            "producer packet with edits",
            Box::new(|raw: &mut Value| {
                producer_case(raw)["perl_facts"]["edits"] = json!("set a sink");
            }),
            "mark it edited_producer",
        ),
        (
            "no producer",
            Box::new(|raw: &mut Value| raw["fact_producer"] = Value::Null),
            "names no `fact_producer`",
        ),
        (
            "short producer commit",
            Box::new(|raw: &mut Value| raw["fact_producer"]["commit"] = json!("99458fd")),
            "is not a 40-character lowercase hex sha",
        ),
        (
            "uppercase producer commit",
            Box::new(|raw: &mut Value| {
                raw["fact_producer"]["commit"] = json!("99458FDE50B8204ECF7054779BB3670E6B5FDDA5");
            }),
            "is not a 40-character lowercase hex sha",
        ),
    ];
    for (name, edit, expected) in cases {
        let violations = tampered_perl(edit)?;
        assert!(
            violations.iter().any(|v| v.contains(expected)),
            "{name}: {violations:#?}"
        );
    }
    Ok(())
}

#[test]
fn validator_refuses_perl_facts_and_a_producer_outside_the_perl_corpus() -> Result<(), String> {
    let violations = tampered(|raw| {
        raw["fact_producer"] = json!({
            "name": "p", "repository": "r", "commit": "0".repeat(40), "command": "c"
        });
        raw["cases"][0]["perl_facts"] = json!({
            "packet": "packets/x.json", "sha256": "0", "provenance": "producer"
        });
    })?;
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`fact_producer` is for the perl corpus")),
        "{violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("carries `perl_facts` outside the perl corpus")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn packet_findings_count_while_their_subject_is_unresolved_and_others_do_not() {
    let check = json!({"findings": [finding("exposed", 10, "unresolved_subject")]});
    assert_eq!(anchored_findings(&check, &anchor(), None, true).len(), 1);
    assert!(anchored_findings(&check, &anchor(), None, false).is_empty());
    let stale = json!({"findings": [finding("exposed", 10, "stale")]});
    assert!(anchored_findings(&stale, &anchor(), None, true).is_empty());
}

#[test]
fn report_keeps_edited_packet_rates_apart_from_producer_rates() -> Result<(), String> {
    let dir = perl_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let report = build_report(
        &corpus,
        &gap_checks(&corpus),
        &BTreeMap::new(),
        &BTreeSet::new(),
    )?;
    let producer = report
        .by_packet_provenance
        .get("producer")
        .ok_or("no producer rates")?;
    let edited = report
        .by_packet_provenance
        .get("edited_producer")
        .ok_or("no edited rates")?;
    let count = |provenance: PacketProvenance| {
        corpus
            .cases
            .iter()
            .filter(|c| c.perl_facts.as_ref().map(|f| f.provenance) == Some(provenance))
            .count()
    };
    assert_eq!(producer.cases_total, count(PacketProvenance::Producer));
    assert_eq!(edited.cases_total, count(PacketProvenance::EditedProducer));
    assert_eq!(
        producer.cases_total + edited.cases_total,
        corpus.cases.len()
    );
    assert_eq!(
        producer.false_actionable_rate.numerator + edited.false_actionable_rate.numerator,
        report.false_actionable_rate.numerator
    );
    assert!(render_report_markdown(&report, "perl").contains("By fact-packet provenance"));
    // The rows carry provenance, so a summary rebuilt from them keeps it.
    let rebuilt = summarize(
        report.spec.clone(),
        report.non_claims.clone(),
        report.rows.clone(),
    );
    assert_eq!(render_report_json(&rebuilt)?, render_report_json(&report)?);
    // A corpus without packets carries no provenance table or row field.
    let rust = load_corpus(&repo_corpus_dir())?;
    let rust_report = build_report(
        &rust,
        &gap_checks(&rust),
        &BTreeMap::new(),
        &BTreeSet::new(),
    )?;
    assert!(rust_report.by_packet_provenance.is_empty());
    assert!(!render_report_json(&rust_report)?.contains("packet_provenance"));
    Ok(())
}

#[test]
fn a_packet_case_refuses_a_binary_without_the_perl_adapter() -> Result<(), String> {
    let unavailable = json!({"findings": [], "language_runs": [
        {"language": "perl", "status": "unavailable", "reason": "not compiled"}
    ]});
    let Err(err) = refuse_incomplete_perl_run(&unavailable, "c", "ripr-lang-perl") else {
        return Err("an unavailable Perl run must be refused".to_string());
    };
    assert!(err.contains("`unavailable`: not compiled"), "{err}");
    for ok in [
        json!({"findings": [], "language_runs": [{"language": "perl", "status": "ok"}]}),
        json!({"findings": [], "language_runs": [{"language": "rust", "status": "unavailable"}]}),
        json!({"findings": []}),
    ] {
        assert!(
            refuse_incomplete_perl_run(&ok, "c", "ripr-lang-perl").is_ok(),
            "{ok}"
        );
    }
    Ok(())
}

/// #7566: the refusal is bound where a case's output is read, not only in the
/// helper. A packet case whose packet ripr refused names the run's reason; the
/// same output for a case without a packet is not refused.
#[test]
fn case_output_refuses_an_unavailable_perl_run_only_for_packet_cases() -> Result<(), String> {
    let dir = perl_corpus_dir();
    let corpus: Corpus =
        serde_json::from_value(corpus_value(&dir)?).map_err(|err| err.to_string())?;
    let packet_case = corpus
        .cases
        .iter()
        .find(|case| case.perl_facts.is_some())
        .ok_or("the Perl corpus has no packet case")?;
    let stdout = json!({"findings": [], "language_runs": [
        {"language": "perl", "status": "unavailable", "reason": "ingestion: packet is not valid JSON"}
    ]})
    .to_string();
    let subject = subject_of(packet_case, b"diff")?;
    let Err(err) = case_check_output(&stdout, packet_case, "ripr-lang-perl", &subject) else {
        return Err("a packet case with an unavailable Perl run must be refused".to_string());
    };
    assert!(
        err.contains(&packet_case.case_id) && err.contains("packet is not valid JSON"),
        "{err}"
    );
    let mut plain_case = packet_case.clone();
    plain_case.perl_facts = None;
    // Without a packet the unavailable run is a sibling limitation that stays
    // visible, but the output still has to establish the expected measurement.
    let mut admitted = measured(&subject, "complete_no_findings");
    admitted["language_runs"] = json!([
        {"language": "perl", "status": "unavailable", "reason": "ingestion: packet is not valid JSON"}
    ]);
    let check = case_check_output(&admitted.to_string(), &plain_case, "ripr", &subject)?;
    assert_eq!(check["language_runs"][0]["status"], json!("unavailable"));
    Ok(())
}

/// The subject the harness fixes for `case` before ripr runs.
fn subject_of(case: &Case, diff: &[u8]) -> Result<CaseSubject, String> {
    case_subject(case, diff)
}

/// A producer-shaped result for `subject`: completion kind, the digest of the
/// diff it read, and the language the diff routed to.
fn measured(subject: &CaseSubject, kind: &str) -> Value {
    json!({
        "summary": {"changed_files_by_language": [
            {"language": subject.language, "files": 1}
        ]},
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {
                "kind": kind,
                "identity": {"input_identity": format!("sha256:{}", subject.diff_sha256)},
            }
        },
        "language_completeness": {
            "schema_version": "language_completeness.v1",
            "mode": "diff",
            "completeness": "complete",
            "total_findings": 0,
            "languages": [{
                "language": subject.language,
                "status": "complete_zero",
                "findings": 0,
                "limitations": [],
                "disclosure": "silent",
            }],
        },
        "findings": [],
    })
}

fn first_case(dir: &Path) -> Result<Case, String> {
    let corpus: Corpus = serde_json::from_value(corpus_value(dir)?).map_err(|e| e.to_string())?;
    corpus
        .cases
        .into_iter()
        .next()
        .ok_or_else(|| "the corpus has no case".to_string())
}

/// #11272: `{"findings":[]}`, exit 0, an enabled config or a file count is not
/// evidence that the expected language analyzed this case's diff.
#[test]
fn case_output_requires_affirmative_expected_language_evidence() -> Result<(), String> {
    let case = first_case(&repo_corpus_dir())?;
    let subject = subject_of(&case, b"the diff")?;
    let admit = |check: &Value| case_check_output(&check.to_string(), &case, "ripr", &subject);

    // Admitted: a completed result and a legitimate completed zero result are
    // both scoreable, and so is an outcome that disclosed its own limits.
    for kind in [
        "complete_with_findings",
        "complete_no_findings",
        "partial_with_limitations",
    ] {
        admit(&measured(&subject, kind))?;
    }

    let refused = |label: &str, check: Value, needle: &str| -> Result<(), String> {
        match admit(&check) {
            Ok(_) => Err(format!("{label} must not establish a measurement")),
            Err(err) if err.contains(&case.case_id) && err.contains(needle) => Ok(()),
            Err(err) => Err(format!("{label}: unexpected refusal: {err}")),
        }
    };
    refused(
        "an empty findings array",
        json!({"findings": []}),
        "analysis_outcome",
    )?;
    refused(
        "a failed Rust run with no completion evidence",
        json!({"findings": [], "language_runs": [{"language": "rust", "status": "unavailable"}]}),
        "analysis_outcome",
    )?;
    for kind in [
        "no_scope",
        "no_changed_lines",
        "unsupported_input",
        "analysis_failed",
    ] {
        refused(kind, measured(&subject, kind), kind)?;
    }
    let mut wrong_language = measured(&subject, "complete_no_findings");
    wrong_language["summary"]["changed_files_by_language"] =
        json!([{"language": "typescript", "files": 3}]);
    refused("another language's output", wrong_language, "routed")?;
    let mut missing_routing = measured(&subject, "complete_no_findings");
    missing_routing["summary"] = json!({});
    refused(
        "no language routing",
        missing_routing,
        "changed_files_by_language",
    )?;
    let mut duplicated = measured(&subject, "complete_no_findings");
    duplicated["summary"]["changed_files_by_language"] = json!([
        {"language": subject.language, "files": 1},
        {"language": subject.language, "files": 2}
    ]);
    refused("duplicate routing", duplicated, "exactly once")?;
    let mut stale = measured(&subject, "complete_no_findings");
    stale["analysis_outcome"]["outcome"]["identity"]["input_identity"] = json!("sha256:stale");
    refused("another diff's result", stale, "sha256:stale")?;
    let mut unbound = measured(&subject, "complete_no_findings");
    unbound["analysis_outcome"]["outcome"]["identity"] = json!({});
    refused("an unbound result", unbound, "input identity")?;

    // Per-language completeness (#11272): the aggregate can read complete while
    // the expected language's own row is not evidence of a run.
    for status in [
        "unavailable",
        "invalid",
        "failed",
        "unsupported",
        "not_selected",
        "no_current_scope",
    ] {
        let mut skipped = measured(&subject, "complete_no_findings");
        skipped["language_completeness"]["languages"][0]["status"] = json!(status);
        refused(status, skipped, status)?;
    }
    for status in ["complete", "complete_zero", "partial"] {
        let mut evidenced = measured(&subject, "complete_no_findings");
        evidenced["language_completeness"]["languages"][0]["status"] = json!(status);
        admit(&evidenced)?;
    }
    let mut no_projection = measured(&subject, "complete_no_findings");
    no_projection
        .as_object_mut()
        .ok_or("measured output is not an object")?
        .remove("language_completeness");
    refused(
        "a result without the projection",
        no_projection,
        "language_completeness",
    )?;
    let mut sibling_only = measured(&subject, "complete_no_findings");
    sibling_only["language_completeness"]["languages"][0]["language"] = json!("perl");
    refused("a sibling language's row", sibling_only, "no single row")?;
    Ok(())
}

/// A sibling language's limitation stays visible beside the expected
/// language's admitted evidence; it is not relabeled as the case's failure.
#[test]
fn case_output_keeps_a_sibling_limitation_beside_admitted_evidence() -> Result<(), String> {
    let case = first_case(&repo_corpus_dir())?;
    let subject = subject_of(&case, b"the diff")?;
    let mut check = measured(&subject, "complete_no_findings");
    check["language_runs"] = json!([{"language": "perl", "status": "unavailable"}]);
    let admitted = case_check_output(&check.to_string(), &case, "ripr", &subject)?;
    assert_eq!(admitted["language_runs"][0]["language"], json!("perl"));
    Ok(())
}

#[test]
fn the_expected_language_is_routed_from_the_anchor_not_the_output() {
    for (file, language) in [
        ("src/lib.rs", "rust"),
        ("pkg/mod.py", "python"),
        ("src/a.ts", "typescript"),
        ("src/a.mjs", "javascript"),
        ("lib/Hostile.pm", "perl"),
    ] {
        assert_eq!(expected_language(file), Some(language), "{file}");
    }
    assert_eq!(expected_language("Cargo.toml"), None);
    assert_eq!(expected_language("Makefile"), None);
}

/// The live boundary: a real `ripr check` result is admitted for the language
/// its diff routes to, and the same result is refused when the harness expects
/// another language. Removing the admission at `run_case` fails the second
/// half; the first half keeps the real producer evidence compatible. It builds
/// and runs the ripr binary from the workspace target directory, so run it as
/// `CARGO_TARGET_DIR=$PWD/target cargo test -p xtask -- --ignored run_case_admits`.
#[test]
#[ignore = "builds and runs the ripr binary; needs CARGO_TARGET_DIR at the workspace target"]
fn run_case_admits_the_real_producer_result_only_for_the_routed_language() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let case = first_case(&dir)?;
    let work = crate::tests::temp_dir("verdict-run-case-admission");
    let (check, _) = run_case(&dir, &case, &work)?;
    assert_eq!(
        check["analysis_outcome"]["outcome"]["identity"]["input_identity"]
            .as_str()
            .map(|identity| identity.starts_with("sha256:")),
        Some(true),
        "{check}"
    );
    let Err(err) = run_case_expecting(&dir, &case, &work, Some("python")) else {
        return Err("a Rust result must not establish a Python measurement".to_string());
    };
    assert!(
        err.contains(&case.case_id) && err.contains("python") && err.contains("routed"),
        "{err}"
    );
    Ok(())
}

#[test]
fn case_output_refuses_incomplete_perl_runs() -> Result<(), String> {
    let dir = perl_corpus_dir();
    let corpus: Corpus =
        serde_json::from_value(corpus_value(&dir)?).map_err(|err| err.to_string())?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.perl_facts.is_some())
        .ok_or("the Perl corpus has no packet case")?;
    for status in ["invalid", "failed", "partial", "future_status"] {
        let stdout = json!({"findings": [], "language_runs": [
            {"language": "perl", "status": status, "reason": "packet rejected"}
        ]})
        .to_string();
        let subject = subject_of(case, b"diff")?;
        let Err(err) = case_check_output(&stdout, case, "ripr-lang-perl", &subject) else {
            return Err(format!("a `{status}` Perl run cannot be scored as silent"));
        };
        assert!(
            err.contains(status) && err.contains("packet rejected"),
            "{err}"
        );
    }
    for malformed in [
        json!({"findings": [], "language_runs": null}),
        json!({"findings": [], "language_runs": [{"language": "perl"}]}),
        json!({"findings": [], "language_runs": [{"status": "ok"}]}),
    ] {
        let subject = subject_of(case, b"diff")?;
        let Err(_err) = case_check_output(&malformed.to_string(), case, "ripr-lang-perl", &subject)
        else {
            return Err(format!(
                "malformed language_runs must be refused: {malformed}"
            ));
        };
    }
    Ok(())
}

// #7531: the corpus reads ripr's serialized `relation_reason` back through
// serde. Every label ripr writes must parse to its variant, or the
// fail-closed default would invent contradictions.
#[test]
fn every_relation_label_reads_back_through_ripr_rule() {
    use ripr::domain::RelationReason;
    for reason in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
        RelationReason::AssertionTargetAffinity,
        RelationReason::SameTestFile,
        RelationReason::SameModule,
        RelationReason::OwnerNamedTest,
        RelationReason::ImportPathAffinity,
        RelationReason::FixtureOwnerAffinity,
        RelationReason::WeakTokenSubstring,
        RelationReason::ReExportChainFollowed,
        RelationReason::SeamCalleeCall,
    ] {
        assert_eq!(
            serde_json::from_value::<RelationReason>(json!(reason.as_str())).ok(),
            Some(reason),
            "{reason:?}"
        );
        assert_eq!(
            relation_reaches_owner(reason.as_str()),
            reason.establishes_reach(false),
            "{reason:?}"
        );
    }
}

#[test]
fn issue_5332_upstream_not_discriminated_and_partially_discriminated_floors() -> Result<(), String>
{
    let dir = repo_corpus_dir();
    let corpus = load_corpus(&dir)?;
    let upstream: BTreeSet<String> = corpus
        .subjects
        .iter()
        .filter(|s| s.origin == SubjectOrigin::Upstream)
        .map(|s| s.subject_id.clone())
        .collect();
    let mut not_discriminated = 0usize;
    let mut partially_discriminated = 0usize;
    for case in &corpus.cases {
        if !upstream.contains(&case.subject_id) {
            continue;
        }
        match case.truth.state {
            TruthState::NotDiscriminated => not_discriminated += 1,
            TruthState::PartiallyDiscriminated => partially_discriminated += 1,
            _ => {}
        }
    }
    assert!(
        not_discriminated >= 8,
        "issue #5332 needs at least 8 upstream not_discriminated cases for a measurable false_exposed denominator; got {not_discriminated}"
    );
    assert!(
        partially_discriminated >= 8,
        "issue #5332 needs at least 8 upstream partially_discriminated cases; got {partially_discriminated}"
    );
    let spot_check = [
        "semver-display-val-le",
        "bytesize-as-gib-div",
        "bytesize-as-tb-div",
        "bytesize-as-pb-div",
        "bytesize-as-eb-div",
    ];
    for id in spot_check {
        assert!(
            corpus.cases.iter().any(|c| c.case_id == id),
            "missing #5295 spot-check corpus case `{id}`"
        );
    }
    Ok(())
}

#[test]
fn unreferenced_in_workspace_no_static_path_reads_as_a_gap_unless_limited() {
    let mut unreferenced = finding("no_static_path", 10, "candidate_current");
    unreferenced["ripr"]["reach"]["summary"] =
        json!("No test is seen calling f; tests share only its file (unreferenced in workspace)");
    assert_eq!(finding_verdict(&unreferenced), Verdict::Gap);

    let mut plain = finding("no_static_path", 10, "candidate_current");
    plain["ripr"]["reach"]["summary"] = json!("No test is seen calling f");
    assert_eq!(finding_verdict(&plain), Verdict::Limited);

    let mut limited = unreferenced.clone();
    limited["static_limit_kind"] = json!("rust_subprocess_binary_reach_unresolved");
    assert_eq!(finding_verdict(&limited), Verdict::Limited);

    let mut other_class = unreferenced;
    other_class["classification"] = json!("static_unknown");
    assert_eq!(finding_verdict(&other_class), Verdict::Limited);
}

fn abstention_row(
    ideal: &str,
    observed: &str,
    class: &[&str],
    outcome: &str,
) -> Result<CaseRow, serde_json::Error> {
    let truth = if ideal == "credited" {
        "discriminated"
    } else {
        "not_discriminated"
    };
    serde_json::from_value(json!({
        "case_id": "c", "subject_id": "s", "origin": "authored", "anchor": "a:1",
        "behavior_family": "f", "test_shape": "t", "hard_case": false,
        "truth": truth, "ideal_verdict": ideal, "observed_verdict": observed,
        "followed_retarget": false, "changed_since_labeling": false,
        "observed_classifications": class, "stop_reasons": [], "outcome": outcome,
        "contradictions": [], "findings_scored": 1, "findings_contradicted": 0,
        "contradiction_counts": {},
    }))
}

#[test]
fn abstention_by_cause_counts_only_abstained_rows_by_missed_side_and_class()
-> Result<(), serde_json::Error> {
    let rows = vec![
        abstention_row("gap", "limited", &["no_static_path"], "abstained")?,
        abstention_row("gap", "limited", &["no_static_path"], "abstained")?,
        abstention_row("credited", "limited", &["static_unknown"], "abstained")?,
        abstention_row("credited", "limited", &[], "abstained")?,
        abstention_row("gap", "gap", &["weakly_exposed"], "ideal")?,
        abstention_row(
            "limited",
            "silent",
            &["infection_unknown", "static_unknown"],
            "abstained",
        )?,
    ];
    let causes = abstention_by_cause(&rows);
    assert_eq!(causes.get("gap_missed:no_static_path"), Some(&2));
    assert_eq!(causes.get("credit_missed:static_unknown"), Some(&1));
    assert_eq!(causes.get("credit_missed:none"), Some(&1));
    assert_eq!(
        causes.get("no_claim_expected:infection_unknown+static_unknown"),
        Some(&1)
    );
    assert_eq!(
        causes.values().sum::<usize>(),
        5,
        "the ideal row is not counted"
    );
    Ok(())
}

#[test]
fn abstention_by_cause_is_kept_per_origin_and_sums_to_each_abstention_count() -> Result<(), String>
{
    let corpus = load_corpus(&repo_corpus_dir())?;
    // Every case observed as no_static_path: a limited verdict, so every
    // row of both origins abstains.
    let checks: Vec<(String, Value)> = corpus
        .cases
        .iter()
        .map(|case| {
            let mut f = finding(
                "no_static_path",
                case.anchor.line as u64,
                "candidate_current",
            );
            f["probe"]["file"] = json!(case.anchor.file);
            (case.case_id.clone(), json!({"findings": [f]}))
        })
        .collect();
    let report = build_report(&corpus, &checks, &BTreeMap::new(), &BTreeSet::new())?;
    assert!(
        report.by_origin.len() > 1,
        "the committed corpus has both origins"
    );
    let mut per_origin_total = 0;
    for (origin, rates) in &report.by_origin {
        let sum: usize = rates.abstention_by_cause.values().sum();
        assert_eq!(sum, rates.abstention_rate.numerator, "{origin}");
        assert_eq!(
            sum, rates.cases_total,
            "{origin} abstains on every row here"
        );
        per_origin_total += sum;
    }
    assert_eq!(
        report.abstention_by_cause.values().sum::<usize>(),
        per_origin_total
    );
    assert_eq!(per_origin_total, report.abstention_rate.numerator);
    let markdown = render_report_markdown(&report, "rust");
    assert!(
        markdown.contains("| Cause | All | authored | upstream |\n| --- | --- | --- | --- |\n"),
        "{markdown}"
    );
    // One full row: its cells are the overall, authored and upstream counts.
    let count = |rates: &BTreeMap<String, usize>| {
        rates
            .get("credit_missed:no_static_path")
            .copied()
            .unwrap_or(0)
    };
    let authored = report.by_origin.get("authored").ok_or("no authored")?;
    let upstream = report.by_origin.get("upstream").ok_or("no upstream")?;
    let row = format!(
        "| `credit_missed:no_static_path` | {} | {} | {} |\n",
        count(&report.abstention_by_cause),
        count(&authored.abstention_by_cause),
        count(&upstream.abstention_by_cause)
    );
    assert!(count(&authored.abstention_by_cause) > 0, "{markdown}");
    assert!(markdown.contains(&row), "{row}\n{markdown}");
    Ok(())
}

#[test]
fn abstention_is_expected_only_for_caught_changes_whose_citations_all_require_it()
-> Result<(), String> {
    let corpus = load_corpus(&repo_corpus_dir())?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.case_id == "spec-b-0163-computed-argument")
        .ok_or("case spec-b-0163-computed-argument is missing")?;
    // Premise: tests catch the change, one Reject citation, `limited` acceptable.
    assert_eq!(case.truth.state, TruthState::Discriminated);
    assert_eq!(case.spec_examples, vec!["RIPR-SPEC-0163#3".to_string()]);
    assert!(
        case.expected
            .acceptable_verdicts
            .contains(&Verdict::Limited)
    );
    let rejects: BTreeSet<String> = ["RIPR-SPEC-0163#3".to_string()].into_iter().collect();
    assert!(abstention_expected(case, &rejects));
    // Not a Reject example: the abstention is avoidable.
    assert!(!abstention_expected(case, &BTreeSet::new()));
    // One cited Accept example alongside the Reject one: avoidable.
    let mut mixed = case.clone();
    mixed.spec_examples.push("RIPR-SPEC-0163#1".to_string());
    assert!(!abstention_expected(&mixed, &rejects));
    // `limited` not acceptable: avoidable.
    let mut strict = case.clone();
    strict
        .expected
        .acceptable_verdicts
        .retain(|v| *v != Verdict::Limited);
    assert!(!abstention_expected(&strict, &rejects));
    // The tests miss the change: a gap obeys the Reject example, so the
    // abstention stays avoidable even with every other condition met.
    let mut missed = case.clone();
    missed.truth.state = TruthState::NotDiscriminated;
    assert!(!abstention_expected(&missed, &rejects));
    missed.truth.state = TruthState::PartiallyDiscriminated;
    assert!(!abstention_expected(&missed, &rejects));
    // No citation at all: avoidable.
    let mut bare = case.clone();
    bare.spec_examples.clear();
    assert!(!abstention_expected(&bare, &rejects));
    Ok(())
}

#[test]
fn a_credited_row_whose_citations_all_require_an_abstention_is_refused() -> Result<(), String> {
    let corpus = load_corpus(&repo_corpus_dir())?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.case_id == "spec-b-0163-computed-argument")
        .ok_or("case spec-b-0163-computed-argument is missing")?;
    let rejects: BTreeSet<String> = ["RIPR-SPEC-0163#3".to_string()].into_iter().collect();
    let err = spec_abstention_violation(case, Verdict::Credited, &rejects)
        .ok_or("a credited row citing only an abstaining example must be refused")?;
    assert!(err.contains("spec-b-0163-computed-argument"), "{err}");
    assert!(err.contains("RIPR-SPEC-0163#3"), "{err}");
    // Every non-credit verdict obeys the abstaining example.
    for verdict in [Verdict::Limited, Verdict::Silent, Verdict::Gap] {
        assert_eq!(spec_abstention_violation(case, verdict, &rejects), None);
    }
    // One cited example that does not require an abstention may be the one
    // the credit rests on, and an uncited case pins nothing.
    let mut mixed = case.clone();
    mixed.spec_examples.push("RIPR-SPEC-0163#1".to_string());
    assert_eq!(
        spec_abstention_violation(&mixed, Verdict::Credited, &rejects),
        None
    );
    let mut bare = case.clone();
    bare.spec_examples.clear();
    assert_eq!(
        spec_abstention_violation(&bare, Verdict::Credited, &rejects),
        None
    );
    Ok(())
}

/// Observe the environment at the real process boundary, including concurrent
/// case-local caches; comparing a list of intended environment pairs is weaker.
#[test]
fn corpus_child_has_one_worker_and_its_own_cache_without_mutating_parent() -> Result<(), String> {
    let _guard = crate::acquire_test_cwd_read_guard();
    let parent_workers = std::env::var_os("RAYON_NUM_THREADS");
    let parent_cache = std::env::var_os(CACHE_ENV);
    #[cfg(windows)]
    let (program, args) = (
        "cmd",
        vec![
            "/D".to_string(),
            "/C".to_string(),
            "echo %RAYON_NUM_THREADS%:%RIPR_CACHE_DIR%".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh",
        vec![
            "-c".to_string(),
            "printf '%s:%s' \"$RAYON_NUM_THREADS\" \"$RIPR_CACHE_DIR\"".to_string(),
        ],
    );
    let caches = ["corpus cache/case-a", "corpus cache/case-b"];
    let outputs: Vec<Result<String, String>> = caches
        .par_iter()
        .map(|cache| run_case_output(program, &args, cache))
        .collect();
    for (cache, output) in caches.iter().zip(outputs) {
        assert_eq!(output?.trim(), format!("1:{cache}"));
    }
    assert_eq!(std::env::var_os("RAYON_NUM_THREADS"), parent_workers);
    assert_eq!(std::env::var_os(CACHE_ENV), parent_cache);
    Ok(())
}

#[test]
fn avoidable_abstention_rate_leaves_out_only_abstained_rows_a_spec_asks_for() -> Result<(), String>
{
    let dir = repo_corpus_dir();
    let read = |id: &str| -> Result<CaseRow, String> {
        let path = dir.join(format!("expected/rows/{id}.json"));
        let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    };
    let expected = read("spec-b-0163-computed-argument")?;
    let ideal = read("accounts-balance-add")?;
    assert_eq!(expected.outcome, Outcome::Abstained);
    assert!(
        expected.abstention_expected,
        "premise: committed row carries the flag"
    );
    assert_eq!(ideal.outcome, Outcome::Ideal);
    let mut avoidable = expected.clone();
    avoidable.case_id = "avoidable-twin".to_string();
    avoidable.abstention_expected = false;
    // A flagged row that does not abstain adds nothing to either numerator.
    let mut flagged_ideal = ideal.clone();
    flagged_ideal.case_id = "flagged-ideal".to_string();
    flagged_ideal.abstention_expected = true;
    let report = summarize(
        String::new(),
        Vec::new(),
        vec![expected, avoidable, ideal, flagged_ideal],
    );
    assert_eq!(
        (
            report.abstention_rate.numerator,
            report.abstention_rate.denominator
        ),
        (2, 4)
    );
    assert_eq!(
        (
            report.avoidable_abstention_rate.numerator,
            report.avoidable_abstention_rate.denominator
        ),
        (1, 4)
    );
    let authored = report
        .by_origin
        .get("authored")
        .ok_or("authored origin rates missing")?;
    assert_eq!(authored.avoidable_abstention_rate.numerator, 1);
    // The flag is omitted when false, so unflagged committed rows keep their bytes.
    let unflagged = serde_json::to_string(&report.rows[1]).map_err(|err| err.to_string())?;
    assert!(!unflagged.contains("abstention_expected"), "{unflagged}");
    Ok(())
}

#[test]
fn missed_credit_counts_only_discriminated_abstentions() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let read = |id: &str| -> Result<CaseRow, String> {
        let path = dir.join(format!("expected/rows/{id}.json"));
        let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    };
    let discriminated_abstained = read("spec-b-0163-computed-argument")?;
    let discriminated_ideal = read("accounts-balance-add")?;
    assert_eq!(discriminated_abstained.truth, TruthState::Discriminated);
    assert_eq!(discriminated_abstained.outcome, Outcome::Abstained);
    assert_eq!(discriminated_ideal.truth, TruthState::Discriminated);
    let mut not_discriminated_abstained = discriminated_abstained.clone();
    not_discriminated_abstained.case_id = "not-discriminated-abstained".to_string();
    not_discriminated_abstained.truth = TruthState::NotDiscriminated;
    let report = summarize(
        String::new(),
        Vec::new(),
        vec![
            discriminated_abstained,
            discriminated_ideal,
            not_discriminated_abstained,
        ],
    );
    assert_eq!(
        (
            report.missed_credit_rate.numerator,
            report.missed_credit_rate.denominator
        ),
        (1, 2),
        "only the discriminated abstention counts, over discriminated rows alone"
    );
    assert_eq!(
        (
            report.abstention_rate.numerator,
            report.abstention_rate.denominator
        ),
        (2, 3),
        "the separate all-case abstention denominator is unchanged"
    );
    assert_eq!(
        report
            .by_origin
            .get("authored")
            .ok_or("authored origin rates missing")?
            .missed_credit_rate
            .numerator,
        1
    );
    Ok(())
}

#[test]
fn corpus_child_failure_is_not_promoted_to_a_report() {
    let _guard = crate::acquire_test_cwd_read_guard();
    #[cfg(windows)]
    let (program, args) = (
        "cmd",
        vec!["/D".to_string(), "/C".to_string(), "exit /b 37".to_string()],
    );
    #[cfg(not(windows))]
    let (program, args) = ("sh", vec!["-c".to_string(), "exit 37".to_string()]);
    let result = run_case_output(program, &args, "failure-case-cache");
    assert!(matches!(result, Err(ref message) if message.contains("37")));
}

/// #6618: a fresh run names the build it ran, in `report.json` and
/// `report.md`; the report committed rows describe is not a run and names
/// none, so the public receipt copied from it stays byte-stable while the
/// analyzer moves without moving a row.
#[test]
fn only_a_run_names_the_analyzer_build() -> Result<(), String> {
    let mut report = expected_report(&repo_corpus_dir())?;
    assert_eq!(report.analyzer_version, None);
    let unnamed = render_report_json(&report)?;
    assert!(!unnamed.contains("analyzer_version"), "{unnamed}");
    assert!(!render_report_markdown(&report, "rust").contains("Analyzer:"));

    report.analyzer_version =
        run_analyzer_version(BTreeSet::from(["ripr 0.11.0 (abc1234)".to_string()]));
    let named: Value =
        serde_json::from_str(&render_report_json(&report)?).map_err(|err| err.to_string())?;
    assert_eq!(named["analyzer_version"], json!("ripr 0.11.0 (abc1234)"));
    assert!(render_report_markdown(&report, "rust").contains("Analyzer: ripr 0.11.0 (abc1234)."));
    Ok(())
}

/// The default and Perl fixture builds normally report one identity and
/// collapse to it; two different builds are both named, never one picked.
#[test]
fn run_analyzer_version_names_every_distinct_build() {
    assert_eq!(run_analyzer_version(BTreeSet::new()), None);
    assert_eq!(
        run_analyzer_version(BTreeSet::from(["ripr 0.11.0 (abc)".to_string()])),
        Some("ripr 0.11.0 (abc)".to_string())
    );
    assert_eq!(
        run_analyzer_version(BTreeSet::from([
            "ripr 0.11.0 (abc)".to_string(),
            "ripr 0.11.0 (def-dirty)".to_string(),
        ])),
        Some("ripr 0.11.0 (abc); ripr 0.11.0 (def-dirty)".to_string())
    );
}

/// The live producer path: `run_corpus` records the `--version` of the
/// fixture build that ran the case. Removing the assignment in `run_corpus`
/// fails it. Run it as
/// `CARGO_TARGET_DIR=$PWD/target cargo test -p xtask -- --ignored run_corpus_names`.
#[test]
#[ignore = "builds and runs the ripr binary; needs CARGO_TARGET_DIR at the workspace target"]
fn run_corpus_names_the_build_that_ran_it() -> Result<(), String> {
    let dir = repo_corpus_dir();
    let mut corpus = load_corpus(&dir)?;
    let case = first_case(&dir)?;
    select_cases(&mut corpus, std::slice::from_ref(&case.case_id))?;
    let work = crate::tests::temp_dir("verdict-run-corpus-analyzer");
    let report = run_corpus(&dir, &corpus, &work)?;
    let built = analyzer_version(Path::new(&ripr_fixture_binary()?))?;
    assert!(built.starts_with("ripr "), "{built}");
    assert_eq!(report.analyzer_version, Some(built));
    Ok(())
}
