use super::*;
use crate::reports::verdict_corpus::{CORPUS_DIR, load_corpus};

fn repo_path(relative: &str) -> std::path::PathBuf {
    crate::dogfood::repo_rooted_fixture_path(relative)
}

/// The committed corpus with every citation removed, so each test states
/// exactly the citations it scores.
fn bare_corpus() -> Result<Corpus, String> {
    let mut corpus = load_corpus(&repo_path(CORPUS_DIR))?;
    for case in &mut corpus.cases {
        case.spec_examples.clear();
        case.axes.clear();
    }
    Ok(corpus)
}

fn cite(corpus: &mut Corpus, index: usize, ids: &[&str]) {
    if let Some(case) = corpus.cases.get_mut(index) {
        case.spec_examples = ids.iter().map(|id| id.to_string()).collect();
    }
}

fn specs(rows: &[(&str, &[usize])]) -> SpecExamples {
    rows.iter()
        .map(|(id, numbers)| {
            (
                id.to_string(),
                numbers.iter().copied().map(ExampleKey::Number).collect(),
            )
        })
        .collect()
}

fn ledger(text: &str) -> Result<Ledger, String> {
    toml::from_str(text).map_err(|err| err.to_string())
}

const LEDGER: &str = r#"
schema_version = "ripr_verdict_corpus_spec_coverage.v1"

[[spec]]
id = "RIPR-SPEC-0900"
scope = "in"

[[spec.waived]]
example = 3
reason = "every mutant is equivalent"

[[spec]]
id = "RIPR-SPEC-0901"
scope = "out"
reason = "CLI surface"

[[unmeasured]]
id = "RIPR-SPEC-0902"
reason = "prose examples"
"#;

fn fixture_specs() -> SpecExamples {
    specs(&[
        ("RIPR-SPEC-0900", &[1, 2, 3, 4]),
        ("RIPR-SPEC-0901", &[1, 2]),
        ("RIPR-SPEC-0902", &[]),
    ])
}

const AXIS_LEDGER: &str = r#"
schema_version = "ripr_verdict_corpus_spec_coverage.v1"

[[axis]]
id = "language_shape"
description = "shapes"
floor = 2

[[axis]]
id = "hostile_input"
description = "hostile"
floor = 1
"#;

fn tag(corpus: &mut Corpus, index: usize, axes: &[&str]) {
    if let Some(case) = corpus.cases.get_mut(index) {
        case.axes = axes.iter().map(|axis| axis.to_string()).collect();
    }
}

#[test]
fn axes_pass_at_their_floor_and_fail_below_it() -> Result<(), String> {
    let ledger = ledger(AXIS_LEDGER)?;
    let mut corpus = bare_corpus()?;
    tag(&mut corpus, 0, &["language_shape"]);
    tag(&mut corpus, 1, &["language_shape", "hostile_input"]);
    assert_eq!(axis_violations(&corpus, &ledger), Vec::<String>::new());
    assert_eq!(
        axis_counts(&corpus, &ledger),
        vec![
            ("language_shape".to_string(), 2, 2),
            ("hostile_input".to_string(), 1, 1)
        ]
    );
    tag(&mut corpus, 1, &["hostile_input"]);
    let violations = axis_violations(&corpus, &ledger);
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(
        violations[0].contains("axis `language_shape` holds 1 cases, below its")
            && violations[0].contains("floor 2"),
        "{violations:?}"
    );
    Ok(())
}

#[test]
fn coverage_violations_enforce_axis_floors_and_stay_quiet_without_axes() -> Result<(), String> {
    let mut corpus = bare_corpus()?;
    tag(&mut corpus, 0, &["language_shape"]);
    let text = coverage_violations(&corpus, &ledger(AXIS_LEDGER)?, &SpecExamples::new()).join("\n");
    assert!(
        text.contains("axis `language_shape` holds 1 cases"),
        "{text}"
    );
    assert!(
        text.contains("axis `hostile_input` holds 0 cases"),
        "{text}"
    );
    // A ledger with no [[axis]] declares nothing and prints nothing.
    let plain = ledger(LEDGER)?;
    assert!(axis_violations(&bare_corpus()?, &plain).is_empty());
    Ok(())
}

#[test]
fn a_blank_axis_id_is_rejected() -> Result<(), String> {
    let text = "schema_version = \"ripr_verdict_corpus_spec_coverage.v1\"\n[[axis]]\nid = \" \"\ndescription = \"d\"\nfloor = 0\n";
    let violations = axis_violations(&bare_corpus()?, &ledger(text)?);
    assert!(
        violations.iter().any(|v| v.contains("axis without an id")),
        "{violations:?}"
    );
    Ok(())
}

#[test]
fn undeclared_duplicate_and_repeated_axes_are_rejected() -> Result<(), String> {
    let doubled = format!(
        "{AXIS_LEDGER}\n[[axis]]\nid = \"hostile_input\"\ndescription = \" \"\nfloor = 0\n"
    );
    let mut corpus = bare_corpus()?;
    tag(
        &mut corpus,
        0,
        &["language_shape", "language_shape", "made_up"],
    );
    tag(&mut corpus, 1, &["language_shape"]);
    let text = axis_violations(&corpus, &ledger(&doubled)?).join("\n");
    for expected in [
        "declares axis `hostile_input` twice",
        "axis `hostile_input` without a description",
        "carries axis `language_shape` twice",
        "carries axis `made_up`, which spec-coverage.toml does not declare",
    ] {
        assert!(text.contains(expected), "missing `{expected}` in:\n{text}");
    }
    Ok(())
}

#[test]
fn numbered_examples_read_only_top_level_items_under_acceptance_examples() {
    let spec = "# RIPR-SPEC-0900: x\n\n## Behavior\n\n1. not an example\n\n## Acceptance Examples\n\nSource for 1 to 2:\n\n1. **First**: an item continued\n   over several lines\n   2. an indented line is a continuation, not an item\n2. Second.\n\n```text\n3. inside a fence\n```\n\n### Sub heading stays inside\n\n4. Fourth after a subheading.\n10. Tenth.\n\n## Test Mapping\n\n5. not an example\n";
    assert_eq!(
        numbered_examples(spec),
        [1, 2, 4, 10].into_iter().collect::<BTreeSet<_>>()
    );
    let prose = "## Acceptance Examples\n\n- serde `format_u8` scores false_actionable.\n- 2026 numbers stay prose.\n\n## Test Mapping\n";
    assert!(numbered_examples(prose).is_empty());
    assert!(numbered_examples("# no examples heading\n\n1. item\n").is_empty());
}

#[test]
fn numbered_examples_skip_tilde_and_long_fences_until_a_matching_close() {
    // A tilde fence hides its numbered lines; a backtick run inside it does
    // not close it, and a four-backtick fence survives a three-backtick line.
    let spec = "## Acceptance Examples\n\n1. First.\n\n~~~text\n2. tilde sample\n```\n3. still inside the tilde fence\n~~~\n\n````md\n```\n4. inside the long fence\n````\n\n5. Fifth.\n";
    assert_eq!(
        numbered_examples(spec),
        [1, 5].into_iter().collect::<BTreeSet<_>>()
    );
}

#[test]
fn spec_ids_come_from_the_spec_file_name() {
    assert_eq!(
        spec_id_of("RIPR-SPEC-0228-rust-field-write-observation.md").as_deref(),
        Some("RIPR-SPEC-0228")
    );
    assert_eq!(
        spec_id_of("RIPR-SPEC-0228.md").as_deref(),
        Some("RIPR-SPEC-0228")
    );
    assert_eq!(spec_id_of("README.md"), None);
    assert_eq!(spec_id_of("RIPR-SPEC-02x8-a.md"), None);
    assert_eq!(spec_id_of("RIPR-SPEC-02280-a.md"), None);
}

#[test]
fn example_ids_accept_only_the_canonical_spelling() {
    assert_eq!(
        parse_example_id("RIPR-SPEC-0227#10"),
        Some(("RIPR-SPEC-0227".to_string(), ExampleKey::Number(10)))
    );
    for bad in [
        "RIPR-SPEC-0227",
        "RIPR-SPEC-0227#",
        "RIPR-SPEC-0227#0",
        "RIPR-SPEC-0227#01",
        "RIPR-SPEC-227#1",
        "ripr-spec-0227#1",
        "RIPR-SPEC-0227 example 1",
        "RIPR-SPEC-0227#1a",
    ] {
        assert_eq!(parse_example_id(bad), None, "{bad}");
    }
}

#[test]
fn citations_of_malformed_unknown_or_unnumbered_examples_are_rejected() -> Result<(), String> {
    let ledger = ledger(LEDGER)?;
    let mut corpus = bare_corpus()?;
    cite(
        &mut corpus,
        0,
        &[
            "RIPR-SPEC-0900 example 1",
            "RIPR-SPEC-0999#1",
            "RIPR-SPEC-0900#7",
        ],
    );
    let violations = coverage_violations(&corpus, &ledger, &fixture_specs());
    let has = |needle: &str| violations.iter().any(|v| v.contains(needle));
    assert!(has("is not `RIPR-SPEC-NNNN#K`"), "{violations:#?}");
    assert!(
        has("no docs/specs file carries `RIPR-SPEC-0999`"),
        "{violations:#?}"
    );
    assert!(has("has no acceptance example 7"), "{violations:#?}");
    assert_eq!(violations.len(), 3, "{violations:#?}");
    Ok(())
}

#[test]
fn citing_an_out_of_scope_spec_is_rejected() -> Result<(), String> {
    let ledger = ledger(LEDGER)?;
    let mut corpus = bare_corpus()?;
    cite(&mut corpus, 0, &["RIPR-SPEC-0901#1"]);
    let violations = coverage_violations(&corpus, &ledger, &fixture_specs());
    assert!(
        violations.iter().any(|v| v.contains("out of scope")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn an_example_both_waived_and_covered_is_rejected() -> Result<(), String> {
    let ledger = ledger(LEDGER)?;
    let mut corpus = bare_corpus()?;
    cite(&mut corpus, 0, &["RIPR-SPEC-0900#3"]);
    let violations = coverage_violations(&corpus, &ledger, &fixture_specs());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`RIPR-SPEC-0900#3` is both waived")),
        "{violations:#?}"
    );
    cite(&mut corpus, 0, &["RIPR-SPEC-0900#1", "RIPR-SPEC-0900#2"]);
    let clean = coverage_violations(&corpus, &ledger, &fixture_specs());
    assert!(clean.is_empty(), "{clean:#?}");
    Ok(())
}

#[test]
fn ledger_must_name_every_spec_with_numbered_examples_and_only_real_ones() -> Result<(), String> {
    let ledger = ledger(LEDGER)?;
    let corpus = bare_corpus()?;
    let mut with_new = fixture_specs();
    with_new.insert(
        "RIPR-SPEC-0903".to_string(),
        [ExampleKey::Number(1)].into_iter().collect(),
    );
    let violations = coverage_violations(&corpus, &ledger, &with_new);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`RIPR-SPEC-0903` has numbered acceptance examples but is missing")),
        "{violations:#?}"
    );
    // A spec without numbered examples needs no entry.
    let mut with_prose = fixture_specs();
    with_prose.insert("RIPR-SPEC-0904".to_string(), BTreeSet::new());
    assert!(coverage_violations(&corpus, &ledger, &with_prose).is_empty());

    let mut gone = fixture_specs();
    gone.remove("RIPR-SPEC-0901");
    let violations = coverage_violations(&corpus, &ledger, &gone);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("names `RIPR-SPEC-0901`, but no docs/specs file")),
        "{violations:#?}"
    );

    let mut numbered_now = fixture_specs();
    numbered_now.insert(
        "RIPR-SPEC-0902".to_string(),
        [ExampleKey::Number(1)].into_iter().collect(),
    );
    let violations = coverage_violations(&corpus, &ledger, &numbered_now);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("lists `RIPR-SPEC-0902` as unmeasured, but it now has")),
        "{violations:#?}"
    );

    let bad_waiver = LEDGER.replace("example = 3", "example = 9");
    let violations = coverage_violations(&corpus, &self::ledger(&bad_waiver)?, &fixture_specs());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("waives `RIPR-SPEC-0900#9`, which is not")),
        "{violations:#?}"
    );

    let no_reason = LEDGER.replace("reason = \"CLI surface\"\n", "");
    let violations = coverage_violations(&corpus, &self::ledger(&no_reason)?, &fixture_specs());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("out of scope without a reason")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn coverage_counts_cited_in_scope_examples_over_the_unwaived_ones() -> Result<(), String> {
    let ledger = ledger(LEDGER)?;
    let mut corpus = bare_corpus()?;
    cite(&mut corpus, 0, &["RIPR-SPEC-0900#1"]);
    // A second case on the same example does not count twice.
    cite(&mut corpus, 1, &["RIPR-SPEC-0900#1", "RIPR-SPEC-0900#4"]);
    let coverage = spec_example_coverage(&corpus, &ledger, &fixture_specs());
    assert_eq!(coverage.in_scope_examples, 4);
    assert_eq!(coverage.covered_examples, 2);
    assert_eq!(coverage.waived_examples, 1);
    assert_eq!(
        (coverage.coverage.numerator, coverage.coverage.denominator),
        (2, 3)
    );
    assert_eq!(
        (coverage.accounted.numerator, coverage.accounted.denominator),
        (3, 4)
    );
    assert_eq!(coverage.in_scope_specs, 1);
    assert_eq!(coverage.out_of_scope_specs, 1);
    assert_eq!(
        coverage.unmeasured_specs,
        vec!["RIPR-SPEC-0902".to_string()]
    );
    let row = coverage.by_spec.first().ok_or("no row")?;
    assert_eq!(row.spec, "RIPR-SPEC-0900");
    assert_eq!((row.covered, row.waived), (2, 1));
    assert_eq!(row.uncovered, vec![ExampleKey::Number(2)]);
    Ok(())
}

fn locked(ids: &[&str]) -> Result<BTreeSet<(String, ExampleKey)>, String> {
    ids.iter()
        .map(|id| parse_example_id(id).ok_or_else(|| format!("bad lock id {id}")))
        .collect()
}

#[test]
fn lock_gate_fails_on_a_lost_example_and_invites_a_line_for_a_new_one() -> Result<(), String> {
    let mut ledger = ledger(LEDGER)?;
    ledger.locked = locked(&["RIPR-SPEC-0900#1", "RIPR-SPEC-0900#2"])?;
    let mut corpus = bare_corpus()?;
    cite(&mut corpus, 0, &["RIPR-SPEC-0900#1"]);
    let lost = spec_example_coverage(&corpus, &ledger, &fixture_specs());
    let err = floor_gate(&lost).err().ok_or("a lost example passed")?;
    assert!(err.contains("RIPR-SPEC-0900#2"), "{err}");
    assert!(!err.contains("RIPR-SPEC-0900#1,"), "{err}");
    assert!(err.contains("spec_examples"), "{err}");

    cite(&mut corpus, 1, &["RIPR-SPEC-0900#2"]);
    let equal = spec_example_coverage(&corpus, &ledger, &fixture_specs());
    assert_eq!(floor_gate(&equal)?, None);

    cite(&mut corpus, 2, &["RIPR-SPEC-0900#4"]);
    let above = spec_example_coverage(&corpus, &ledger, &fixture_specs());
    let note = floor_gate(&above)?.ok_or("no lock note for a new example")?;
    assert!(note.contains("RIPR-SPEC-0900#4"), "{note}");
    assert!(note.contains(LOCK_FILE), "{note}");
    assert_eq!(above.locked_examples, 2);

    // A count cannot hide a swap: locking #1 and #2 while #2 loses its case
    // and #4 gains one is still a loss.
    let mut swapped = bare_corpus()?;
    cite(&mut swapped, 0, &["RIPR-SPEC-0900#1"]);
    cite(&mut swapped, 1, &["RIPR-SPEC-0900#4"]);
    let swap = spec_example_coverage(&swapped, &ledger, &fixture_specs());
    let swap_err = floor_gate(&swap)
        .err()
        .ok_or("a swap kept the count and passed")?;
    assert!(swap_err.contains("RIPR-SPEC-0900#2"), "{swap_err}");

    let mut stale = ledger.clone();
    stale.locked = locked(&["RIPR-SPEC-0900#9"])?;
    let violations = coverage_violations(&corpus, &stale, &fixture_specs());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("locks `RIPR-SPEC-0900#9`")),
        "{violations:#?}"
    );
    Ok(())
}

#[test]
fn lock_files_parse_sorted_unique_entries_and_reject_the_rest() -> Result<(), String> {
    let ok = "# comment\n\nRIPR-SPEC-0243#9\nRIPR-SPEC-0243#10\nRIPR-SPEC-0243#empty-table\nRIPR-SPEC-0245#1\n";
    assert_eq!(parse_lock(ok, "lock")?.len(), 4);
    let twice = parse_lock("RIPR-SPEC-0243#9\nRIPR-SPEC-0243#9\n", "lock")
        .err()
        .ok_or("duplicate accepted")?;
    assert!(
        twice.contains("lock:2") && twice.contains("twice"),
        "{twice}"
    );
    let unordered = parse_lock("RIPR-SPEC-0243#10\nRIPR-SPEC-0243#9\n", "lock")
        .err()
        .ok_or("unordered accepted")?;
    assert!(unordered.contains("out of order"), "{unordered}");
    let slug_first = parse_lock("RIPR-SPEC-0243#a-b\nRIPR-SPEC-0243#9\n", "lock")
        .err()
        .ok_or("slug before number accepted")?;
    assert!(slug_first.contains("out of order"), "{slug_first}");
    let junk = parse_lock("RIPR-SPEC-0243\n", "lock")
        .err()
        .ok_or("junk accepted")?;
    assert!(junk.contains("not `RIPR-SPEC-NNNN#"), "{junk}");
    Ok(())
}

fn scope_corpus(name: &str, inline_specs: &str) -> std::path::PathBuf {
    let dir = crate::tests::temp_dir(name);
    crate::tests::write(
        &dir.join(LEDGER_FILE),
        &format!("schema_version = \"{LEDGER_SCHEMA}\"\n{inline_specs}"),
    );
    crate::tests::write(&dir.join(LOCK_FILE), "");
    dir
}

#[test]
fn spec_scope_files_add_in_scope_out_of_scope_and_unmeasured_specs() -> Result<(), String> {
    let dir = scope_corpus(
        "spec-scope-files",
        "[[spec]]\nid = \"RIPR-SPEC-0001\"\nscope = \"in\"\n",
    );
    crate::tests::write(
        &dir.join("spec-scopes/RIPR-SPEC-0002.toml"),
        "id = \"RIPR-SPEC-0002\"\nscope = \"out\"\nreason = \"not this language\"\n\n[[waived]]\nexample = 1\nreason = \"x\"\n",
    );
    crate::tests::write(
        &dir.join("spec-scopes/RIPR-SPEC-0003.toml"),
        "id = \"RIPR-SPEC-0003\"\nunmeasured = true\nreason = \"prose examples\"\n",
    );
    crate::tests::write(
        &dir.join("spec-scopes/RIPR-SPEC-0004.toml"),
        "id = \"RIPR-SPEC-0004\"\nscope = \"in\"\n",
    );

    let ledger = load_ledger(&dir)?;

    let ids: Vec<&str> = ledger.spec.iter().map(|spec| spec.id.as_str()).collect();
    assert_eq!(ids, ["RIPR-SPEC-0001", "RIPR-SPEC-0002", "RIPR-SPEC-0004"]);
    assert_eq!(ledger.spec[1].scope, Scope::Out);
    assert_eq!(ledger.spec[1].waived.len(), 1);
    assert_eq!(ledger.unmeasured.len(), 1);
    assert_eq!(ledger.unmeasured[0].id, "RIPR-SPEC-0003");
    Ok(())
}

#[test]
fn spec_scope_files_fail_closed_on_a_wrong_name_a_missing_field_or_a_non_toml_entry()
-> Result<(), String> {
    let wrong_name = scope_corpus("spec-scope-wrong-name", "");
    crate::tests::write(
        &wrong_name.join("spec-scopes/RIPR-SPEC-0009.toml"),
        "id = \"RIPR-SPEC-0010\"\nscope = \"in\"\n",
    );
    let error = load_ledger(&wrong_name)
        .err()
        .ok_or("wrong stem accepted")?;
    assert!(
        error.contains("name the file `RIPR-SPEC-0010.toml`"),
        "{error}"
    );

    let no_scope = scope_corpus("spec-scope-no-scope", "");
    crate::tests::write(
        &no_scope.join("spec-scopes/RIPR-SPEC-0009.toml"),
        "id = \"RIPR-SPEC-0009\"\n",
    );
    let error = load_ledger(&no_scope).err().ok_or("no scope accepted")?;
    assert!(error.contains("needs `scope"), "{error}");

    let no_reason = scope_corpus("spec-scope-no-reason", "");
    crate::tests::write(
        &no_reason.join("spec-scopes/RIPR-SPEC-0009.toml"),
        "id = \"RIPR-SPEC-0009\"\nunmeasured = true\n",
    );
    let error = load_ledger(&no_reason).err().ok_or("no reason accepted")?;
    assert!(error.contains("without a `reason`"), "{error}");

    let stray = scope_corpus("spec-scope-stray", "");
    crate::tests::write(&stray.join("spec-scopes/notes.md"), "stray");
    let error = load_ledger(&stray).err().ok_or("stray file accepted")?;
    assert!(error.contains("not a `.toml` spec-scope file"), "{error}");

    let not_a_dir = scope_corpus("spec-scope-not-a-dir", "");
    crate::tests::write(&not_a_dir.join("spec-scopes"), "a file");
    let error = load_ledger(&not_a_dir)
        .err()
        .ok_or("file accepted as dir")?;
    assert!(error.contains("read "), "{error}");
    Ok(())
}

#[test]
fn a_spec_named_inline_and_in_a_scope_file_is_reported_twice() -> Result<(), String> {
    let dir = scope_corpus(
        "spec-scope-duplicate",
        "[[spec]]\nid = \"RIPR-SPEC-0001\"\nscope = \"in\"\n",
    );
    crate::tests::write(
        &dir.join("spec-scopes/RIPR-SPEC-0001.toml"),
        "id = \"RIPR-SPEC-0001\"\nscope = \"in\"\n",
    );
    let ledger = load_ledger(&dir)?;
    let specs = scan_specs(&repo_path(SPECS_DIR))?;
    let corpus = bare_corpus()?;

    let violations = coverage_violations(&corpus, &ledger, &specs);

    assert!(
        violations
            .iter()
            .any(|v| v.contains("names `RIPR-SPEC-0001` twice")),
        "{violations:?}"
    );
    Ok(())
}

#[test]
fn committed_ledger_is_valid_and_locks_every_covered_example() -> Result<(), String> {
    let corpus = load_corpus(&repo_path(CORPUS_DIR))?;
    let ledger = load_ledger(&repo_path(CORPUS_DIR))?;
    let specs = scan_specs(&repo_path(SPECS_DIR))?;
    let violations = coverage_violations(&corpus, &ledger, &specs);
    assert!(violations.is_empty(), "{violations:#?}");
    let coverage = spec_example_coverage(&corpus, &ledger, &specs);
    assert_eq!(
        floor_gate(&coverage)?,
        None,
        "{LOCK_FILE} does not list every covered example"
    );
    // The backfilled spec cases: RIPR-SPEC-0227 examples 10 and 11 come from
    // the older checkout and accounts cases.
    for (case, id) in [
        ("checkout-withdraw-sibling-variant", "RIPR-SPEC-0227#10"),
        ("accounts-parse-too-long-variant", "RIPR-SPEC-0227#11"),
    ] {
        assert!(
            corpus
                .cases
                .iter()
                .any(|c| c.case_id == case && c.spec_examples.iter().any(|e| e == id)),
            "{case} does not cite {id}"
        );
    }

    let via_corpus = spec_example_coverage_for_corpus(&repo_path(CORPUS_DIR))?;
    assert_eq!(via_corpus.coverage.numerator, coverage.coverage.numerator);
    assert_eq!(
        via_corpus.coverage.denominator,
        coverage.coverage.denominator
    );
    Ok(())
}

#[test]
fn spec_example_coverage_for_a_tempdir_does_not_scan_the_repo_specs() -> Result<(), String> {
    let dir = crate::tests::temp_dir("spec-example-coverage-isolated");
    crate::tests::write(
        &dir.join("corpus.json"),
        r#"{
  "schema_version": "ripr_verdict_corpus.v1",
  "kind": "ripr_verdict_corpus",
  "spec": "RIPR-SPEC-0219",
  "description": "isolated",
  "label_method": "isolated",
  "verdict_projection": "isolated",
  "non_claims": []
}"#,
    );
    std::fs::create_dir(dir.join("subjects")).map_err(|err| err.to_string())?;
    std::fs::create_dir(dir.join("cases")).map_err(|err| err.to_string())?;
    crate::tests::write(
        &dir.join(LEDGER_FILE),
        r#"schema_version = "ripr_verdict_corpus_spec_coverage.v1"
"#,
    );
    crate::tests::write(&dir.join(LOCK_FILE), "");
    let err = spec_example_coverage_for_corpus(&dir)
        .err()
        .ok_or("a tempdir corpus must not pick up this repository's docs/specs")?;
    assert!(
        err.contains(&format!("no {SPECS_DIR} beside")) && err.contains("not from CWD"),
        "isolation must refuse a missing fixtures-parent specs dir, got {err}"
    );
    assert!(
        !err.contains("missing from") && !err.contains("RIPR-SPEC-"),
        "isolation must not be a validation error against this repo's specs: {err}"
    );
    Ok(())
}

#[test]
fn spec_example_coverage_for_corpus_fails_when_the_ledger_omits_a_numbered_spec()
-> Result<(), String> {
    let root = crate::tests::temp_dir("spec-example-coverage-omitted-spec");
    let corpus_dir = root.join("fixtures/omitted-spec-corpus");
    crate::tests::write(
        &corpus_dir.join("corpus.json"),
        r#"{
  "schema_version": "ripr_verdict_corpus.v1",
  "kind": "ripr_verdict_corpus",
  "spec": "RIPR-SPEC-0219",
  "description": "isolated",
  "label_method": "isolated",
  "verdict_projection": "isolated",
  "non_claims": ["registration control; no analyzer or runtime claim"]
}"#,
    );
    std::fs::create_dir(corpus_dir.join("subjects")).map_err(|err| err.to_string())?;
    std::fs::create_dir(corpus_dir.join("cases")).map_err(|err| err.to_string())?;
    crate::tests::write(
        &corpus_dir.join(LEDGER_FILE),
        r#"schema_version = "ripr_verdict_corpus_spec_coverage.v1"
"#,
    );
    crate::tests::write(&corpus_dir.join(LOCK_FILE), "");
    crate::tests::write(
        &root.join("docs/specs/RIPR-SPEC-0900-omitted.md"),
        "# Omitted\n\n## Acceptance Examples\n\n1. A numbered example.\n",
    );
    let err = spec_example_coverage_for_corpus(&corpus_dir)
        .err()
        .ok_or("an omitted numbered spec must fail the board producer")?;
    assert!(
        err.contains("RIPR-SPEC-0900") && err.contains("missing from"),
        "omitted spec must fail closed, got {err}"
    );
    // A stale `[[unmeasured]]` entry is refused once its spec is numbered; it
    // must not stand in for the explicit `[[spec]]` scope.
    crate::tests::write(
        &corpus_dir.join(LEDGER_FILE),
        r#"schema_version = "ripr_verdict_corpus_spec_coverage.v1"

[[unmeasured]]
id = "RIPR-SPEC-0900"
reason = "prose examples"
"#,
    );
    let err = spec_example_coverage_for_corpus(&corpus_dir)
        .err()
        .ok_or("numbering an unmeasured spec must fail the coverage producer")?;
    assert!(
        err.contains("lists `RIPR-SPEC-0900` as unmeasured, but it now has")
            && err.contains("`RIPR-SPEC-0900` has numbered acceptance examples but is missing"),
        "a stale unmeasured entry must not masquerade as a scoped spec: {err}"
    );
    Ok(())
}

#[test]
fn spec_example_coverage_for_corpus_fails_when_a_citing_case_names_no_subject() -> Result<(), String>
{
    let root = crate::tests::temp_dir("spec-example-coverage-unknown-subject");
    let corpus_dir = root.join("fixtures/unknown-subject-corpus");
    crate::tests::write(
        &corpus_dir.join("corpus.json"),
        r#"{
  "schema_version": "ripr_verdict_corpus.v1",
  "kind": "ripr_verdict_corpus",
  "spec": "RIPR-SPEC-0219",
  "description": "isolated",
  "label_method": "isolated",
  "verdict_projection": "isolated",
  "non_claims": ["not a product analyzer claim"]
}"#,
    );
    std::fs::create_dir(corpus_dir.join("subjects")).map_err(|err| err.to_string())?;
    std::fs::create_dir(corpus_dir.join("cases")).map_err(|err| err.to_string())?;
    crate::tests::write(
        &corpus_dir.join("cases/cites-unknown-subject.json"),
        r#"{
  "case_id": "cites-unknown-subject",
  "subject_id": "missing-subject",
  "diff": "cases/cites-unknown-subject.diff",
  "anchor": {"file": "src/lib.rs", "line": 1},
  "edit_kind": "behavior_change",
  "behavior_family": "x",
  "test_shape": "x",
  "hard_case": null,
  "truth": {
    "state": "discriminated",
    "method": "x",
    "test_command": "cargo test",
    "toolchain": "x",
    "mutants": []
  },
  "expected": {
    "ideal_verdict": "credited",
    "acceptable_verdicts": ["credited"]
  },
  "reasoning": "x",
  "labeling_observation": {
    "ripr_commit": "x",
    "full_checkout_verdict": "credited",
    "full_checkout_classifications": [],
    "excerpt_parity": "x"
  },
  "spec_examples": ["RIPR-SPEC-0900#1"]
}"#,
    );
    crate::tests::write(
        &corpus_dir.join(LEDGER_FILE),
        r#"schema_version = "ripr_verdict_corpus_spec_coverage.v1"

[[spec]]
id = "RIPR-SPEC-0900"
scope = "in"
"#,
    );
    crate::tests::write(&corpus_dir.join(LOCK_FILE), "");
    crate::tests::write(
        &root.join("docs/specs/RIPR-SPEC-0900-unknown-subject.md"),
        "# Unknown subject\n\n## Acceptance Examples\n\n1. A numbered example.\n",
    );

    let corpus = load_corpus(&corpus_dir)?;
    let ledger = load_ledger(&corpus_dir)?;
    let specs = scan_specs(&specs_dir_for_corpus(&corpus_dir)?)?;
    let coverage_only = coverage_violations(&corpus, &ledger, &specs);
    assert!(
        coverage_only.is_empty(),
        "coverage law alone must not catch the unknown subject: {coverage_only:#?}"
    );
    assert_eq!(
        spec_example_coverage(&corpus, &ledger, &specs).covered_examples,
        1,
        "the citation would still raise the board rate without corpus validation"
    );

    let err = spec_example_coverage_for_corpus(&corpus_dir)
        .err()
        .ok_or("an unknown-subject citation must fail the board producer")?;
    assert!(
        err.contains("unknown subject") && err.contains("missing-subject"),
        "unknown subject must fail closed, got {err}"
    );
    Ok(())
}

#[test]
fn slug_examples_are_read_in_order_next_to_numbered_ones() {
    let spec = "## Acceptance Examples\n\n1. **First**: legacy.\n\n- example `empty-table`: a slug item\n  continued here.\n- example `mock-count`: another.\n- example `Not_A_Slug`: prose.\n- example `trailing-`: prose.\n- example `double--hyphen`: prose.\n- example `9lives`: prose.\n\n```text\n- example `fenced-slug`: ignored\n```\n\n## Test Mapping\n\n- example `outside-slug`: ignored\n";
    assert_eq!(
        acceptance_items(spec),
        vec![
            ExampleKey::Number(1),
            ExampleKey::Slug("empty-table".to_string()),
            ExampleKey::Slug("mock-count".to_string()),
        ]
    );
    // Slugs never leak into the numbered view.
    assert_eq!(
        numbered_examples(spec),
        [1].into_iter().collect::<BTreeSet<_>>()
    );
}

#[test]
fn slug_examples_must_be_unique_and_alphabetical() {
    let ordered =
        acceptance_items("## Acceptance Examples\n\n- example `a-one`: x\n- example `b-two`: y\n");
    assert_eq!(slug_order_violation(&ordered), None);
    let swapped =
        acceptance_items("## Acceptance Examples\n\n- example `b-two`: y\n- example `a-one`: x\n");
    let problem = slug_order_violation(&swapped).unwrap_or_default();
    assert!(
        problem.contains("`b-two` is listed before `a-one`"),
        "{problem}"
    );
    let twice =
        acceptance_items("## Acceptance Examples\n\n- example `a-one`: x\n- example `a-one`: y\n");
    let problem = slug_order_violation(&twice).unwrap_or_default();
    assert!(problem.contains("`a-one` is listed twice"), "{problem}");
}

#[test]
fn scanning_specs_rejects_unordered_slug_examples() -> Result<(), String> {
    let dir = crate::tests::temp_dir("slug-order");
    let write = |name: &str, body: &str| crate::tests::write(&dir.join(name), body);
    write(
        "RIPR-SPEC-0910-ordered.md",
        "# RIPR-SPEC-0910: x\n\n## Acceptance Examples\n\n- example `a-one`: x\n- example `b-two`: y\n",
    );
    let found = scan_specs(&dir)?;
    assert_eq!(
        found.get("RIPR-SPEC-0910").map(BTreeSet::len),
        Some(2),
        "{found:?}"
    );
    write(
        "RIPR-SPEC-0911-unordered.md",
        "# RIPR-SPEC-0911: x\n\n## Acceptance Examples\n\n- example `b-two`: y\n- example `a-one`: x\n",
    );
    let err = scan_specs(&dir).err().unwrap_or_default();
    assert!(
        err.contains("RIPR-SPEC-0911") && err.contains("alphabetical"),
        "{err}"
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn slug_example_ids_parse_and_reject_near_misses() {
    assert_eq!(
        parse_example_id("RIPR-SPEC-0243#mock-call-count"),
        Some((
            "RIPR-SPEC-0243".to_string(),
            ExampleKey::Slug("mock-call-count".to_string())
        ))
    );
    for bad in [
        "RIPR-SPEC-0243#Mock-Count",
        "RIPR-SPEC-0243#mock_count",
        "RIPR-SPEC-0243#mock--count",
        "RIPR-SPEC-0243#mock-",
        "RIPR-SPEC-0243#-mock",
        "RIPR-SPEC-0243#9lives",
    ] {
        assert_eq!(parse_example_id(bad), None, "{bad}");
    }
}

#[test]
fn slug_examples_count_cite_waive_and_report_like_numbered_ones() -> Result<(), String> {
    let ledger = ledger(
        r#"
schema_version = "ripr_verdict_corpus_spec_coverage.v1"

[[spec]]
id = "RIPR-SPEC-0900"
scope = "in"

[[spec.waived]]
example = "equivalent-mutant"
reason = "every mutant is equivalent"
"#,
    )?;
    let mut specs = SpecExamples::new();
    specs.insert(
        "RIPR-SPEC-0900".to_string(),
        [
            ExampleKey::Number(1),
            ExampleKey::Slug("empty-table".to_string()),
            ExampleKey::Slug("equivalent-mutant".to_string()),
            ExampleKey::Slug("mock-count".to_string()),
        ]
        .into_iter()
        .collect(),
    );
    let mut corpus = bare_corpus()?;
    cite(
        &mut corpus,
        0,
        &["RIPR-SPEC-0900#1", "RIPR-SPEC-0900#empty-table"],
    );
    assert!(coverage_violations(&corpus, &ledger, &specs).is_empty());
    let coverage = spec_example_coverage(&corpus, &ledger, &specs);
    assert_eq!(coverage.in_scope_examples, 4);
    assert_eq!(coverage.covered_examples, 2);
    assert_eq!(coverage.waived_examples, 1);
    let row = coverage.by_spec.first().ok_or("no row")?;
    assert_eq!(
        row.uncovered,
        vec![ExampleKey::Slug("mock-count".to_string())]
    );
    // Citing a slug the spec does not carry, or a waived one, is rejected.
    cite(
        &mut corpus,
        0,
        &["RIPR-SPEC-0900#missing", "RIPR-SPEC-0900#equivalent-mutant"],
    );
    let text = coverage_violations(&corpus, &ledger, &specs).join("\n");
    assert!(text.contains("has no acceptance example missing"), "{text}");
    assert!(
        text.contains("`RIPR-SPEC-0900#equivalent-mutant` is both waived"),
        "{text}"
    );
    // The report serializes numbers as numbers and slugs as strings.
    let json = serde_json::to_string(&ExampleKey::Number(7)).map_err(|e| e.to_string())?;
    assert_eq!(json, "7");
    let json =
        serde_json::to_string(&ExampleKey::Slug("a-b".to_string())).map_err(|e| e.to_string())?;
    assert_eq!(json, "\"a-b\"");
    Ok(())
}

fn spec_in_scope_example_count_pin_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| {
            let code = line.split("//").next().unwrap_or(line);
            if code.contains("spec.in_scope_examples") {
                Some(line.trim().to_string())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn spec_example_count_pin_scan_catches_multiline_and_other_comparisons() {
    let pin = |snippet: &str| !spec_in_scope_example_count_pin_lines(snippet).is_empty();
    assert!(pin("assert!(spec.in_scope_examples >= 42);"));
    assert!(pin("assert_eq!(spec.in_scope_examples, 43);"));
    assert!(pin("assert_ne!(spec.in_scope_examples, 0);"));
    assert!(pin("assert!(spec.in_scope_examples == 1);"));
    assert!(pin("assert_eq!(\n    spec.in_scope_examples,\n    43,\n);"));
    assert!(!pin("// gate on spec.in_scope_examples, not counts"));
    assert!(!pin("assert_eq!(spec.uncovered, Vec::new());"));
}

#[test]
fn committed_corpus_tests_do_not_pin_spec_example_counts() -> Result<(), String> {
    // Parallel corpus PRs used to conflict on shared `in_scope_examples` literals
    // in `verdict_corpus_tests.rs` (#9859). The ledger's uncovered list and
    // `spec-examples.lock` are the gate; committed corpus tests must not pin counts.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/reports/verdict_corpus_tests.rs");
    let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
    let pins = spec_in_scope_example_count_pin_lines(&text);
    if let Some(line) = pins.first() {
        return Err(format!(
            "gate on spec.uncovered, not example count (#9859): {line}"
        ));
    }
    Ok(())
}

#[test]
fn abstaining_reject_examples_open_with_reject_and_pin_an_unresolved_outcome() {
    let spec = "## Behavior\n\n1. Reject: not an example; it stays unresolved.\n\n## Acceptance Examples\n\n1. Accept: a resolved row stays unresolved elsewhere.\n2. Reject: a computed argument keeps the operand unknown.\n3. A plain item that does not resolve and rejects nothing by keyword.\n6. Rejects is a different word, and it does not resolve.\n7. Reject (#1): a parenthesized reject that does not resolve.\n8. Reject: the relation through a comment-only use.\n9. Reject: the real edit whose only row binds a string, so the verdict\n   stays `infection_unknown` (`case-name`).\n10. Reject: a route-only item.\n\n    A later paragraph says it stays unresolved.\n\n```text\n4. Reject: inside a fence does not resolve\n```\n\n- example `shadowed-name`: Reject: a shadowed binding; the earlier stop is kept.\n- example `route-name`: Reject: a shadowed binding.\n- example `kept-name`: Accept: the plain binding.\n\n## Test Mapping\n\n5. Reject: not an example; it does not resolve\n";
    // A Reject item counts only when its text, continuation lines included,
    // pins the outcome; a route-only Reject (8, 10, `route-name`) is left out,
    // and a blank line ends an item's text (10).
    assert_eq!(
        abstaining_reject_examples(spec),
        [
            ExampleKey::Number(2),
            ExampleKey::Number(7),
            ExampleKey::Number(9),
            ExampleKey::Slug("shadowed-name".to_string())
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    // The key parser is shared, so the keys stay exactly the acceptance items.
    assert_eq!(
        acceptance_items(spec),
        vec![
            ExampleKey::Number(1),
            ExampleKey::Number(2),
            ExampleKey::Number(3),
            ExampleKey::Number(6),
            ExampleKey::Number(7),
            ExampleKey::Number(8),
            ExampleKey::Number(9),
            ExampleKey::Number(10),
            ExampleKey::Slug("shadowed-name".to_string()),
            ExampleKey::Slug("route-name".to_string()),
            ExampleKey::Slug("kept-name".to_string()),
        ]
    );
}

#[test]
fn abstain_marked_examples_count_only_when_the_marker_opens_the_item() {
    let spec = "## Behavior\n\n1. [abstain] Accept: not an example.\n\n## Acceptance Examples\n\n1. [abstain] Accept: a bench helper reads zero findings.\n2. [abstain] **Bold lead**: `no_static_path` plus a named limit.\n3. Accept: a helper [abstain] marked mid-sentence.\n4. [abstained] Accept: a different token.\n5. [abstain]\n   Accept: the text starts on the next line.\n6. Accept: a credited twin.\n\n```text\n7. [abstain] inside a fence\n```\n\n- example `marked-slug`: [abstain] Accept: the slug form.\n- example `plain-slug`: Accept: the plain slug.\n";
    // Only the leading token marks an item: a mid-sentence marker (3), a
    // longer token (4), a plain twin (6), a fenced line (7) and text outside
    // the examples section are left out.
    assert_eq!(
        abstaining_reject_examples(spec),
        [
            ExampleKey::Number(1),
            ExampleKey::Number(2),
            ExampleKey::Number(5),
            ExampleKey::Slug("marked-slug".to_string())
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
}

#[test]
fn reject_example_ids_read_the_owning_repository_specs_and_none_for_a_tempdir() -> Result<(), String>
{
    let ids = abstaining_reject_example_ids_for_corpus(&repo_path(CORPUS_DIR))?;
    // RIPR-SPEC-0163 example 4 reads "Reject: a computed next state ... keeps
    // the operand unknown", example 1 reads "Accept: ...", and RIPR-SPEC-0157
    // example 8 only forbids a route ("the relation through a comment/string-
    // only use"), so a test may still catch the change another way.
    assert!(ids.contains("RIPR-SPEC-0163#4"), "{ids:?}");
    assert!(!ids.contains("RIPR-SPEC-0163#1"), "{ids:?}");
    assert!(!ids.contains("RIPR-SPEC-0157#8"), "{ids:?}");
    // The phrase sits on a continuation line of RIPR-SPEC-0158 example 12.
    assert!(ids.contains("RIPR-SPEC-0158#12"), "{ids:?}");
    // RIPR-SPEC-0154 example 7 opens with the `[abstain]` marker; its split
    // twin, example 3 (the production predicate still seeds a probe), does
    // not.
    assert!(ids.contains("RIPR-SPEC-0154#7"), "{ids:?}");
    assert!(!ids.contains("RIPR-SPEC-0154#3"), "{ids:?}");
    let dir = std::env::temp_dir().join(format!("ripr-reject-ids-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let none = abstaining_reject_example_ids_for_corpus(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(none?, BTreeSet::new());
    Ok(())
}
