use super::{
    CORPUS_SCHEMA, ExactCandidateExecution, FamilyDisposition, FamilyRow, REQUIRED_CONTROL_IDS,
    REQUIRED_FAMILY_IDS, REQUIRED_TAMPER_OPERATION_IDS, load_committed_corpus, load_corpus,
    owner_test_file, validate_corpus, validate_test_anchor,
};

#[test]
fn committed_corpus_passes_offline_validation() -> Result<(), String> {
    let corpus = load_committed_corpus()?;
    validate_corpus(&corpus)
}

#[test]
fn missing_family_is_rejected() -> Result<(), String> {
    let mut corpus = load_committed_corpus()?;
    corpus
        .families
        .retain(|row| row.id != REQUIRED_FAMILY_IDS[0]);
    let error = match validate_corpus(&corpus) {
        Err(error) => error,
        Ok(()) => return Err("missing family must fail".to_string()),
    };
    if !error.contains(REQUIRED_FAMILY_IDS[0]) {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn exact_candidate_pass_on_family_is_rejected_in_this_slice() -> Result<(), String> {
    let mut corpus = load_committed_corpus()?;
    corpus.families[0].exact_candidate_execution = ExactCandidateExecution::Passed;
    let error = match validate_corpus(&corpus) {
        Err(error) => error,
        Ok(()) => return Err("passed exact candidate must fail in this corpus slice".to_string()),
    };
    if !error.contains("exact_candidate_execution") {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn required_denominators_are_stable() -> Result<(), String> {
    if REQUIRED_FAMILY_IDS.len() != 6 {
        return Err("issue #4515 family denominator changed unexpectedly".to_string());
    }
    if REQUIRED_TAMPER_OPERATION_IDS.len() != 11 {
        return Err("tamper operation denominator changed unexpectedly".to_string());
    }
    if REQUIRED_CONTROL_IDS.len() != 9 {
        return Err("required control denominator changed unexpectedly".to_string());
    }
    if CORPUS_SCHEMA != "cache_payload_tamper_recovery_corpus.v1" {
        return Err("corpus schema token changed unexpectedly".to_string());
    }
    Ok(())
}

#[test]
fn malformed_json_is_rejected() -> Result<(), String> {
    let error = match load_corpus("{") {
        Err(error) => error,
        Ok(_) => return Err("malformed corpus must fail to parse".to_string()),
    };
    if !error.contains("corpus JSON") {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn extra_family_with_passed_execution_is_rejected() -> Result<(), String> {
    let mut corpus = load_committed_corpus()?;
    corpus.families.push(FamilyRow {
        id: "unexpected_family".to_string(),
        disposition: FamilyDisposition::IncludedAndExercised,
        library_producer_test: None,
        library_consumer_test: None,
        exact_candidate_execution: ExactCandidateExecution::Passed,
    });
    let error = match validate_corpus(&corpus) {
        Err(error) => error,
        Ok(()) => return Err("extra passed family must fail".to_string()),
    };
    if !error.contains("unexpected_family") {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn stale_test_symbol_in_existing_file_is_rejected() -> Result<(), String> {
    let mut corpus = load_committed_corpus()?;
    corpus.families[0].library_producer_test = Some(
        "crates/ripr/src/analysis/facts/build.rs::tests::this_test_name_does_not_exist".to_string(),
    );
    let error = match validate_corpus(&corpus) {
        Err(error) => error,
        Ok(()) => return Err("stale test symbol must fail".to_string()),
    };
    if !error.contains("this_test_name_does_not_exist") {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn owner_anchor_resolves_out_of_line_tests_module() -> Result<(), String> {
    // This module's own tests live in the owner-local `tests.rs` (#15193), so
    // the owner anchor must still resolve after the move.
    let owner = "xtask/src/cache_payload_tamper_recovery/mod.rs";
    validate_test_anchor(&format!("{owner}::tests::missing_family_is_rejected"))?;
    // Only a `tests::` symbol path follows the owner-local file; another module
    // path keeps reading the owner alone and fails for an out-of-line test.
    let error = match validate_test_anchor(&format!("{owner}::helpers::missing_family_is_rejected"))
    {
        Err(error) => error,
        Ok(()) => return Err("a non-tests module must not read tests.rs".to_string()),
    };
    if !error.contains("must name a test function declared in") {
        return Err(format!("unexpected error: {error}"));
    }
    // A nested or empty module segment does not name the direct test.
    for malformed in [
        "tests::typo::missing_family_is_rejected",
        "tests::::missing_family_is_rejected",
    ] {
        if validate_test_anchor(&format!("{owner}::{malformed}")).is_ok() {
            return Err(format!("{malformed} must not resolve through tests.rs"));
        }
    }
    // A stale name that is a prefix of a real test is not that test.
    let prefix = validate_test_anchor(&format!("{owner}::tests::missing_family_is_"));
    if prefix.is_ok() {
        return Err("a prefix of a test name must not resolve".to_string());
    }
    Ok(())
}

#[test]
fn owner_test_file_follows_the_owner_local_convention() {
    let cases = [
        (
            "crates/ripr/src/analysis/facts/build.rs",
            Some("crates/ripr/src/analysis/facts/build/tests.rs"),
        ),
        (
            "crates/ripr/src/lsp/mod.rs",
            Some("crates/ripr/src/lsp/tests.rs"),
        ),
        ("crates/ripr/src/lib.rs", Some("crates/ripr/src/tests.rs")),
        ("xtask/src/main.rs", Some("xtask/src/tests.rs")),
        ("crates/ripr/README.md", None),
    ];
    for (owner, expected) in cases {
        assert_eq!(
            owner_test_file(owner, "tests::case").as_deref(),
            expected,
            "owner {owner}"
        );
    }
    assert_eq!(owner_test_file("crates/ripr/src/a.rs", "other::case"), None);
    assert_eq!(
        owner_test_file("crates/ripr/src/a.rs", "tests::nested::case"),
        None
    );
    assert_eq!(owner_test_file("crates/ripr/src/a.rs", "tests::"), None);
}
