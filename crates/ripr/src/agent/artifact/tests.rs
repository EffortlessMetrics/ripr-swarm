#![cfg(not(ripr_lib_test_skip = "agent"))]
#[test]
fn generated_at_override_is_exact_or_refused_and_only_unset_reads_the_clock() {
    use std::env::VarError;
    let clock = || "unix_ms:42".to_string();
    // Unset and empty fall back to the clock.
    assert_eq!(
        super::artifact_generated_at_from(Err(VarError::NotPresent), clock),
        Ok("unix_ms:42".to_string())
    );
    assert_eq!(
        super::artifact_generated_at_from(Ok(String::new()), clock),
        Ok("unix_ms:42".to_string())
    );
    // A canonical value is used verbatim and the clock is not consulted.
    for accepted in [
        "unix_ms:0",
        "unix_ms:1778179200000",
        "unix_ms:18446744073709551615",
    ] {
        assert_eq!(
            super::artifact_generated_at_from(Ok(accepted.to_string()), || {
                "clock-consulted".to_string()
            }),
            Ok(accepted.to_string()),
            "{accepted}"
        );
    }
    // Anything else is refused by name, never replaced by the clock.
    for refused in [
        "1778179200000",
        "unix_ms:",
        "unix_ms:-1",
        "unix_ms:+1",
        "unix_ms:007",
        "unix_ms:1.5",
        "unix_ms:18446744073709551616",
        " unix_ms:1",
        "unix_ms:1 ",
        "UNIX_MS:1",
        "unix_s:1",
        "2026-05-08T00:00:00Z",
        "unavailable",
    ] {
        let result = super::artifact_generated_at_from(Ok(refused.to_string()), clock);
        assert!(
            matches!(&result, Err(message) if message.contains("RIPR_GENERATED_AT") && message.contains(&format!("{refused:?}"))),
            "{refused:?} must be refused naming the variable and value, got {result:?}"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let raw = std::ffi::OsString::from_vec(vec![0xff]);
        let result = super::artifact_generated_at_from(Err(VarError::NotUnicode(raw)), clock);
        assert!(
            matches!(&result, Err(message) if message.contains("RIPR_GENERATED_AT")),
            "{result:?}"
        );
    }
}
fn findings_fixture(
    document: serde_json::Value,
) -> Result<(Option<CheckFindingsOutcome>, Vec<CheckFindingsFinding>), String> {
    let parsed: CheckFindingsDocumentForTest =
        serde_json::from_value(document).map_err(|error| error.to_string())?;
    Ok((parsed.analysis_outcome, parsed.findings))
}

#[derive(serde::Deserialize)]
struct CheckFindingsDocumentForTest {
    analysis_outcome: Option<CheckFindingsOutcome>,
    findings: Vec<CheckFindingsFinding>,
}

/// #12226: a file the writer cut by bytes AND by the pilot seam budget is
/// refused once, naming both controls; single-cut files keep one control.
#[test]
fn both_cuts_repo_exposure_refusal_names_every_control() -> Result<(), String> {
    let root = std::path::Path::new(".");
    let both = crate::output::repo_exposure::tests::both_cuts_document_from_writer()?;
    let refusal = validate_repo_exposure_artifact(root, &both, "before")
        .err()
        .ok_or("a both-cuts file must not validate")?;
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
    if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
        return Err(format!(
            "both-cuts file was misclassified as producer substitution: {refusal}"
        ));
    }
    // Negative: byte-only names no seam control; seam-only names no byte control.
    let byte_only = serde_json::json!({
        "schema_version": "0.5", "scope": "repo",
        "run_status": "limited_repo_exposure_bytes", "seams": []
    })
    .to_string();
    let refusal = validate_repo_exposure_artifact(root, &byte_only, "before")
        .err()
        .ok_or("a byte-only file must not validate")?;
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    assert!(!refusal.contains("RIPR_PILOT_SEAM_BUDGET"), "{refusal}");
    if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
        return Err(format!(
            "byte-only cut was misclassified as producer substitution: {refusal}"
        ));
    }
    let seam_only = serde_json::json!({
        "schema_version": "0.5", "scope": "repo",
        "run_status": "seam_limit_applied",
        "limitations": [{"category": "pilot_seam_budget_applied"}], "seams": []
    })
    .to_string();
    let refusal = validate_repo_exposure_artifact(root, &seam_only, "before")
        .err()
        .ok_or("a seam-only file must not validate")?;
    assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
    assert!(
        !refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES"),
        "{refusal}"
    );
    Ok(())
}

#[test]
fn byte_bounded_repo_exposure_is_refused_by_name_not_as_a_malformed_file() -> Result<(), String> {
    // #12108: a pilot file whose seams[] the byte budget cut carries no
    // artifact identity; the refusal names the cut and its recovery.
    let bounded = serde_json::json!({
        "schema_version": "0.5",
        "scope": "repo",
        "run_status": "limited_repo_exposure_bytes",
        "seams": []
    })
    .to_string();
    let root = std::path::Path::new(".");
    let refusal = validate_repo_exposure_artifact(root, &bounded, "before")
        .err()
        .ok_or("a byte-bounded repo-exposure file must not validate")?;
    assert!(
        refusal.contains("byte-bounded repo-exposure file"),
        "{refusal}"
    );
    assert!(
        refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
        "{refusal}"
    );
    if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
        return Err(format!(
            "byte-bounded cut was misclassified as producer substitution: {refusal}"
        ));
    }
    // Both limits applied: run_status is the seam cap's, the byte bound is a
    // limitations[] entry, and the file is still refused by name.
    let both = serde_json::json!({
        "schema_version": "0.5",
        "scope": "repo",
        "run_status": "seam_limit_applied",
        "limitations": [
            {"category": "pilot_seam_budget_applied"},
            {"category": "pilot_repo_exposure_byte_bound_applied"}
        ],
        "seams": []
    })
    .to_string();
    let both_refusal = validate_repo_exposure_artifact(root, &both, "before")
        .err()
        .ok_or("a seam-capped and byte-bounded file must not validate")?;
    assert!(both_refusal.contains("byte-bounded"), "{both_refusal}");
    // #12150: a seam cap alone is refused by its own name and control.
    let seam_cap_only = both.replace("pilot_repo_exposure_byte_bound_applied", "other");
    let capped = validate_repo_exposure_artifact(root, &seam_cap_only, "before")
        .err()
        .ok_or("a seam-capped file must not validate")?;
    assert!(!capped.contains("byte-bounded"), "{capped}");
    assert!(capped.contains("seam-limited"), "{capped}");
    assert!(capped.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{capped}");
    let inventory_cap =
        seam_cap_only.replace("pilot_seam_budget_applied", "repo_seam_limit_applied");
    let inventory = validate_repo_exposure_artifact(root, &inventory_cap, "before")
        .err()
        .ok_or("an inventory-capped file must not validate")?;
    assert!(
        inventory.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT=0"),
        "{inventory}"
    );
    // Negative: a declined-files status is not a seam cut and keeps the
    // generic refusal.
    let declined = seam_cap_only
        .replace("seam_limit_applied", "limited_declined_files")
        .replace("pilot_seam_budget_applied", "rust_files_declined");
    let declined_refusal = validate_repo_exposure_artifact(root, &declined, "before")
        .err()
        .ok_or("a file without artifact identity must not validate")?;
    assert!(
        !declined_refusal.contains("seam-limited"),
        "{declined_refusal}"
    );
    // Discriminating negative: the same shape with another status keeps the
    // generic malformed-artifact refusal, so the new branch is not a catch-all.
    let other = bounded.replace("limited_repo_exposure_bytes", "complete");
    let generic = validate_repo_exposure_artifact(root, &other, "before")
        .err()
        .ok_or("a file without artifact identity must not validate")?;
    assert!(!generic.contains("byte-bounded"), "{generic}");
    assert!(
        generic.contains("not a canonical repo-exposure artifact"),
        "{generic}"
    );
    Ok(())
}

fn ts_finding(fp8: &str, classification: &str) -> serde_json::Value {
    serde_json::json!({
        "id": format!("probe:src_pricing.ts:typescript_preview:{fp8}"),
        "classification": classification,
        "probe": { "file": "src/pricing.ts", "line": 5 }
    })
}

fn gap(id: &str, classification: &str) -> CheckFindingsGap {
    CheckFindingsGap {
        missing_discriminator: None,
        stale_raised_type_pins: Vec::new(),
        gap_id: id.to_string(),
        classification: classification.to_string(),
        file: "src/pricing.ts".to_string(),
        line: 7,
    }
}

#[test]
fn gap_closure_requires_the_gap_open_before_and_exposed_after() -> Result<(), String> {
    let closed = evaluate_gap_closure(
        "gap:a",
        &[
            gap("gap:a", "weakly_exposed"),
            gap("gap:b", "weakly_exposed"),
        ],
        &[gap("gap:a", "exposed"), gap("gap:b", "weakly_exposed")],
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(closed.before_classification, "weakly_exposed");
    assert_eq!(closed.after_classification, "exposed");
    assert_eq!((closed.file.as_str(), closed.line), ("src/pricing.ts", 7));
    Ok(())
}

#[test]
fn gap_binding_over_a_non_findings_snapshot_is_operational_not_a_typed_refusal() {
    let error = verify_gap_closure(
        Path::new("."),
        r#"{"artifact":{"kind":"repo_exposure"}}"#,
        r#"{"artifact":{"kind":"repo_exposure"}}"#,
        "gap:a",
    );
    assert_eq!(
        error.map(|closure| closure.after_classification),
        Err(GapClosureError::Operational("agent verify --gap-id requires `check-findings-json` snapshots; the before artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
            .to_string()))
    );
    assert!(!"agent verify --gap-id requires".starts_with(GAP_BINDING_REFUSAL_PREFIX));
}

#[test]
fn gap_binding_over_a_non_findings_after_snapshot_names_the_after_artifact() {
    let error = verify_gap_closure(
        Path::new("."),
        r#"{"artifact":{"kind":"check_findings"}}"#,
        r#"{"artifact":{"kind":"repo_exposure"}}"#,
        "gap:a",
    );
    assert_eq!(
        error.map(|closure| closure.after_classification),
        Err(GapClosureError::Operational("agent verify --gap-id requires `check-findings-json` snapshots; the after artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
            .to_string()))
    );
}

#[test]
fn resolve_commit_rev_refuses_option_shaped_and_blank_revisions() {
    for rev in ["", "  ", "--output=x", "-1"] {
        let error = resolve_commit_rev(Path::new("."), rev)
            .err()
            .unwrap_or_default();
        assert!(error.contains("not a revision"), "{rev:?}: {error}");
    }
}

#[test]
fn gap_closure_refuses_absence_other_gaps_and_unmoved_classes() -> Result<(), String> {
    let open = [gap("gap:a", "weakly_exposed")];
    let refusals = [
        (
            "absent before",
            evaluate_gap_closure("gap:a", &[], &[gap("gap:a", "exposed")]),
            "is absent from the before artifact",
        ),
        (
            "already exposed before",
            evaluate_gap_closure("gap:a", &[gap("gap:a", "exposed")], &open),
            "nothing to close",
        ),
        (
            "absent after (shrunk diff)",
            evaluate_gap_closure("gap:a", &open, &[]),
            "absence is not closure evidence",
        ),
        (
            "a different gap closed instead",
            evaluate_gap_closure("gap:a", &open, &[gap("gap:b", "exposed")]),
            "is absent from the after artifact",
        ),
        (
            "still open after",
            evaluate_gap_closure("gap:a", &open, &[gap("gap:a", "reachable_unrevealed")]),
            "still reads `reachable_unrevealed`",
        ),
    ];
    for (case, result, expected) in refusals {
        let Err(GapClosureError::Binding(error)) = result else {
            return Err(format!("{case}: not a typed gap-binding refusal"));
        };
        if !error.starts_with(GAP_BINDING_REFUSAL_PREFIX) || !error.contains(expected) {
            return Err(format!("{case}: unexpected refusal `{error}`"));
        }
    }
    Ok(())
}

fn gap_missing(id: &str, classification: &str, missing: Option<&str>) -> CheckFindingsGap {
    CheckFindingsGap {
        missing_discriminator: missing.map(str::to_string),
        ..gap(id, classification)
    }
}

#[test]
fn still_open_refusal_says_why_from_the_artifact_discriminators() -> Result<(), String> {
    let missing = "typeof input == \"function\"";
    let before = [gap_missing("gap:a", "weakly_exposed", Some(missing))];
    let cases = [
        (
            "same discriminator still missing",
            gap_missing("gap:a", "weakly_exposed", Some(missing)),
            vec![
                "still reads `weakly_exposed` in the after artifact; the missing discriminator `typeof input == \"function\"` named before the edit is still not matched",
                "supply that input in the call itself",
            ],
        ),
        (
            "discriminator changed",
            gap_missing("gap:a", "weakly_exposed", Some("total == 100")),
            vec!["changed from `typeof input == \"function\"` to `total == 100`"],
        ),
    ];
    for (case, after, expected) in cases {
        let Err(GapClosureError::Binding(error)) = evaluate_gap_closure("gap:a", &before, &[after])
        else {
            return Err(format!("{case}: not a typed gap-binding refusal"));
        };
        for fragment in expected {
            if !error.contains(fragment) {
                return Err(format!("{case}: `{error}` lacks `{fragment}`"));
            }
        }
    }
    let plain = [gap_missing("gap:a", "weakly_exposed", Some("total == 100"))];
    let Err(GapClosureError::Binding(plain_error)) = evaluate_gap_closure(
        "gap:a",
        &plain,
        &[gap_missing("gap:a", "weakly_exposed", Some("total == 100"))],
    ) else {
        return Err("plain gap accepted".to_string());
    };
    if !plain_error.contains("`total == 100` named before the edit is still not matched")
        || plain_error.contains("a value of that kind")
    {
        return Err(format!(
            "kind hint leaked to a non-typeof gap: `{plain_error}`"
        ));
    }
    // No named discriminator in the after artifact: the reason is not
    // invented, and a bare open gap reads as before.
    let Err(GapClosureError::Binding(bare)) = evaluate_gap_closure(
        "gap:a",
        &before,
        &[gap_missing("gap:a", "weakly_exposed", None)],
    ) else {
        return Err("bare gap accepted".to_string());
    };
    if !bare.ends_with("still reads `weakly_exposed` in the after artifact") {
        return Err(format!("invented a reason: `{bare}`"));
    }
    Ok(())
}

#[test]
fn stale_raised_type_pin_refuses_python_closure_and_names_both_types() -> Result<(), String> {
    let pin = StaleRaisedTypePin {
        assertion: "pytest.raises(ValueError, match=\"neg\")".to_string(),
        old_type: "ValueError".to_string(),
        new_type: "TypeError".to_string(),
        test: "test_neg".to_string(),
    };
    let python = |classification: &str, pins: Vec<StaleRaisedTypePin>| CheckFindingsGap {
        file: "src/shop.py".to_string(),
        stale_raised_type_pins: pins,
        ..gap("gap:a", classification)
    };
    let before = [python("weakly_exposed", Vec::new())];
    let Err(GapClosureError::Binding(error)) =
        evaluate_gap_closure("gap:a", &before, &[python("exposed", vec![pin.clone()])])
    else {
        return Err("a stale old-type pin closed the gap".to_string());
    };
    for fragment in [
        GAP_BINDING_REFUSAL_PREFIX,
        "pins the old raised type `ValueError`",
        "is expected to fail against the new `TypeError` raise",
        "pytest.raises(TypeError, ...)",
        "then rerun",
        "`test_neg`",
    ] {
        if !error.contains(fragment) {
            return Err(format!("`{error}` lacks `{fragment}`"));
        }
    }
    // Negative controls: no pin closes, and a pin on a non-Python gap is
    // not read.
    evaluate_gap_closure("gap:a", &before, &[python("exposed", Vec::new())])
        .map_err(|error| error.to_string())?;
    let rust = CheckFindingsGap {
        stale_raised_type_pins: vec![pin],
        ..gap("gap:a", "exposed")
    };
    evaluate_gap_closure("gap:a", &[gap("gap:a", "weakly_exposed")], &[rust])
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn still_open_python_refusal_names_the_accepted_assertion_forms() -> Result<(), String> {
    let missing = "total == 50";
    let python = |classification: &str, missing: Option<&str>| CheckFindingsGap {
        file: "src/shipping.py".to_string(),
        ..gap_missing("gap:a", classification, missing)
    };
    let before = [python("weakly_exposed", Some(missing))];
    let Err(GapClosureError::Binding(error)) =
        evaluate_gap_closure("gap:a", &before, &[python("weakly_exposed", Some(missing))])
    else {
        return Err("accepted".to_string());
    };
    for fragment in [
        "provably bool-returning",
        "assert f(x) == expected",
        "is True",
        "assertTrue",
        "is not None",
    ] {
        if !error.contains(fragment) {
            return Err(format!("`{error}` lacks `{fragment}`"));
        }
    }
    // No discriminator, or a non-Python file: no assertion-form hint.
    let Err(GapClosureError::Binding(bare)) =
        evaluate_gap_closure("gap:a", &before, &[python("weakly_exposed", None)])
    else {
        return Err("bare accepted".to_string());
    };
    let rust_before = [gap_missing("gap:a", "weakly_exposed", Some(missing))];
    let Err(GapClosureError::Binding(rust)) = evaluate_gap_closure(
        "gap:a",
        &rust_before,
        &[gap_missing("gap:a", "weakly_exposed", Some(missing))],
    ) else {
        return Err("rust accepted".to_string());
    };
    if bare.contains("assert f(x)") || rust.contains("assert f(x)") {
        return Err(format!("hint leaked: `{bare}` / `{rust}`"));
    }
    Ok(())
}

#[test]
fn check_findings_gaps_read_the_missing_discriminator_the_artifact_states() -> Result<(), String> {
    let mut finding = ts_finding("1a2b3c4d", "weakly_exposed");
    finding["missing_discriminators"] =
        serde_json::json!([{ "value": "typeof input == \"function\"", "reason": "r" }]);
    let (outcome, findings) = findings_fixture(serde_json::json!({
        "analysis_outcome": { "analysis_complete": true },
        "findings": [finding]
    }))?;
    let gaps = check_findings_gaps("after", outcome, &findings)?;
    assert_eq!(
        gaps.first()
            .and_then(|gap| gap.missing_discriminator.as_deref()),
        Some("typeof input == \"function\"")
    );
    Ok(())
}

#[test]
fn check_findings_gaps_key_typescript_findings_by_derived_gap_id() -> Result<(), String> {
    let (outcome, findings) = findings_fixture(serde_json::json!({
        "analysis_outcome": { "analysis_complete": true },
        "findings": [ts_finding("1a2b3c4d", "weakly_exposed")]
    }))?;
    let gaps = check_findings_gaps("before", outcome, &findings)?;
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].gap_id, "gap:typescript:typescript_preview:1a2b3c4d");
    assert_eq!(gaps[0].classification, "weakly_exposed");
    Ok(())
}

#[test]
fn check_findings_gaps_refuse_a_missing_or_incomplete_analysis() -> Result<(), String> {
    for outcome in [
        None,
        Some(serde_json::json!({ "analysis_complete": false })),
        Some(serde_json::json!({ "analysis_complete": true, "document_complete": false })),
        Some(serde_json::json!({})),
    ] {
        let mut document = serde_json::json!({ "findings": [] });
        if let Some(outcome) = outcome {
            document["analysis_outcome"] = outcome;
        }
        let (outcome, findings) = findings_fixture(document)?;
        if check_findings_gaps("after", outcome, &findings).is_ok() {
            return Err("an unproven-complete findings document was accepted".to_string());
        }
    }
    Ok(())
}

#[test]
fn check_findings_incomplete_refusal_names_the_limitation_not_regenerate() -> Result<(), String> {
    let document = serde_json::json!({
        "analysis_outcome": {
            "analysis_complete": false,
            "outcome": { "limitations": [{
                "kind": "unevaluated_condition",
                "path": "test/scule.test.ts",
                "recovery": { "detail": "Static analysis cannot evaluate the branch condition." }
            }] }
        },
        "findings": []
    });
    let (outcome, findings) = findings_fixture(document)?;
    let Err(message) = check_findings_gaps("before", outcome, &findings) else {
        return Err("an incomplete analysis was accepted".to_string());
    };
    for needle in [
        "unevaluated_condition",
        "test/scule.test.ts",
        "cannot evaluate the branch condition",
        "regenerating the artifact reproduces it",
    ] {
        if !message.contains(needle) {
            return Err(format!("refusal lacks `{needle}`: {message}"));
        }
    }
    if message.contains("regenerate it before verifying") {
        return Err(format!("refusal still says regenerate: {message}"));
    }
    let (bounded, findings) = findings_fixture(serde_json::json!({
        "analysis_outcome": { "analysis_complete": true, "document_complete": false },
        "findings": []
    }))?;
    let Err(bounded) = check_findings_gaps("before", bounded, &findings) else {
        return Err("a bounded findings document was accepted".to_string());
    };
    if !bounded.contains("RIPR_CHECK_FINDINGS_BYTES=0") {
        return Err(format!("bounded refusal lacks its recovery: {bounded}"));
    }
    Ok(())
}

#[test]
fn check_findings_outcome_completeness_is_one_predicate() {
    assert!(check_findings_outcome_is_complete(Some(true), None));
    assert!(check_findings_outcome_is_complete(Some(true), Some(true)));
    assert!(!check_findings_outcome_is_complete(Some(true), Some(false)));
    assert!(!check_findings_outcome_is_complete(Some(false), None));
    assert!(!check_findings_outcome_is_complete(None, None));
}

#[test]
fn check_findings_refuse_a_partial_scope_or_any_run_limitation() -> Result<(), String> {
    let scope = serde_json::json!({ "run_status": "limited_partial_scope" });
    let limitation = serde_json::json!({ "category": "diff_scope" });
    check_findings_run_is_whole("after", None, None)?;
    check_findings_run_is_whole("after", None, Some(&[]))?;
    if check_findings_run_is_whole("after", Some(&scope), None).is_ok() {
        return Err("a partial diff scope was accepted".to_string());
    }
    if check_findings_run_is_whole("after", None, Some(&[limitation])).is_ok() {
        return Err("a run limitation was accepted".to_string());
    }
    Ok(())
}

#[test]
fn check_findings_gaps_refuse_duplicate_and_malformed_findings() -> Result<(), String> {
    let complete = serde_json::json!({ "analysis_complete": true });
    let (outcome, findings) = findings_fixture(serde_json::json!({
        "analysis_outcome": complete,
        "findings": [ts_finding("1a2b3c4d", "exposed"), ts_finding("1a2b3c4d", "exposed")]
    }))?;
    let error = check_findings_gaps("after", outcome, &findings)
        .err()
        .ok_or("duplicate gap id accepted")?;
    assert!(error.contains("more than once"), "{error}");

    let mut no_line = ts_finding("1a2b3c4d", "exposed");
    no_line["probe"]["line"] = serde_json::json!(0);
    let (outcome, findings) = findings_fixture(serde_json::json!({
        "analysis_outcome": complete,
        "findings": [no_line]
    }))?;
    let error = check_findings_gaps("after", outcome, &findings)
        .err()
        .ok_or("zero line accepted")?;
    assert!(error.contains("invalid finding"), "{error}");
    Ok(())
}

#[test]
fn verify_snapshot_dispatch_routes_only_the_declared_findings_kind() {
    let findings = r#"{"artifact":{"kind":"check_findings"}}"#;
    let exposure = r#"{"artifact":{"kind":"repo_exposure"}}"#;
    assert_eq!(
        declared_artifact_kind(findings).as_deref(),
        Some("check_findings")
    );
    assert_eq!(
        declared_artifact_kind(exposure).as_deref(),
        Some("repo_exposure")
    );
    assert_eq!(declared_artifact_kind("not json"), None);
    assert_eq!(declared_artifact_kind(r#"{"findings":[]}"#), None);
}
/// #8152 review: recovery labels must name the shell family the rendered
/// command actually parses in. The pure double-quote form is cmd.exe
/// paste-able; a single-quoted segment (a `$`/backtick value, or a
/// printf escape run) is not.
#[test]
fn is_windows_console_form_classifies_rendered_commands() {
    let spaced_root = format!("C:{}work space", '\\');
    assert!(is_windows_console_form(&format!(
        "ripr check --root \"{spaced_root}\" --mode draft"
    )));
    // An interior apostrophe inside double quotes is data, not a quote.
    assert!(is_windows_console_form("ripr check --root \"it's here\""));
    // A doubled interior quote stays inside the region.
    assert!(is_windows_console_form("ripr check --root \"a\"\"b\""));
    // Single-quoted segments: `$`/backtick fallback and printf escapes.
    assert!(!is_windows_console_form("ripr check --root '$(whoami)'"));
    assert!(!is_windows_console_form(
        "ripr check --root \"$(printf '\\033')\"'run'\"$(printf '\\033')\""
    ));
    // An unbalanced region is not any paste-able form.
    assert!(!is_windows_console_form("ripr check --root \"unbalanced"));
}

/// The recovery command production renders: the running binary (#9500),
/// built from the same command owner with the same root binding.
fn expected_recovery_command(root: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(
        super::super::loop_commands::check_repo_exposure_command_with_program_and_base(
            &exe.to_string_lossy(),
            &super::super::loop_commands::bound_root(root),
            None,
            "draft",
            "recovered.repo-exposure.json",
        ),
    )
}

fn assert_producer_substitution_diagnostic(
    error: &str,
    produced_by: &str,
    produced_schema: &str,
) -> Result<(), String> {
    for text in [
        format!("artifact produced by {produced_by} (schema {produced_schema})"),
        format!("this ripr is {}", env!("CARGO_PKG_VERSION")),
        format!(
            "expects schema {}",
            crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION
        ),
        "different ripr binary likely won PATH resolution".to_string(),
        "`ripr --version`".to_string(),
    ] {
        if !error.contains(&text) {
            return Err(format!("substitution diagnostic omitted {text}: {error}"));
        }
    }
    if error.contains("missing field") {
        return Err("producer-stamp refusal exposed an opaque schema error".to_string());
    }
    Ok(())
}

#[test]
fn legacy_repo_exposure_has_actionable_rooted_recovery() -> Result<(), String> {
    // Released v0.10.0 (c08d474a) renders schema 0.3, scope repo and
    // seams, without the later producer-owned artifact envelope.
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
    let root = Path::new("selected root");
    let expected = expected_recovery_command("selected root")?;
    let error = validate_repo_exposure_artifact(root, raw, "before")
        .err()
        .ok_or("legacy artifact was accepted")?;
    for text in [
        "legacy or unknown producer",
        env!("CARGO_PKG_VERSION"),
        expected.as_str(),
        "Replace this input",
    ] {
        if !error.contains(text) {
            return Err(format!("legacy recovery omitted {text}: {error}"));
        }
    }
    assert_producer_substitution_diagnostic(&error, "legacy/unknown RIPR", "0.3")?;
    Ok(())
}

/// #5115: an older envelope that names `producer.version` but omits later
/// identity fields used to fail as serde `missing field`. The producer
/// stamp must be refused first, with the substitution diagnostic.
#[test]
fn older_producer_stamp_with_incomplete_shape_names_substitution_not_missing_field()
-> Result<(), String> {
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[],"artifact":{"producer":{"tool":"ripr","version":"0.10.0"}}}"#;
    let error = validate_repo_exposure_artifact(Path::new("."), raw, "before")
        .err()
        .ok_or("older producer stamp was accepted")?;
    if !error.contains("produced by RIPR 0.10.0") {
        return Err(format!("older stamp omitted producer version: {error}"));
    }
    assert_producer_substitution_diagnostic(&error, "ripr 0.10.0", "0.3")?;
    Ok(())
}

/// Matching current `producer.version` is not a substitution refusal.
/// An incomplete envelope still fails as a canonical shape error.
/// The check-findings recovery names the producer that writes the
/// envelope verification requires; plain `--format json` lacks it.
#[test]
fn check_findings_refusal_names_the_enveloped_producer() {
    let refusal = check_findings_parse_refusal("before", "the file holds a JSON array");
    assert!(
        refusal.contains("(from `ripr check --format check-findings-json`)"),
        "{refusal}"
    );
    assert!(!refusal.contains("--format json`"), "{refusal}");
}

#[test]
fn serde_type_names_are_replaced_only_in_serde_phrasing() {
    assert_eq!(
        without_serde_type_names(
            "invalid type: string \"construct x\", expected struct RepoExposure at line 1"
        ),
        "invalid type: string \"construct x\", expected an object at line 1"
    );
    assert_eq!(
        without_serde_type_names("unknown variant `x`, expected enum Mode_v2"),
        "unknown variant `x`, expected a documented value"
    );
}

#[test]
fn matching_producer_stamp_keeps_canonical_shape_errors() -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let schema = crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION;
    let raw = format!(
        r#"{{"schema_version":"{schema}","scope":"repo","seams":[],"artifact":{{"producer":{{"tool":"ripr","version":"{version}"}}}}}}"#
    );
    let error = validate_repo_exposure_artifact(Path::new("."), &raw, "before")
        .err()
        .ok_or("incomplete matching stamp was accepted")?;
    if !error.contains("missing field") {
        return Err(format!(
            "matching stamp must keep the canonical shape error: {error}"
        ));
    }
    if !error.contains("Regenerate the before snapshot")
        || !error.contains("`ripr agent verify --help`")
    {
        return Err(format!(
            "canonical shape error omitted the regenerate next step: {error}"
        ));
    }
    if error.contains("different ripr binary likely won PATH resolution")
        || error.contains("legacy or unknown producer")
    {
        return Err(format!(
            "matching stamp was misclassified as substitution: {error}"
        ));
    }
    Ok(())
}

/// #5115: check-findings consume path peeks producer identity before typed
/// deserialize, like repo-exposure.
#[test]
fn check_findings_older_producer_stamp_names_substitution_not_missing_field() -> Result<(), String>
{
    let raw = r#"{"schema_version":"0.2","findings":[],"artifact":{"kind":"check_findings","producer":{"tool":"ripr","version":"0.10.0"}}}"#;
    let error = validate_check_findings_artifact(Path::new("."), raw, "before")
        .err()
        .ok_or("older check-findings producer stamp was accepted")?;
    if !error.contains("produced by RIPR 0.10.0") {
        return Err(format!("older stamp omitted producer version: {error}"));
    }
    assert_producer_substitution_diagnostic(&error, "ripr 0.10.0", "0.2")?;
    Ok(())
}

#[test]
fn legacy_check_findings_without_envelope_names_substitution() -> Result<(), String> {
    let raw = r#"{"schema_version":"0.2","findings":[]}"#;
    let error = validate_check_findings_artifact(Path::new("."), raw, "before")
        .err()
        .ok_or("legacy check-findings artifact was accepted")?;
    if !error.contains("check-findings artifact") {
        return Err(format!("legacy refusal omitted format name: {error}"));
    }
    assert_producer_substitution_diagnostic(&error, "legacy/unknown RIPR", "0.2")?;
    Ok(())
}

#[test]
fn check_findings_matching_producer_stamp_keeps_canonical_shape_errors() -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let raw = format!(
        r#"{{"schema_version":"0.2","findings":[],"artifact":{{"kind":"check_findings","producer":{{"tool":"ripr","version":"{version}"}}}}}}"#
    );
    let error = validate_check_findings_artifact(Path::new("."), &raw, "before")
        .err()
        .ok_or("incomplete matching check-findings stamp was accepted")?;
    if !error.contains("missing field") {
        return Err(format!(
            "matching check-findings stamp must keep the canonical shape error: {error}"
        ));
    }
    Ok(())
}

/// #9500 (b): the recovery command must run the binary that issued the
/// refusal, not whatever `ripr` wins `PATH` resolution (a stale PATH
/// binary re-produces the same legacy artifact and loops).
#[test]
fn legacy_recovery_command_names_the_running_executable_not_bare_ripr() -> Result<(), String> {
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
    let error = validate_repo_exposure_artifact(Path::new("."), raw, "before")
        .err()
        .ok_or("legacy artifact was accepted")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = super::super::loop_commands::shell_arg(&exe.to_string_lossy());
    if !error.contains(&format!("{exe} check --root")) {
        return Err(format!("recovery does not run the running binary: {error}"));
    }
    if error.contains("`ripr check --root") {
        return Err(format!("recovery is a bare PATH `ripr`: {error}"));
    }
    if !error.contains(&crate::build_identity::version_line()) {
        return Err(format!("recovery omitted the executable identity: {error}"));
    }
    Ok(())
}

#[test]
fn deleted_or_missing_executable_path_is_never_named_in_recovery() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if existing_executable_path(&exe).is_none() {
        return Err("the running test binary was not reported as an existing file".to_string());
    }
    let mut deleted = exe.clone().into_os_string();
    deleted.push(" (deleted)");
    let deleted = PathBuf::from(deleted);
    if existing_executable_path(&deleted).is_some() {
        return Err("a `(deleted)` executable path was accepted".to_string());
    }
    let guidance = regeneration_guidance_for(Path::new("."), None);
    if !guidance.contains("`ripr check --root") || !guidance.contains("`ripr --version`") {
        return Err(format!(
            "fallback is not bare `ripr` with the version check: {guidance}"
        ));
    }
    Ok(())
}

/// The production path (`running_executable` into the regeneration
/// guidance) under the real Linux stimulus: a process whose executable was
/// unlinked reports `current_exe()` as `/path (deleted)` (#9665 item 1).
/// A private hard link lets the child unlink its own path while preserving
/// Cargo's test binary, without ever opening the image for writing (#10168).
#[cfg(target_os = "linux")]
#[test]
fn unlinked_running_executable_renders_bare_ripr_through_production_path() -> Result<(), String> {
    const CHILD_OUT: &str = "RIPR_TEST_UNLINKED_EXE_OUT";
    if let Some(out) = std::env::var_os(CHILD_OUT) {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::remove_file(&exe).map_err(|e| e.to_string())?;
        let deleted = std::env::current_exe().map_err(|e| e.to_string())?;
        if !deleted.to_string_lossy().ends_with(" (deleted)") || deleted.is_file() {
            return Err(format!(
                "self-unlink did not produce a deleted executable: {deleted:?}"
            ));
        }
        let guidance = repo_exposure_regeneration_guidance(Path::new("."));
        return std::fs::write(out, guidance).map_err(|e| e.to_string());
    }
    let mut fixture = UnlinkedExecutableFixture::new()?;
    let guidance = fixture.guidance()?;
    if guidance.contains("(deleted)") {
        return Err(format!("recovery names a deleted executable: {guidance}"));
    }
    if !guidance.contains("`ripr check --root") || !guidance.contains("`ripr --version`") {
        return Err(format!(
            "no bare-ripr fallback with version check: {guidance}"
        ));
    }
    Ok(())
}

/// Owns a private link to the running image and reaps its child before
/// removing the directory. Never open an executable inode for writing:
/// another test's fork can inherit that writer until its own exec (#10168).
#[cfg(target_os = "linux")]
struct UnlinkedExecutableFixture {
    root: PathBuf,
    child: Option<std::process::Child>,
}

#[cfg(target_os = "linux")]
impl UnlinkedExecutableFixture {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let parent = exe.parent().ok_or("test executable has no parent")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        // Stay on the executable's filesystem so hard_link cannot cross
        // mounts, even when the system temp directory is on another one.
        let root = parent.join(format!(
            "ripr-unlinked-exe-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| {
            format!(
                "create private executable directory {}: {e}",
                root.display()
            )
        })?;
        let fixture = Self { root, child: None };
        // A new pathname to the already executing inode needs no writable
        // descriptor, chmod or copy. Unlinking it leaves Cargo's image intact.
        std::fs::hard_link(&exe, fixture.executable())
            .map_err(|e| format!("link running executable {}: {e}", exe.display()))?;
        Ok(fixture)
    }

    fn executable(&self) -> PathBuf {
        self.root.join("ripr-lib-test-link")
    }

    fn spawn(&mut self) -> Result<(), String> {
        self.child = Some(std::process::Command::new(self.executable())
            .args([
                "--exact",
                "agent::artifact::tests::unlinked_running_executable_renders_bare_ripr_through_production_path",
                "--test-threads=1",
            ])
            .env("RIPR_TEST_UNLINKED_EXE_OUT", self.root.join("guidance.txt"))
            .spawn()
            .map_err(|e| format!("spawn self-unlinking test: {e}"))?);
        Ok(())
    }

    fn guidance(&mut self) -> Result<String, String> {
        self.spawn()?;
        let child = self.child.as_mut().ok_or("self-unlinking child missing")?;
        let status = child
            .wait()
            .map_err(|e| format!("reap self-unlinking test: {e}"))?;
        self.child = None;
        if !status.success() {
            return Err(format!("child test run failed: {status}"));
        }
        if self.executable().exists() {
            return Err("child did not unlink its executable".to_string());
        }
        std::fs::read_to_string(self.root.join("guidance.txt"))
            .map_err(|e| format!("no child output: {e}"))
    }
}

#[cfg(target_os = "linux")]
impl Drop for UnlinkedExecutableFixture {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            if let Err(e) = child.wait() {
                eprintln!(
                    "reap self-unlinking child failed; retaining {}: {e}",
                    self.root.display()
                );
                return;
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&self.root) {
            eprintln!(
                "remove private executable directory {}: {e}",
                self.root.display()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn unlinked_executable_fixtures_are_unique_and_never_writable_copies() -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let source_metadata = std::fs::metadata(&source).map_err(|e| e.to_string())?;
    let first = UnlinkedExecutableFixture::new()?;
    let second = UnlinkedExecutableFixture::new()?;
    let first_root = first.root.clone();
    let second_root = second.root.clone();
    assert_ne!(first_root, second_root);
    for fixture in [&first, &second] {
        let metadata = std::fs::metadata(fixture.executable()).map_err(|e| e.to_string())?;
        assert_eq!(
            (metadata.dev(), metadata.ino()),
            (source_metadata.dev(), source_metadata.ino())
        );
        // This is the executing image's *same inode*, not a copied
        // binary. A write-open/ETXTBSY probe would itself acquire a writer
        // on some Linux kernels, contradicting the fixture's safety rule.
        // Both private links and Cargo's original path are present.
        // This stays portable across Linux kernels and avoids the
        // concurrent fixture's link-count changes from other tests.
        assert!(
            metadata.nlink() >= 3,
            "running image must still have its original and two private links"
        );
    }
    drop(first);
    assert!(!first_root.exists());
    assert!(second.executable().is_file());
    drop(second);
    assert!(!second_root.exists());
    assert!(source.is_file());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn unlinked_executable_fixture_cleans_up_on_early_error() -> Result<(), String> {
    let mut root = None;
    let result: Result<(), String> = (|| {
        let fixture = UnlinkedExecutableFixture::new()?;
        root = Some(fixture.root.clone());
        Err("intentional early return".to_string())
    })();
    assert_eq!(result, Err("intentional early return".to_string()));
    let root = root.ok_or("fixture setup did not run")?;
    assert!(
        !root.exists(),
        "fixture leaked after early error: {}",
        root.display()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn unlinked_executable_fixture_reaps_child_and_removes_directory_on_drop() -> Result<(), String> {
    use nix::errno::Errno;
    use nix::sys::signal::{Signal, kill};
    use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
    use nix::unistd::Pid;

    let mut fixture = UnlinkedExecutableFixture::new()?;
    fixture.spawn()?;
    let child = fixture.child.as_ref().ok_or("child was not spawned")?;
    let pid = Pid::from_raw(i32::try_from(child.id()).map_err(|e| e.to_string())?);
    let root = fixture.root.clone();
    drop(fixture);
    let reaped = waitpid(pid, Some(WaitPidFlag::WNOHANG));
    if reaped != Err(Errno::ECHILD) {
        // A broken Drop must not leave this control's own child behind.
        if reaped == Ok(WaitStatus::StillAlive) {
            let _ = kill(pid, Signal::SIGKILL);
            let _ = waitpid(pid, None);
        }
        return Err(format!("fixture did not reap its child: {reaped:?}"));
    }
    assert!(
        !root.exists(),
        "reaped child's directory remains: {}",
        root.display()
    );
    Ok(())
}

#[test]
fn legacy_recovery_binds_relative_root_and_does_not_invent_label_flags() -> Result<(), String> {
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
    let expected = expected_recovery_command("selected root")?;
    for label in ["receipt before", "packet input"] {
        let error = validate_repo_exposure_artifact(Path::new("selected root"), raw, label)
            .err()
            .ok_or("legacy artifact was accepted")?;
        if !error.contains(&expected) || error.contains(&format!("--{label}")) {
            return Err(format!("invalid rooted/shared-consumer recovery: {error}"));
        }
    }
    Ok(())
}

#[test]
fn retained_before_snapshot_refusal_advises_a_new_attempt_not_regeneration() -> Result<(), String> {
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
    let legacy = validate_repo_exposure_artifact(Path::new("."), raw, RETAINED_BEFORE_SUBJECT)
        .err()
        .ok_or("legacy retained snapshot was accepted")?;
    let foreign = foreign_producer_refusal(
        Path::new("."),
        &format!("agent verify {RETAINED_BEFORE_SUBJECT} artifact"),
        "0.10.9",
    );
    for (kind, error) in [("legacy", legacy), ("foreign", foreign)] {
        if !error.contains("Start a new repair attempt")
            || !error.contains("must not be replaced")
            || error.contains("Regenerate with")
            || error.contains("Replace this input")
        {
            return Err(format!("{kind} retained-snapshot advice is lossy: {error}"));
        }
    }
    // Other subjects keep the regeneration advice.
    let other = foreign_producer_refusal(Path::new("."), "after", "0.10.9");
    if !other.contains("Regenerate with the current installed RIPR executable") {
        return Err(format!(
            "non-retained subject lost regeneration advice: {other}"
        ));
    }
    Ok(())
}

#[test]
fn legacy_diagnosis_does_not_reclassify_unrelated_or_enveloped_json() -> Result<(), String> {
    for raw in [
        "not JSON",
        r#"{"schema_version":"1","scope":"repo","seams":[]"#,
        r#"{"scope":"repo","seams":[]}"#,
        r#"{"schema_version":"1","scope":"file","seams":[]}"#,
        r#"{"schema_version":"1","scope":"repo","seams":{}}"#,
        r#"{"schema_version":"1","scope":"repo","seams":[],"artifact":null}"#,
        r#"{"schema_version":"1","scope":"repo","seams":[],"artifact":{}}"#,
        // Foreign version without repo-exposure markers or producer.tool
        // is canonical shape, not PATH substitution.
        r#"{"artifact":{"producer":{"version":"0.10.0"}}}"#,
        r#"{"schema_version":"0.3","scope":"repo","seams":[],"artifact":{"producer":{"version":"0.10.0"}}}"#,
    ] {
        let error = validate_repo_exposure_artifact(Path::new("."), raw, "after")
            .err()
            .ok_or("invalid artifact was accepted")?;
        if !error.contains("not a canonical repo-exposure artifact")
            || error.contains("legacy or unknown producer")
            || error.contains("PATH resolution")
        {
            return Err(format!("unrelated/enveloped JSON misclassified: {error}"));
        }
    }
    Ok(())
}

#[test]
fn legacy_recovery_labels_shells_and_quotes_literal_root_characters() -> Result<(), String> {
    let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
    let error = validate_repo_exposure_artifact(Path::new("selected's $root"), raw, "before")
        .err()
        .ok_or("legacy artifact was accepted")?;
    // The recovery line must carry the rendered command verbatim, in the
    // host's quoting form (#7729: single-quoted off Windows, double-quoted
    // on it), so the expectation comes from the same builders production
    // uses rather than a hardcoded quote character.
    let expected_form = expected_recovery_command("selected's $root")?;
    if !error.contains(&expected_form) {
        return Err(format!(
            "shell-labeled literal recovery omitted the rendered form {expected_form:?}: {error}"
        ));
    }
    if cfg!(windows) {
        // #8152 review: the `$` value keeps the single-quote form, which
        // Git Bash and PowerShell read literally and cmd.exe mangles, so
        // the label names those two shells and no cmd.exe form is
        // advertised.
        if !error.contains("Git Bash/PowerShell:") {
            return Err(format!(
                "shell-labeled literal recovery omitted the Git Bash/PowerShell label: {error}"
            ));
        }
        if error.contains("cmd.exe") {
            return Err(format!(
                "single-quoted recovery must not be advertised for cmd.exe: {error}"
            ));
        }
    } else {
        for text in ["Bash/Git Bash:", "PowerShell:", "selected''s $root"] {
            if !error.contains(text) {
                return Err(format!(
                    "shell-labeled literal recovery omitted {text}: {error}"
                ));
            }
        }
    }
    let unsupported = validate_repo_exposure_artifact(Path::new("selected>root"), raw, "before")
        .err()
        .ok_or("legacy artifact was accepted")?;
    // `>` does not move the command off the console double-quote form, so
    // on Windows the cmd.exe label stays correct; only the PowerShell
    // twin withholds (a `>` artifact path has no Windows translation).
    let withheld_label = if cfg!(windows) {
        "cmd.exe only:"
    } else {
        "Bash/Git Bash only:"
    };
    if !unsupported.contains(withheld_label)
        || !unsupported.contains("PowerShell recovery unavailable")
    {
        return Err(format!(
            "unsupported PowerShell route was advertised: {unsupported}"
        ));
    }
    Ok(())
}

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMPORARY_GIT_ROOT_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const TEMPORARY_GIT_ROOT_ATTEMPTS: usize = 32;

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    git_output(root, args)
}

fn temporary_git_root() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock error: {error}"))?
        .as_nanos();
    let parent = std::env::temp_dir();
    std::fs::create_dir_all(&parent).map_err(|error| format!("create temp parent: {error}"))?;
    // Nextest processes need distinct namespaces; the sequence also
    // separates libtest threads. Exclusive creation remains the owner
    // check even if a clock value or a process identifier is reused.
    temporary_git_root_from_candidates((0..TEMPORARY_GIT_ROOT_ATTEMPTS).map(|_attempt| {
        parent.join(format!(
            "ripr-artifact-identity-{}-{}-{stamp}",
            std::process::id(),
            TEMPORARY_GIT_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
    }))
}

fn temporary_git_root_from_candidates(
    candidates: impl IntoIterator<Item = PathBuf>,
) -> Result<PathBuf, String> {
    for root in candidates.into_iter().take(TEMPORARY_GIT_ROOT_ATTEMPTS) {
        match std::fs::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("create temp root {}: {error}", root.display())),
        }
        let init = (|| -> Result<(), String> {
            run_git(&root, &["init", "--quiet"])?;
            run_git(&root, &["config", "user.name", "RIPR test"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            Ok(())
        })();
        if let Err(error) = init {
            let _ = std::fs::remove_dir_all(&root);
            return Err(error);
        }
        return Ok(root);
    }
    Err(format!(
        "artifact fixture root candidates exhausted after at most {TEMPORARY_GIT_ROOT_ATTEMPTS} attempts"
    ))
}

fn with_temporary_git_root(check: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = check(&root);
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove fixture parent: {error}"));
    result?;
    cleanup
}

#[test]
fn temporary_git_root_skips_occupied_directory_without_mutation() -> Result<(), String> {
    with_temporary_git_root(|parent| {
        let occupied = parent.join("occupied");
        let fresh = parent.join("fresh");
        std::fs::create_dir(&occupied).map_err(|error| error.to_string())?;
        let marker = occupied.join("owner");
        std::fs::write(&marker, "another fixture owns this").map_err(|error| error.to_string())?;
        let allocated = temporary_git_root_from_candidates([occupied.clone(), fresh.clone()])?;
        if allocated != fresh {
            return Err(format!(
                "allocator reused occupied root: {}",
                allocated.display()
            ));
        }
        if std::fs::read_to_string(&marker).map_err(|error| error.to_string())?
            != "another fixture owns this"
            || occupied.join(".git").exists()
        {
            return Err("allocation mutated an occupied fixture".to_string());
        }
        if !allocated.join(".git/config").is_file() {
            return Err("fresh allocation is not an initialized repository".to_string());
        }
        Ok(())
    })
}

#[test]
fn temporary_git_root_collision_budget_preserves_poisoned_root() -> Result<(), String> {
    with_temporary_git_root(|parent| {
        let occupied = parent.join("occupied");
        std::fs::create_dir(&occupied).map_err(|error| error.to_string())?;
        let marker = occupied.join("owner");
        let git_marker = occupied.join(".git");
        std::fs::write(&marker, "preserve occupied root").map_err(|error| error.to_string())?;
        std::fs::write(&git_marker, "not a git directory\n").map_err(|error| error.to_string())?;
        let forbidden = parent.join("thirty-third-candidate");
        let requested = std::cell::Cell::new(0);
        let candidates = (0..33).map(|index| {
            requested.set(requested.get() + 1);
            if index == 32 {
                forbidden.clone()
            } else {
                occupied.clone()
            }
        });
        let result = temporary_git_root_from_candidates(candidates);
        let marker_after = std::fs::read_to_string(&marker)
            .map_err(|error| format!("occupied root was removed: {error}"))?;
        let git_after = std::fs::read_to_string(&git_marker)
            .map_err(|error| format!("occupied git marker was removed: {error}"))?;
        if marker_after != "preserve occupied root" || git_after != "not a git directory\n" {
            return Err("allocation modified an unclaimed root".to_string());
        }
        let error = result
            .err()
            .ok_or("exhausted collision budget admitted a root")?;
        if !error.contains("candidates exhausted") || requested.get() != 32 || forbidden.exists() {
            return Err(format!("allocation exceeded its collision budget: {error}"));
        }
        Ok(())
    })
}

#[test]
fn temporary_git_root_propagates_admission_errors_without_retry() -> Result<(), String> {
    with_temporary_git_root(|parent| {
        let blocked = parent.join("not-a-directory");
        std::fs::write(&blocked, "preserve blocking file").map_err(|error| error.to_string())?;
        let fallback = parent.join("must-not-be-requested");
        let requested = std::cell::Cell::new(0);
        let candidates = [blocked.join("child"), fallback.clone()]
            .into_iter()
            .inspect(|_candidate| requested.set(requested.get() + 1));
        let error = temporary_git_root_from_candidates(candidates)
            .err()
            .ok_or("an invalid parent admitted a root")?;
        if requested.get() != 1 || fallback.exists() {
            return Err(format!("admission error was retried: {error}"));
        }
        if std::fs::read_to_string(&blocked).map_err(|error| error.to_string())?
            != "preserve blocking file"
        {
            return Err("admission failure modified an unclaimed path".to_string());
        }
        Ok(())
    })
}

#[test]
fn temporary_git_root_contending_callers_keep_distinct_repositories() -> Result<(), String> {
    with_temporary_git_root(|parent| {
        let shared = parent.join("contended");
        let barrier = std::sync::Barrier::new(8);
        let roots = std::thread::scope(|scope| -> Result<Vec<PathBuf>, String> {
            let mut handles = Vec::new();
            for index in 0..8 {
                let first = shared.clone();
                let fallback = parent.join(format!("private-{index}"));
                let start = &barrier;
                handles.push(scope.spawn(move || -> Result<PathBuf, String> {
                    start.wait();
                    let root = temporary_git_root_from_candidates([first, fallback])?;
                    std::fs::write(root.join("allocation-owner"), index.to_string())
                        .map_err(|error| error.to_string())?;
                    Ok(root)
                }));
            }
            let mut roots = Vec::new();
            for handle in handles {
                roots.push(
                    handle
                        .join()
                        .map_err(|_panic_payload| "allocation worker panicked")??,
                );
            }
            Ok(roots)
        })?;
        let distinct: std::collections::BTreeSet<_> = roots.iter().collect();
        if distinct.len() != 8 || roots.iter().filter(|root| **root == shared).count() != 1 {
            return Err(format!("contending callers shared a fixture: {roots:?}"));
        }
        // Read only after every writer has joined: an early marker read
        // could miss a later overwrite in an incorrectly shared root.
        for (index, root) in roots.iter().enumerate() {
            if std::fs::read_to_string(root.join("allocation-owner"))
                .map_err(|error| error.to_string())?
                != index.to_string()
                || !root.join(".git/config").is_file()
            {
                return Err(format!(
                    "fixture ownership or repository missing: {}",
                    root.display()
                ));
            }
            let observed = run_git(root, &["rev-parse", "--show-toplevel"])?;
            let top = Path::new(observed.trim())
                .canonicalize()
                .map_err(|error| error.to_string())?;
            if top != root.canonicalize().map_err(|error| error.to_string())? {
                return Err("allocation borrowed another repository".to_string());
            }
        }
        Ok(())
    })
}

fn commit_file(root: &Path, name: &str, body: &str) -> Result<(), String> {
    std::fs::write(root.join(name), body)
        .map_err(|error| format!("write fixture file: {error}"))?;
    run_git(root, &["add", "--", name])?;
    run_git(root, &["commit", "--quiet", "-m", name])?;
    Ok(())
}

#[test]
fn head_identity_detects_an_a_b_a_swap_between_reads() -> Result<(), String> {
    // Issue #5930: a HEAD swap that returns to the same commit inside
    // an evaluation window is invisible to commit comparison, so the
    // after-phase `current` check must compare head identities. The
    // swap is sequenced between the two reads (the deterministic
    // equivalent of a mid-evaluation interleave): no timing involved.
    let root = temporary_git_root()?;
    commit_file(&root, "a.txt", "a")?;
    let before = current_git_head_identity(&root)?;
    // A quiet re-read with no movement must stay equal: no false positive.
    let steady = current_git_head_identity(&root)?;
    assert_eq!(before, steady);
    // A -> B -> A: HEAD ends where it started, but the reflog grew.
    commit_file(&root, "b.txt", "b")?;
    run_git(&root, &["reset", "--quiet", "--soft", "HEAD~1"])?;
    let after = current_git_head_identity(&root)?;
    assert_eq!(
        before.head, after.head,
        "the old commit-only check would pass this swap"
    );
    assert_ne!(
        before, after,
        "head identity must detect the A-B-A swap: {before:?} vs {after:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn head_identity_counts_repeated_a_b_a_cycles_apart() -> Result<(), String> {
    // #6827 review: the newest-entries window alone collides across a
    // repeated A-B-A cycle (reset messages and `%ct` commit timestamps
    // repeat), so the reflog length must discriminate. The first
    // snapshot is taken after three alternating resets (the window
    // reads A, B, A); another B-to-A cycle reproduces that window
    // byte-identically while the count advances.
    let root = temporary_git_root()?;
    commit_file(&root, "a.txt", "a")?;
    let a = current_git_head(&root)?;
    commit_file(&root, "b.txt", "b")?;
    let b = current_git_head(&root)?;
    for target in [&a, &b, &a] {
        run_git(&root, &["reset", "--quiet", "--soft", target.as_str()])?;
    }
    let first = current_git_head_identity(&root)?;
    for target in [&b, &a] {
        run_git(&root, &["reset", "--quiet", "--soft", target.as_str()])?;
    }
    let second = current_git_head_identity(&root)?;
    assert_eq!(
        first.head, second.head,
        "the window-collision setup must return HEAD to the same commit"
    );
    assert_eq!(
        first.reflog_top, second.reflog_top,
        "the window must collide here or this test proves nothing about the count"
    );
    assert_eq!(
        second.reflog_len,
        first.reflog_len + 2,
        "two more HEAD updates must advance the reflog count by two"
    );
    assert_ne!(
        first, second,
        "head identity must detect the repeated A-B-A cycle: {first:?} vs {second:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn commitment_scanner_reports_unterminated_string_defense_in_depth() {
    // Unreachable through `content_sha256_with_placeholder`: the
    // structured serde parse rejects truncated JSON as `MalformedJson`
    // before the scanner runs. Exercise the scanner's own contract
    // directly so the documented defense-in-depth variant stays real.
    let mut scanner = CommitmentScanner {
        raw: "\"unterminated",
        position: 1,
        spans: Vec::new(),
    };
    assert!(matches!(
        scanner.scan_string_end(),
        Err(ContentCommitmentRejection::UnterminatedValue)
    ));
    // And through the public path the same input is malformed JSON.
    let truncated = r#"{"artifact":{"content_sha256":"sha256:0000"#;
    assert!(matches!(
        content_sha256_with_placeholder(truncated),
        Err(ContentCommitmentRejection::MalformedJson(_))
    ));
}

#[test]
fn content_placeholder_is_fixed_width() {
    assert_eq!(CONTENT_SHA256_PLACEHOLDER.len(), 71);
}

#[test]
fn content_commitment_rejects_duplicate_fields() {
    let raw = r#"{"artifact":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000","content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    let result = content_sha256_with_placeholder(raw);
    assert!(matches!(result, Err(ContentCommitmentRejection::Duplicate)));
}

#[test]
fn content_commitment_rejects_non_hex_digest() {
    let raw = r#"{"artifact":{"content_sha256":"sha256:gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg"}}"#;
    let result = content_sha256_with_placeholder(raw);
    assert!(matches!(
        result,
        Err(ContentCommitmentRejection::InvalidDigestShape)
    ));
}

#[test]
fn content_commitment_rejects_wrong_length_digest() {
    let short = r#"{"artifact":{"content_sha256":"sha256:abcd"}}"#;
    assert!(matches!(
        content_sha256_with_placeholder(short),
        Err(ContentCommitmentRejection::InvalidDigestShape)
    ));
    let missing_prefix = r#"{"artifact":{"content_sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    assert!(matches!(
        content_sha256_with_placeholder(missing_prefix),
        Err(ContentCommitmentRejection::InvalidDigestShape)
    ));
}

#[test]
fn content_commitment_rejects_field_at_wrong_path() {
    // A `content_sha256` key anywhere but the canonical `artifact.` path
    // is not the governed field; the commitment counts as missing.
    let top_level = r#"{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}"#;
    assert!(matches!(
        content_sha256_with_placeholder(top_level),
        Err(ContentCommitmentRejection::Missing)
    ));
    let wrongly_nested = r#"{"other":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    assert!(matches!(
        content_sha256_with_placeholder(wrongly_nested),
        Err(ContentCommitmentRejection::Missing)
    ));
    let inside_array = r#"{"artifact":[{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}]}"#;
    assert!(matches!(
        content_sha256_with_placeholder(inside_array),
        Err(ContentCommitmentRejection::Missing)
    ));
    let artifact_without_field = r#"{"artifact":{}}"#;
    assert!(matches!(
        content_sha256_with_placeholder(artifact_without_field),
        Err(ContentCommitmentRejection::Missing)
    ));
}

#[test]
fn content_commitment_rejects_non_string_value() {
    for raw in [
        r#"{"artifact":{"content_sha256":123}}"#,
        r#"{"artifact":{"content_sha256":null}}"#,
        r#"{"artifact":{"content_sha256":["sha256:0000000000000000000000000000000000000000000000000000000000000000"]}}"#,
    ] {
        assert!(matches!(
            content_sha256_with_placeholder(raw),
            Err(ContentCommitmentRejection::MalformedValue)
        ));
    }
}

// Ported from stale PR #2916, adapted to the canonical `artifact.` path
// and the typed rejection taxonomy (#2921).
#[test]
fn content_commitment_requires_one_terminated_field() {
    let missing = r#"{"kind":"repo_exposure"}"#;
    assert!(matches!(
        content_sha256_with_placeholder(missing),
        Err(ContentCommitmentRejection::Missing)
    ));

    // A document whose governed value is unterminated is truncated JSON,
    // so the structured parse rejects it before span location: the
    // "unterminated" surface folds into the malformed-JSON rejection.
    let unterminated = r#"{"artifact":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000}"#;
    assert!(matches!(
        content_sha256_with_placeholder(unterminated),
        Err(ContentCommitmentRejection::MalformedJson(_))
    ));
}

// Ported from stale PR #2916, adapted to the canonical `artifact.` path
// with the decoy placeholder-shaped string in an unrelated field (#2921).
#[test]
fn content_commitment_does_not_rewrite_unrelated_placeholder_text() -> Result<(), String> {
    let placeholder = CONTENT_SHA256_PLACEHOLDER;
    let declared = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    let raw = format!(r#"{{"artifact":{{"note":"{placeholder}","content_sha256":"{declared}"}}}}"#);
    let digest = content_sha256_with_placeholder(&raw).map_err(|error| error.to_string())?;
    let expected_input = raw.replacen(declared, placeholder, 1);
    let mut writer = Sha256Writer::new();
    writer
        .write_all(expected_input.as_bytes())
        .map_err(|error| format!("hash expected input: {error}"))?;
    let expected = writer.finish();
    if digest != expected {
        return Err(format!(
            "digest {digest} must equal {expected}: the hash of the document with only the governed value replaced"
        ));
    }
    let recommitted =
        replace_content_commitment(&raw, &digest).map_err(|error| error.to_string())?;
    let decoy = format!(r#""note":"{placeholder}""#);
    if !recommitted.contains(&decoy) {
        return Err(
            "recommit must not rewrite the unrelated placeholder-shaped string".to_string(),
        );
    }
    let governed = format!(r#""content_sha256":"{digest}""#);
    if !recommitted.contains(&governed) {
        return Err("recommit must splice the digest into the governed field".to_string());
    }
    Ok(())
}

#[test]
fn content_commitment_ignores_escaped_key_text_in_string_values() {
    // A literal `\"content_sha256\"` inside a string value is not the
    // governed field; without escape handling it would read as a
    // duplicate commitment.
    let raw = r#"{"artifact":{"note":"see \"content_sha256\" in the schema","content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    let result = content_sha256_with_placeholder(raw);
    assert!(result.is_ok(), "unexpected rejection: {result:?}");
}

// #5301 item 7: the preparsed commitment path must agree with the
// checked path on every well-formed input. Malformed JSON is out of
// contract for the preparsed entry point (its caller parses first),
// so the battery below is well-formed only; malformed inputs stay
// covered by the checked-path tests above.
#[test]
fn preparsed_commitment_matches_checked_path() {
    let zeroes = "0".repeat(64);
    let valid = format!(r#"{{"artifact":{{"content_sha256":"sha256:{zeroes}"}}}}"#);
    let duplicate = format!(
        r#"{{"artifact":{{"content_sha256":"sha256:{zeroes}","content_sha256":"sha256:{zeroes}"}}}}"#
    );
    let escaped = format!(
        r#"{{"artifact":{{"note":"see \"content_sha256\" in the schema","content_sha256":"sha256:{zeroes}"}}}}"#
    );
    let missing = r#"{"artifact":{}}"#.to_string();
    let wrong_path = format!(r#"{{"other":{{"content_sha256":"sha256:{zeroes}"}}}}"#);
    let non_string = r#"{"artifact":{"content_sha256":123}}"#.to_string();
    let non_hex = format!(
        r#"{{"artifact":{{"content_sha256":"sha256:{g}"}}}}"#,
        g = "g".repeat(64)
    );
    for raw in [
        &valid,
        &duplicate,
        &escaped,
        &missing,
        &wrong_path,
        &non_string,
        &non_hex,
    ] {
        assert_eq!(
            content_sha256_with_placeholder(raw),
            content_sha256_with_placeholder_preparsed(raw),
            "preparsed path must agree with the checked path on {raw}"
        );
    }
    assert!(
        content_sha256_with_placeholder_preparsed(&valid).is_ok(),
        "valid artifact must be accepted through the preparsed path"
    );
    assert!(
        matches!(
            content_sha256_with_placeholder_preparsed(&duplicate),
            Err(ContentCommitmentRejection::Duplicate)
        ),
        "duplicate commitment must stay a Duplicate rejection on the preparsed path"
    );
}

fn comparable_artifact() -> ValidatedArtifact {
    ValidatedArtifact {
        currentness: ArtifactCurrentness::Current,
        produced_from_dirty: false,
        base_revision: None,
        input_identity: "input:stable".to_string(),
        snapshot_identity: format!("snapshot:input:stable;revision:{}", "a".repeat(40)),
        repository_head: "a".repeat(40),
        producer_version: "0.11.0".to_string(),
        analysis_mode: "draft".to_string(),
        analysis_profile: "draft".to_string(),
        content_sha256: format!("sha256:{}", "0".repeat(64)),
        scope: SnapshotScope::Repo,
    }
}

#[test]
fn comparable_pair_rejects_profile_drift_after_artifact_validation() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.analysis_profile = "release".to_string();

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("analysis profiles differ")
    ));
}

#[test]
fn comparable_pair_accepts_stable_input_identity_across_distinct_heads() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.repository_head = "b".repeat(40);
    after.snapshot_identity = format!("snapshot:input:stable;revision:{}", "b".repeat(40));

    assert_eq!(validate_comparable_pair(&before, &after), Ok(()));
}

#[test]
fn comparable_pair_rejects_identical_snapshot_across_distinct_heads() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.repository_head = "b".repeat(40);

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("snapshot identities are identical")
    ));
}

#[test]
fn comparable_pair_rejects_input_identity_drift() {
    let before = comparable_artifact();
    let mut same_head = before.clone();
    same_head.input_identity = "input:drifted".to_string();
    same_head.snapshot_identity = "snapshot:input:drifted".to_string();
    assert!(matches!(
        validate_comparable_pair(&before, &same_head),
        Err(ComparablePairError::InputDrift)
    ));

    let mut distinct_head = same_head.clone();
    distinct_head.repository_head = "b".repeat(40);
    distinct_head.snapshot_identity = format!("snapshot:input:drifted;revision:{}", "b".repeat(40));
    assert!(matches!(
        validate_comparable_pair(&before, &distinct_head),
        Err(ComparablePairError::InputDrift)
    ));
}

#[test]
fn comparable_pair_rejects_snapshot_drift_for_the_same_head() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.snapshot_identity = "snapshot:input:other".to_string();

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("snapshot identities differ for the same repository head")
    ));
}

#[test]
fn comparable_pair_rejects_producer_version_drift() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.producer_version = "0.12.0".to_string();

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("producer versions differ")
    ));
}

#[test]
fn comparable_pair_rejects_base_revision_drift() {
    let before = comparable_artifact();
    let mut after = before.clone();
    after.base_revision = Some("base:other".to_string());

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("base revisions differ")
    ));
}

#[test]
fn pair_currentness_label_covers_the_closed_vocabulary() {
    use ArtifactCurrentness::{Current, DirtyWorktree, Historical};
    // The full 3x3 pair matrix (#3027). Two cells are unreachable through
    // the CLI verify path but stay truthful in the shared mapping: a
    // fully current pair fails the movement gate, and a
    // current-before/historical-after pair fails the lineage gate.
    let cases = [
        ((Current, Current), "current"),
        ((Historical, Historical), "historical_noncurrent"),
        ((Historical, Current), "historical_before_current_after"),
        ((Current, Historical), "current_before_historical_after"),
        ((DirtyWorktree, Current), "dirty_before"),
        ((DirtyWorktree, Historical), "dirty_before"),
        ((Current, DirtyWorktree), "dirty_after"),
        ((Historical, DirtyWorktree), "dirty_after"),
        ((DirtyWorktree, DirtyWorktree), "dirty_both"),
    ];
    for ((before, after), expected) in cases {
        assert_eq!(
            pair_currentness_label(&before, &after),
            expected,
            "({before:?}, {after:?})"
        );
    }
}

/// The published repair-assurance schema is the orchestrator-facing
/// contract for the currentness vocabulary, so its enums must stay
/// exactly what the live producers emit — no token a production path
/// cannot produce, and no missing token either
/// (docs/LEARNINGS.md, 2026-07-25 false-confidence gates). This pins
/// both fields: `static_movement.currentness` carries the shared pair
/// renderer's closed vocabulary above, and `execution_result.currentness`
/// carries the vocabulary `VerificationExecutionResultV1` constructs (a
/// HEAD move → `historical_noncurrent`, a dirty worktree →
/// `dirty_worktree`, an unmoved clean pair → `current`; `unavailable`
/// exists only as a value the result validator rejects, so no schema may
/// claim it).
#[test]
fn published_assurance_schema_currentness_enums_match_the_producers() -> Result<(), String> {
    let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/ripr/repair-assurance.schema.json");
    let schema_text = std::fs::read_to_string(&schema_path)
        .map_err(|error| format!("read {}: {error}", schema_path.display()))?;
    let schema: serde_json::Value = serde_json::from_str(&schema_text)
        .map_err(|error| format!("parse repair-assurance schema: {error}"))?;

    let enum_strings = |pointer: &str| -> Result<Vec<String>, String> {
        schema
            .pointer(pointer)
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("schema must define {pointer} as an array"))?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{pointer} must contain only strings"))
            })
            .collect()
    };

    let pair_pointer = "/$defs/static_movement/properties/currentness/enum";
    let pair_enum = enum_strings(pair_pointer)?;
    // Derive the expected vocabulary from the producer itself — the
    // distinct labels of the full 3x3 matrix, in match-arm order — so
    // this expectation cannot drift from `pair_currentness_label`.
    use ArtifactCurrentness::{Current, DirtyWorktree, Historical};
    let mut pair_distinct: Vec<&str> = Vec::new();
    for (before, after) in [
        (Current, Current),
        (Historical, Historical),
        (Historical, Current),
        (Current, Historical),
        (DirtyWorktree, Current),
        (DirtyWorktree, Historical),
        (Current, DirtyWorktree),
        (Historical, DirtyWorktree),
        (DirtyWorktree, DirtyWorktree),
    ] {
        let label = pair_currentness_label(&before, &after);
        if !pair_distinct.contains(&label) {
            pair_distinct.push(label);
        }
    }
    assert_eq!(
        pair_enum, pair_distinct,
        "{pair_pointer} drifted from pair_currentness_label; \
             the schema must not claim tokens the producer cannot emit"
    );

    let execution_pointer = "/$defs/execution_result/properties/currentness/enum";
    let execution_enum = enum_strings(execution_pointer)?;
    // Derive the expectation from the producer type's own serialization,
    // exactly the three variants a live execution constructs; `Unavailable`
    // exists only as a value `validate_against` rejects, so it is absent.
    let mut execution_distinct: Vec<String> = Vec::new();
    for variant in [
        crate::domain::VerificationCurrentnessV1::Current,
        crate::domain::VerificationCurrentnessV1::DirtyWorktree,
        crate::domain::VerificationCurrentnessV1::HistoricalNoncurrent,
    ] {
        let value = serde_json::to_value(variant)
            .map_err(|error| format!("serialize currentness variant: {error}"))?;
        execution_distinct.push(
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "currentness variant must serialize to a string".to_string())?,
        );
    }
    assert_eq!(
        execution_enum, execution_distinct,
        "{execution_pointer} drifted from the VerificationExecutionResultV1 vocabulary"
    );

    for pointer in [pair_pointer, execution_pointer] {
        assert!(
            !enum_strings(pointer)?
                .iter()
                .any(|token| token == "unavailable"),
            "{pointer} claims `unavailable`, which no production path emits"
        );
    }
    Ok(())
}

#[test]
fn comparable_pair_rejects_analysis_mode_drift() {
    let before = comparable_artifact();
    let mut after = before.clone();
    // Keep the profile aligned with the drifted mode so only the mode
    // check fires.
    after.analysis_mode = "release".to_string();
    after.analysis_profile = "release".to_string();

    assert!(matches!(
        validate_comparable_pair(&before, &after),
        Err(ComparablePairError::Other(reason)) if reason.contains("analysis modes differ")
    ));
}

#[test]
fn verify_movement_rejects_only_a_fully_current_same_revision_pair() {
    let before = comparable_artifact();
    let after = before.clone();
    // The comparability authority deliberately keeps the same-revision
    // pair valid; movement is a verify-layer requirement (#2922 PR A).
    assert_eq!(validate_comparable_pair(&before, &after), Ok(()));
    let refusal = validate_verify_movement(&before, &after);
    assert!(
        matches!(&refusal, Err(AgentVerifyMovementError::NoMovement { .. })),
        "expected the typed no-movement refusal, got {refusal:?}"
    );
    if let Err(error) = refusal {
        let text = error.to_string();
        assert!(text.contains("no repository movement")
            && text.contains("the repository is still at aaaaaaa")
            && text.contains("nothing has changed since the before phase and there is nothing to compare yet; make the edit, then regenerate the after snapshot")
            // The old internal wording and the full 40-character
            // revision must not come back.
            && !text.contains("both are current")
            && !text.contains(&"a".repeat(40)));
    }

    // A disclosed non-current observation stays admissible at this layer.
    let mut dirty_after = after.clone();
    dirty_after.currentness = ArtifactCurrentness::DirtyWorktree;
    assert_eq!(validate_verify_movement(&before, &dirty_after), Ok(()));
    let mut historical_after = after.clone();
    historical_after.currentness = ArtifactCurrentness::Historical;
    assert_eq!(validate_verify_movement(&before, &historical_after), Ok(()));

    // A distinct revision carries movement regardless of currentness.
    let mut moved_after = after.clone();
    moved_after.repository_head = "b".repeat(40);
    moved_after.snapshot_identity = format!("snapshot:input:stable;revision:{}", "b".repeat(40));
    assert_eq!(validate_verify_movement(&before, &moved_after), Ok(()));
}

#[test]
fn repo_exposure_identity_changes_with_controlled_git_revision() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n")
            .map_err(|error| format!("write Cargo.toml: {error}"))?;
        run_git(&root, &["add", "Cargo.toml"])?;
        run_git(
            &root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "-m",
                "before",
            ],
        )?;
        let config = crate::config::RiprConfig::default();
        let before = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let before_artifact = repo_exposure_artifact_metadata(&before, "sha256:test")?;

        run_git(
            &root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "after",
            ],
        )?;
        let after = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let after_artifact = repo_exposure_artifact_metadata(&after, "sha256:test")?;

        if before.input_identity != after.input_identity {
            return Err(
                "controlled Git revisions must preserve the comparable input identity".to_string(),
            );
        }
        let before_snapshot = before_artifact["snapshot_identity"]
            .as_str()
            .ok_or_else(|| "before artifact omitted snapshot identity".to_string())?;
        let after_snapshot = after_artifact["snapshot_identity"]
            .as_str()
            .ok_or_else(|| "after artifact omitted snapshot identity".to_string())?;
        let before_head = before_artifact["repository"]["head"]
            .as_str()
            .ok_or_else(|| "before artifact omitted repository head".to_string())?;
        let after_head = after_artifact["repository"]["head"]
            .as_str()
            .ok_or_else(|| "after artifact omitted repository head".to_string())?;
        if before_snapshot != repo_exposure_snapshot_identity(&before.input_identity, before_head)
            || after_snapshot != repo_exposure_snapshot_identity(&after.input_identity, after_head)
        {
            return Err(
                "snapshot identity must use the production snapshot identity builder".to_string(),
            );
        }
        if before_snapshot == after_snapshot {
            return Err(
                "controlled Git revisions must produce distinct snapshot identities".to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

fn commit_fixture_file(root: &Path) -> Result<(), String> {
    std::fs::write(root.join("Cargo.toml"), "[workspace]\n")
        .map_err(|error| format!("write Cargo.toml: {error}"))?;
    run_git(root, &["add", "Cargo.toml"])?;
    run_git(
        root,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ],
    )?;
    Ok(())
}

/// Render a canonical artifact document with the content commitment left
/// at the fixed placeholder so variants can be recommitted after edits.
fn repo_exposure_raw_with_placeholder(root: &Path) -> Result<String, String> {
    let context = RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        "draft".to_string(),
        None,
        &crate::config::RiprConfig::default(),
    )?;
    let identity = repo_exposure_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
    let document = json!({
        "schema_version": crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
        "scope": "repo",
        "run_status": "complete",
        "artifact": identity,
        "seams": [],
    });
    serde_json::to_string_pretty(&document)
        .map_err(|error| format!("render artifact document: {error}"))
}

fn commit_content(raw_with_placeholder: &str) -> Result<String, String> {
    let digest =
        content_sha256_with_placeholder(raw_with_placeholder).map_err(|error| error.to_string())?;
    // Exact-one rule: splice only the governed field. A global
    // `str::replace` would also rewrite decoy placeholder-shaped strings
    // elsewhere in the document, which the commitment law forbids.
    replace_content_commitment(raw_with_placeholder, &digest).map_err(|error| error.to_string())
}

#[test]
fn repo_exposure_metadata_carries_generated_at_unix_ms() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &crate::config::RiprConfig::default(),
        )?;
        let before = crate::git::test_process_spawns();
        let metadata = repo_exposure_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
        assert_eq!(
            crate::git::test_process_spawns() - before,
            2,
            "a clean committed artifact needs one tracked-status/HEAD read and one untracked Rust read",
        );
        let generated_at = metadata["generated_at"]
            .as_str()
            .ok_or_else(|| "artifact metadata omitted generated_at".to_string())?;
        let millis = generated_at.strip_prefix("unix_ms:").ok_or_else(|| {
            format!("generated_at must use the unix_ms: shape, got {generated_at}")
        })?;
        if millis.parse::<u128>().is_err() {
            return Err(format!(
                "generated_at millis must parse, got {generated_at}"
            ));
        }

        // The two-pass content commitment must keep the stamp fixed:
        // the spliced document carries the same generated_at the hash
        // pass committed.
        let raw_with_placeholder = serde_json::to_string_pretty(&json!({
            "schema_version": crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
            "scope": "repo",
            "run_status": "complete",
            "artifact": metadata,
            "seams": [],
        }))
        .map_err(|error| format!("render artifact document: {error}"))?;
        let digest = content_sha256_with_placeholder(&raw_with_placeholder)
            .map_err(|error| error.to_string())?;
        let committed = replace_content_commitment(&raw_with_placeholder, &digest)
            .map_err(|error| error.to_string())?;
        let committed_value: Value = serde_json::from_str(&committed)
            .map_err(|error| format!("parse committed document: {error}"))?;
        if committed_value["artifact"]["generated_at"] != metadata["generated_at"] {
            return Err("content commitment changed generated_at across passes".to_string());
        }
        // And a fresh metadata stamp must land within the same run.
        let seams_metadata = repo_seams_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
        let seams_generated_at = seams_metadata["generated_at"]
            .as_str()
            .ok_or_else(|| "repo-seams metadata omitted generated_at".to_string())?;
        if !seams_generated_at.starts_with("unix_ms:") {
            return Err(format!(
                "repo-seams generated_at must use the unix_ms: shape, got {seams_generated_at}"
            ));
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup
}

#[test]
fn repo_exposure_validation_requires_exact_snapshot_identity() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let raw = commit_content(&placeholder_raw)?;
        let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("canonical artifact must validate: {error}"))?;
        if validated.currentness != ArtifactCurrentness::Current {
            return Err("fresh canonical artifact must be current".to_string());
        }

        let head = validated.repository_head.clone();
        let input = validated.input_identity.clone();
        let valid_snapshot = validated.snapshot_identity.clone();
        let wrong_head = "0".repeat(40);
        let cases = [
            (
                "wrong revision component",
                repo_exposure_snapshot_identity(&input, &wrong_head),
            ),
            (
                "wrong input component",
                repo_exposure_snapshot_identity("input:0000000000000000", &head),
            ),
            (
                "prefix-compatible legacy shape",
                format!("snapshot:{input}"),
            ),
            (
                "arbitrary prefix-compatible text",
                "snapshot:input:arbitrary".to_string(),
            ),
            (
                "reordered components",
                format!("revision:{head};snapshot:{input}"),
            ),
        ];
        for (case, snapshot) in cases {
            if snapshot == valid_snapshot {
                return Err(format!(
                    "{case} fixture must differ from the valid snapshot identity"
                ));
            }
            let tampered = commit_content(&placeholder_raw.replace(&valid_snapshot, &snapshot))?;
            match validate_repo_exposure_artifact(&root, &tampered, "test before") {
                Err(error) if error.contains("snapshot identity does not match") => {}
                Err(error) => {
                    return Err(format!("{case}: unexpected rejection reason: {error}"));
                }
                Ok(_) => {
                    return Err(format!(
                        "{case}: tampered snapshot identity must be rejected"
                    ));
                }
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// Mutate one identity field of a canonical placeholder document,
/// recommit the content, and return the validator result.
fn validate_mutated_identity(
    root: &Path,
    document: &Value,
    mutate: impl Fn(&mut Value),
) -> Result<Result<ValidatedArtifact, String>, String> {
    let mut tampered = document.clone();
    mutate(&mut tampered);
    let rendered = serde_json::to_string_pretty(&tampered)
        .map_err(|error| format!("render tampered document: {error}"))?;
    let committed = commit_content(&rendered)?;
    Ok(validate_repo_exposure_artifact(
        root,
        &committed,
        "test before",
    ))
}

fn expect_identity_rejection(
    case: &str,
    result: Result<ValidatedArtifact, String>,
    expected: &str,
) -> Result<(), String> {
    match result {
        Err(error) if error.contains(expected) => Ok(()),
        Err(error) => Err(format!("{case}: unexpected rejection reason: {error}")),
        Ok(_) => Err(format!("{case}: mutated artifact must be rejected")),
    }
}

type IdentityMutationCase = (&'static str, fn(&mut Value));

#[test]
fn repo_exposure_validation_rejects_invalid_producer_identity() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let cases: [IdentityMutationCase; 11] = [
            ("artifact kind is not repo_exposure", |document| {
                document["artifact"]["kind"] = json!("repo_exposure_forged");
            }),
            ("artifact schema version is unsupported", |document| {
                document["artifact"]["schema_version"] = json!("2");
            }),
            ("canonicalization is unsupported", |document| {
                document["artifact"]["canonicalization"] = json!("pretty_json_v0");
            }),
            ("producer tool is not ripr", |document| {
                document["artifact"]["producer"]["tool"] = json!("forged");
            }),
            ("producer version is empty", |document| {
                document["artifact"]["producer"]["version"] = json!("");
            }),
            ("analysis format is unsupported", |document| {
                document["artifact"]["analysis"]["format"] = json!("repo-exposure-yaml");
            }),
            ("analysis mode is empty", |document| {
                document["artifact"]["analysis"]["mode"] = json!("");
            }),
            ("analysis input identity is empty", |document| {
                document["artifact"]["analysis"]["input_identity"] = json!("");
            }),
            ("analysis command is wrong", |document| {
                document["artifact"]["analysis"]["command"] = json!("ripr check");
            }),
            ("analysis profile differs from mode", |document| {
                document["artifact"]["analysis"]["profile"] = json!("release");
            }),
            ("analysis worktree state is unknown", |document| {
                document["artifact"]["analysis"]["worktree"] = json!("unknown");
            }),
        ];
        for (case, mutate) in cases {
            let mutated = validate_mutated_identity(&root, &document, mutate)?;
            expect_identity_rejection(case, mutated, "invalid or unknown producer identity")?;
        }
        let unavailable = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["analysis"]["worktree"] = json!("unavailable");
        })?;
        expect_identity_rejection(
            "unavailable worktree provenance",
            unavailable,
            "Git/revision provenance",
        )?;
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_validation_rejects_unsupported_document_schema() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let mutated = validate_mutated_identity(&root, &document, |document| {
            document["schema_version"] = json!("9.0");
        })?;
        expect_identity_rejection(
            "document schema version",
            mutated,
            "unsupported repo-exposure schema",
        )
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_validation_rejects_malformed_generated_at_stamp() -> Result<(), String> {
    // #7369 follow-up from the Rust Small clippy gate: the disclosure
    // stamp is part of the identity envelope, so validation reads it — a
    // stamp that is not a `unix_ms:` millisecond disclosure fails closed,
    // while a well-formed one keeps validating.
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let malformed = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["generated_at"] = json!("2026-10-12T12:00:00Z");
        })?;
        expect_identity_rejection(
            "non-unix_ms generated_at stamp",
            malformed,
            "neither a unix_ms millisecond disclosure nor",
        )?;
        let fallback = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["generated_at"] = json!("unavailable");
        })?;
        match fallback {
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "the documented unavailable fallback must keep validating: {error}"
                ));
            }
        }
        let well_formed = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["generated_at"] = json!("unix_ms:1760000000000");
        })?;
        match well_formed {
            Ok(_) => Ok(()),
            Err(error) => Err(format!(
                "a well-formed unix_ms stamp must keep validating: {error}"
            )),
        }
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_validation_rejects_foreign_repository_root() -> Result<(), String> {
    let root = temporary_git_root()?;
    let foreign = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let raw = commit_content(&placeholder_raw)?;
        match validate_repo_exposure_artifact(&foreign, &raw, "test before") {
            Err(error) if error.contains("repository root") && error.contains("does not match") => {
                Ok(())
            }
            Err(error) => Err(format!("unexpected rejection reason: {error}")),
            Ok(_) => Err("an artifact bound to another root must be rejected".to_string()),
        }
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    let cleanup_foreign = std::fs::remove_dir_all(&foreign)
        .map_err(|error| format!("remove foreign temp root: {error}"));
    result?;
    cleanup?;
    cleanup_foreign?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn repo_exposure_literal_unix_root_is_admitted_only_at_its_producer() -> Result<(), String> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    struct OwnedRoot(PathBuf);
    impl Drop for OwnedRoot {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0) {
                eprintln!(
                    "remove owned artifact fixture {}: {error}",
                    self.0.display()
                );
            }
        }
    }
    let parent = temporary_git_root()?;
    let _owned = OwnedRoot(parent.clone());
    (|| -> Result<(), String> {
        let root = parent.join("team\\repo 'quoted'");
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        crate::testing::fixture_git::fixture_git_ok(&root, &["init"])?;
        run_git(&root, &["config", "user.name", "RIPR test"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        commit_fixture_file(&root)?;
        let decoy_parent = parent.join("team");
        std::fs::create_dir(&decoy_parent).map_err(|error| error.to_string())?;
        let decoy = decoy_parent.join("repo 'quoted'");
        crate::testing::fixture_git::fixture_git_ok(
            &parent,
            &[
                "clone",
                "--quiet",
                "--no-hardlinks",
                root.to_str()
                    .ok_or_else(|| "fixture root is not UTF-8".to_string())?,
                decoy
                    .to_str()
                    .ok_or_else(|| "fixture decoy is not UTF-8".to_string())?,
            ],
        )?;
        let actual = std::fs::metadata(&root).map_err(|error| error.to_string())?;
        let other = std::fs::metadata(&decoy).map_err(|error| error.to_string())?;
        assert_ne!((actual.dev(), actual.ino()), (other.dev(), other.ino()));
        assert_eq!(current_git_head(&root)?, current_git_head(&decoy)?);

        // Real producer metadata and exact governed content commitment;
        // neither repository.root nor its digest is edited by this test.
        let raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
        let bytes_before = raw.as_bytes().to_vec();
        let admitted = validate_repo_exposure_artifact(&root, &raw, "literal-root positive")
            .map_err(|error| format!("producer artifact failed root admission: {error}"))?;
        assert_eq!(admitted.currentness, ArtifactCurrentness::Current);
        let document: Value = serde_json::from_str(&raw).map_err(|error| error.to_string())?;
        let declared = document["artifact"]["repository"]["root"]
            .as_str()
            .ok_or_else(|| "producer omitted its repository root".to_string())?;
        let canonical = root.canonicalize().map_err(|error| error.to_string())?;
        assert_eq!(declared.as_bytes(), canonical.as_os_str().as_bytes());
        let refusal = validate_repo_exposure_artifact(&decoy, &raw, "slash-decoy control")
            .err()
            .ok_or_else(|| "producer artifact was admitted in its slash-path decoy".to_string())?;
        assert!(refusal.contains("repository root") && refusal.contains("does not match"));
        assert_eq!(raw.as_bytes(), bytes_before);
        Ok(())
    })()
}

#[test]
fn repo_exposure_validation_rejects_non_concrete_repository_head() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let head = document["artifact"]["repository"]["head"]
            .as_str()
            .ok_or_else(|| "fixture document omitted repository head".to_string())?
            .to_string();
        let cases = [
            ("symbolic revision", "HEAD".to_string()),
            ("short revision", head[..7].to_string()),
            ("padded revision", format!("{head}0")),
            ("non-hex revision", "g".repeat(40)),
        ];
        for (case, tampered_head) in cases {
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["repository"]["head"] = json!(tampered_head);
            })?;
            expect_identity_rejection(case, mutated, "invalid repository HEAD")?;
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_validation_rejects_repository_head_absent_from_the_repository()
-> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let original_head = document["artifact"]["repository"]["head"]
            .as_str()
            .ok_or_else(|| "fixture document omitted repository head".to_string())?
            .to_string();
        let input_identity = document["artifact"]["analysis"]["input_identity"]
            .as_str()
            .ok_or_else(|| "fixture document omitted input identity".to_string())?
            .to_string();

        // A well-formed 40-hex head the repository does not hold: flip one
        // hex digit of the real head so the mutation stays well-formed
        // but cannot name the real commit. The snapshot identity is
        // updated to match so only the presence check fires.
        let absent_head = format!(
            "{}{}",
            if original_head.starts_with('0') {
                "1"
            } else {
                "0"
            },
            &original_head[1..]
        );
        if absent_head == original_head {
            return Err("absent-head mutation must differ from the original head".to_string());
        }
        let absent_snapshot = repo_exposure_snapshot_identity(&input_identity, &absent_head);
        let mutated = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["repository"]["head"] = json!(absent_head.as_str());
            document["artifact"]["snapshot_identity"] = json!(absent_snapshot.as_str());
        })?;
        match mutated {
            Err(error) if error.contains("is not present in the checked repository") => {}
            Err(error) => {
                return Err(format!(
                    "absent head: unexpected rejection reason: {error} (original head {original_head}, mutated head {absent_head})"
                ));
            }
            Ok(_) => {
                return Err(format!(
                    "absent head: mutated artifact must be rejected (original head {original_head}, mutated head {absent_head}, mutated snapshot {absent_snapshot})"
                ));
            }
        }

        // A well-formed object the repository holds that is not a commit.
        let tree = run_git(&root, &["rev-parse", "HEAD^{tree}"])?
            .trim()
            .to_string();
        let tree_snapshot = repo_exposure_snapshot_identity(&input_identity, &tree);
        let mutated = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["repository"]["head"] = json!(tree.as_str());
            document["artifact"]["snapshot_identity"] = json!(tree_snapshot.as_str());
        })?;
        match mutated {
            Err(error) if error.contains("names a tree, not a commit") => {}
            Err(error) => {
                return Err(format!(
                    "non-commit head: unexpected rejection reason: {error} (original head {original_head}, mutated head {tree})"
                ));
            }
            Ok(_) => {
                return Err(format!(
                    "non-commit head: mutated artifact must be rejected (original head {original_head}, mutated head {tree})"
                ));
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

fn commit_empty(root: &Path, message: &str) -> Result<(), String> {
    run_git(
        root,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            message,
        ],
    )?;
    Ok(())
}

/// Build and validate a canonical artifact bound to the repository's
/// current HEAD.
fn validated_artifact_at_head(root: &Path, label: &str) -> Result<ValidatedArtifact, String> {
    let placeholder_raw = repo_exposure_raw_with_placeholder(root)?;
    let raw = commit_content(&placeholder_raw)?;
    validate_repo_exposure_artifact(root, &raw, label)
}

#[test]
fn pair_lineage_rejects_reversed_revisions() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let before = validated_artifact_at_head(&root, "test before")?;
        commit_empty(&root, "after")?;
        let after = validated_artifact_at_head(&root, "test after")?;
        // Positive control: ordered movement is lineage-valid.
        validate_pair_lineage(&root, &before, &after)
            .map_err(|error| format!("ordered revisions must be lineage-valid: {error}"))?;
        // Comparability alone does not catch a swapped pair: the artifacts
        // stay mutually comparable, so only the lineage check can fire.
        validate_comparable_pair(&after, &before)
            .map_err(|error| format!("swapped pair must stay comparable: {error}"))?;
        match validate_pair_lineage(&root, &after, &before) {
            Err(error) if error.contains("revisions are reversed") => {}
            Err(error) => {
                return Err(format!(
                    "reversed pair: unexpected rejection reason: {error}"
                ));
            }
            Ok(()) => {
                return Err(format!(
                    "reversed pair must be rejected (ordered before head {}, ordered after head {})",
                    before.repository_head, after.repository_head
                ));
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn pair_lineage_rejects_unrelated_revisions() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let before = validated_artifact_at_head(&root, "test before")?;
        // An orphan branch shares no history with the before commit while
        // both objects stay present in the checked repository.
        run_git(&root, &["checkout", "--orphan", "unrelated-lineage"])?;
        run_git(
            &root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "-m",
                "unrelated after",
            ],
        )?;
        let after = validated_artifact_at_head(&root, "test after")?;
        validate_comparable_pair(&before, &after)
            .map_err(|error| format!("unrelated pair must stay comparable: {error}"))?;
        match validate_pair_lineage(&root, &before, &after) {
            Err(error) if error.contains("revisions are unrelated") => {}
            Err(error) => {
                return Err(format!(
                    "unrelated pair: unexpected rejection reason: {error}"
                ));
            }
            Ok(()) => {
                return Err(format!(
                    "unrelated pair must be rejected (before head {}, after head {})",
                    before.repository_head, after.repository_head
                ));
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_currentness_tracks_live_repository_state() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let raw = commit_content(&placeholder_raw)?;
        let current = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("fresh canonical artifact must validate: {error}"))?;
        if current.currentness != ArtifactCurrentness::Current {
            return Err("fresh canonical artifact must be current".to_string());
        }
        // Positive control: revalidation at the same revision preserves
        // every validated field, including input and snapshot identity.
        let revalidated = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("revalidation must succeed: {error}"))?;
        if revalidated != current {
            return Err(
                "same-revision revalidation must produce identical validated fields".to_string(),
            );
        }
        // A declared-clean artifact must not hide a dirty worktree: the
        // validator checks the live repository, not the claim.
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
            .map_err(|error| format!("dirty fixture file: {error}"))?;
        let dirty = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("dirty revalidation must succeed: {error}"))?;
        if dirty.currentness != ArtifactCurrentness::DirtyWorktree {
            return Err("a dirty worktree must be disclosed as DirtyWorktree".to_string());
        }
        run_git(&root, &["checkout", "--", "Cargo.toml"])?;
        let restored = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("restored revalidation must succeed: {error}"))?;
        if restored.currentness != ArtifactCurrentness::Current {
            return Err("a restored clean worktree must validate as current".to_string());
        }
        // Replaying the same artifact bytes after the repository moves
        // must disclose Historical, not current.
        run_git(
            &root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "advance",
            ],
        )?;
        let historical = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("historical revalidation must succeed: {error}"))?;
        if historical.currentness != ArtifactCurrentness::Historical {
            return Err(
                "an artifact replayed after repository movement must be historical".to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn repo_exposure_declared_dirty_is_never_reported_current() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        // Produce the artifact while the worktree is dirty so it honestly
        // declares `worktree: "dirty"`.
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
            .map_err(|error| format!("dirty fixture file: {error}"))?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let raw = commit_content(&placeholder_raw)?;
        // Restoring a clean worktree must not upgrade a declared-dirty
        // artifact to current.
        run_git(&root, &["checkout", "--", "Cargo.toml"])?;
        let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
            .map_err(|error| format!("declared-dirty artifact must validate: {error}"))?;
        if validated.currentness != ArtifactCurrentness::DirtyWorktree {
            return Err(
                "a declared-dirty artifact must stay DirtyWorktree on a clean worktree".to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn historical_classification_preserves_production_time_dirty_fact() -> Result<(), String> {
    let advance = |root: &Path| {
        run_git(
            root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "advance",
            ],
        )
    };
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        // Clean-produced artifact.
        let clean_raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
        // Dirty-produced artifact at the same revision.
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
            .map_err(|error| format!("dirty fixture file: {error}"))?;
        let dirty_raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
        run_git(&root, &["checkout", "--", "Cargo.toml"])?;

        // Current-revision controls: the flag mirrors the declaration,
        // but the verify-facing projection stays false because currentness
        // already discloses the dirty side.
        let clean_now = validate_repo_exposure_artifact(&root, &clean_raw, "clean")?;
        let dirty_now = validate_repo_exposure_artifact(&root, &dirty_raw, "dirty")?;
        if clean_now.produced_from_dirty || !dirty_now.produced_from_dirty {
            return Err("flag must mirror the envelope worktree declaration".to_string());
        }
        if clean_now.historical_produced_from_dirty()
            || dirty_now.currentness != ArtifactCurrentness::DirtyWorktree
            || dirty_now.historical_produced_from_dirty()
        {
            return Err("non-historical artifacts must not set the verify field".to_string());
        }

        advance(&root)?;
        let clean_hist = validate_repo_exposure_artifact(&root, &clean_raw, "clean")?;
        let dirty_hist = validate_repo_exposure_artifact(&root, &dirty_raw, "dirty")?;
        if clean_hist.currentness != ArtifactCurrentness::Historical
            || dirty_hist.currentness != ArtifactCurrentness::Historical
        {
            return Err("both artifacts must be historical after movement".to_string());
        }
        if clean_hist.historical_produced_from_dirty() {
            return Err("clean-produced historical must not report dirty".to_string());
        }
        if !dirty_hist.historical_produced_from_dirty() {
            return Err("dirty-produced historical must preserve the dirty fact".to_string());
        }
        // Pair tokens are unchanged by the additive flag.
        if pair_currentness_label(&clean_hist.currentness, &dirty_hist.currentness)
            != "historical_noncurrent"
        {
            return Err("pair token must stay historical_noncurrent".to_string());
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn untracked_rust_sources_make_the_worktree_dirty() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
        let clean = |label: &str| -> Result<(), String> {
            if current_git_worktree_status(&root)? != "clean" {
                return Err(format!("{label}: producer must report clean"));
            }
            let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("{label}: validation failed: {error}"))?;
            if validated.currentness != ArtifactCurrentness::Current {
                return Err(format!("{label}: verifier must report current"));
            }
            Ok(())
        };
        clean("baseline")?;
        // Controls: files the analysis never reads stay clean.
        std::fs::write(root.join("notes.txt"), "scratch\n")
            .map_err(|error| format!("write notes: {error}"))?;
        std::fs::write(root.join(".gitignore"), "ignored.rs\n")
            .map_err(|error| format!("write ignore: {error}"))?;
        run_git(&root, &["add", ".gitignore"])?;
        run_git(&root, &["commit", "--quiet", "-m", "ignore"])?;
        std::fs::write(root.join("ignored.rs"), "fn ignored() {}\n")
            .map_err(|error| format!("write ignored: {error}"))?;
        let raw_after_commit = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
        let still_clean = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
            .map_err(|error| format!("control validation failed: {error}"))?;
        if current_git_worktree_status(&root)? != "clean"
            || still_clean.currentness != ArtifactCurrentness::Current
        {
            return Err("untracked non-Rust and gitignored Rust files must stay clean".into());
        }
        // An untracked Rust source is analyzed input, so it is dirty.
        std::fs::write(root.join("extra.rs"), "pub fn extra() {}\n")
            .map_err(|error| format!("write extra: {error}"))?;
        if current_git_worktree_status(&root)? != "dirty" {
            return Err("untracked Rust source must make the producer report dirty".into());
        }
        let dirty = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
            .map_err(|error| format!("dirty validation failed: {error}"))?;
        if dirty.currentness != ArtifactCurrentness::DirtyWorktree {
            return Err("untracked Rust source must disclose DirtyWorktree".into());
        }
        // The probe is not root-only: a nested source under a spaced path
        // is analyzed input too, so it must also be dirty on its own.
        std::fs::remove_file(root.join("extra.rs"))
            .map_err(|error| format!("remove extra: {error}"))?;
        if current_git_worktree_status(&root)? != "clean" {
            return Err("removing the untracked source must restore clean".into());
        }
        let nested = root.join("crates/nested dir/src");
        std::fs::create_dir_all(&nested).map_err(|error| format!("create nested: {error}"))?;
        std::fs::write(nested.join("deep.rs"), "pub fn deep() {}\n")
            .map_err(|error| format!("write nested: {error}"))?;
        if current_git_worktree_status(&root)? != "dirty" {
            return Err("untracked nested Rust source must report dirty".into());
        }
        let nested_dirty = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
            .map_err(|error| format!("nested validation failed: {error}"))?;
        if nested_dirty.currentness != ArtifactCurrentness::DirtyWorktree {
            return Err("untracked nested Rust source must disclose DirtyWorktree".into());
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// A temp path that does not exist yet, for `git clone` targets.
fn fresh_temp_path(label: &str) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    Ok(std::env::temp_dir().join(format!("ripr-artifact-{label}-{stamp}")))
}

/// Clone `source` into a fresh temp path so two checkouts share the same
/// commit, manifest, and lockfile contents under different roots.
fn clone_git_root(source: &Path) -> Result<PathBuf, String> {
    let destination = fresh_temp_path("clone")?;
    // Fixture setup, not an analysis call: the trusted fixture runner allows
    // the local `file` transport that ripr's own git calls refuse (#17489).
    if let Err(error) = crate::testing::fixture_git::fixture_git_ok(
        source,
        &[
            "clone",
            "--quiet",
            &source.display().to_string(),
            &destination.display().to_string(),
        ],
    ) {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(format!(
            "git clone {} -> {} failed: {error}",
            source.display(),
            destination.display(),
        ));
    }
    Ok(destination)
}

fn artifact_metadata(
    root: &Path,
    mode: &str,
    base_revision: Option<String>,
    config: &crate::config::RiprConfig,
) -> Result<(RepoExposureArtifactContext, Value), String> {
    let context = RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        mode.to_string(),
        base_revision,
        config,
    )?;
    let metadata = repo_exposure_artifact_metadata(&context, "sha256:test")?;
    Ok((context, metadata))
}

/// (#2823 test 1) Two equivalent checkouts of the same commit under
/// different temporary roots share one portable semantic input identity
/// and snapshot identity, while `repository.root` stays concrete
/// per-checkout evidence.
#[test]
fn repo_exposure_input_identity_is_portable_across_checkout_roots() -> Result<(), String> {
    let root_a = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root_a)?;
        let root_b = clone_git_root(&root_a)?;
        let result = (|| -> Result<(), String> {
            let config = crate::config::RiprConfig::default();
            let (context_a, metadata_a) = artifact_metadata(&root_a, "draft", None, &config)?;
            let (context_b, metadata_b) = artifact_metadata(&root_b, "draft", None, &config)?;
            let prefix = format!("input:{INPUT_IDENTITY_VERSION}:");
            if !context_a.input_identity.starts_with(&prefix) {
                return Err(format!(
                    "input identity {} must carry the current version prefix {prefix}",
                    context_a.input_identity
                ));
            }
            if context_a.input_identity != context_b.input_identity {
                return Err(format!(
                    "equivalent checkouts must share one input identity: {} vs {}",
                    context_a.input_identity, context_b.input_identity
                ));
            }
            if metadata_a["snapshot_identity"] != metadata_b["snapshot_identity"] {
                return Err(format!(
                    "equivalent checkouts at the same revision must share one snapshot identity: {:?} vs {:?}",
                    metadata_a["snapshot_identity"], metadata_b["snapshot_identity"]
                ));
            }
            if metadata_a["repository"]["root"] == metadata_b["repository"]["root"] {
                return Err(
                    "distinct checkouts must keep distinct concrete repository roots".to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_b).map_err(|error| format!("remove clone root: {error}"));
        result?;
        cleanup?;
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// (#2823 test 2) Portability of the semantic identity does not weaken
/// the concrete-instance check: an artifact emitted in root A is still
/// rejected when verified against an equivalent clone at root B, and by
/// the root-mismatch check specifically.
#[test]
fn repo_exposure_artifact_from_one_root_is_rejected_at_an_equivalent_clone() -> Result<(), String> {
    let root_a = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root_a)?;
        let root_b = clone_git_root(&root_a)?;
        let result = (|| -> Result<(), String> {
            let raw = commit_content(&repo_exposure_raw_with_placeholder(&root_a)?)?;
            // Positive control: the artifact validates at its own root.
            validate_repo_exposure_artifact(&root_a, &raw, "test before")
                .map_err(|error| format!("artifact must validate at its own root: {error}"))?;
            match validate_repo_exposure_artifact(&root_b, &raw, "test before") {
                Err(error)
                    if error.contains("repository root") && error.contains("does not match") =>
                {
                    Ok(())
                }
                Err(error) => Err(format!(
                    "foreign clone: unexpected rejection reason (must be the repository root mismatch): {error}"
                )),
                Ok(_) => Err(
                    "an artifact bound to root A must be rejected at equivalent clone B"
                        .to_string(),
                ),
            }
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_b).map_err(|error| format!("remove clone root: {error}"));
        result?;
        cleanup?;
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// (#2823 test 3) Revision-only movement in one root: the input identity
/// is unchanged (the revision is not a semantic input) while the snapshot
/// identity tracks the new head.
#[test]
fn repo_exposure_revision_movement_keeps_input_identity_and_moves_snapshot() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let (before, before_metadata) = artifact_metadata(&root, "draft", None, &config)?;
        commit_empty(&root, "advance")?;
        let (after, after_metadata) = artifact_metadata(&root, "draft", None, &config)?;
        if before.input_identity != after.input_identity {
            return Err(
                "revision-only movement must not change the portable input identity".to_string(),
            );
        }
        if before_metadata["repository"]["head"] == after_metadata["repository"]["head"] {
            return Err("the fixture commit must move the repository head".to_string());
        }
        if before_metadata["snapshot_identity"] == after_metadata["snapshot_identity"] {
            return Err("revision movement must change the snapshot identity".to_string());
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// A diff check consumes settings the Rust-only inventory never reads
/// (here the TypeScript path resolution; Rust-only builds have no such setting), so the findings artifact's input
/// identity must move with them
/// while the repo-exposure identity stays put (#9103 review).
#[cfg(feature = "lang-typescript")]
#[test]
fn check_findings_identity_tracks_diff_only_settings_but_repo_exposure_does_not()
-> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let plain = crate::config::RiprConfig::default();
        let moved =
            crate::config::tests_only_parse("[typescript]\nresolve_tsconfig_paths = false\n")?;
        let findings = |config: &crate::config::RiprConfig| {
            RepoExposureArtifactContext::for_check_findings(
                root.clone(),
                "draft".to_string(),
                None,
                &crate::analysis_outcome::CheckFindingsInputs {
                    config_identity: crate::config::check_artifact_config_identity_hash(config),
                    include_unchanged_tests: true,
                    languages: vec![crate::domain::LanguageId::Rust],
                    perl_facts_used: false,
                },
            )
        };
        let exposure = |config: &crate::config::RiprConfig| {
            RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                config,
            )
        };
        if findings(&plain)?.input_identity == findings(&moved)?.input_identity {
            return Err("a diff-only setting must change the findings identity".to_string());
        }
        if exposure(&plain)?.input_identity != exposure(&moved)?.input_identity {
            return Err(
                "the Rust-only inventory identity must ignore a diff-only setting".to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

#[test]
fn check_findings_binds_resolved_languages_and_refuses_unbound_packets() -> Result<(), String> {
    use crate::analysis_outcome::CheckFindingsInputs;
    use crate::domain::LanguageId;
    let root = temporary_git_root()?;
    let result = (|| {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let inputs = CheckFindingsInputs {
            config_identity: crate::config::check_artifact_config_identity_hash(&config),
            include_unchanged_tests: true,
            languages: vec![LanguageId::Rust],
            perl_facts_used: false,
        };
        let identity = |inputs: &CheckFindingsInputs| {
            RepoExposureArtifactContext::for_check_findings(
                root.clone(),
                "draft".to_string(),
                None,
                inputs,
            )
        };
        let base = identity(&inputs)?.input_identity;
        let mut changed = inputs.clone();
        changed.languages.push(LanguageId::Perl);
        assert_ne!(
            base,
            identity(&changed)?.input_identity,
            "language selection is bound even when config fields stay fixed"
        );
        let reordered = CheckFindingsInputs {
            languages: vec![LanguageId::Perl, LanguageId::Rust],
            ..changed.clone()
        };
        assert_eq!(
            identity(&changed)?.input_identity,
            identity(&reordered)?.input_identity,
            "language order is not semantic"
        );
        changed.perl_facts_used = true;
        assert!(
            identity(&changed).is_err(),
            "an unbound consumed packet must not be certified"
        );
        Ok(())
    })();
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
    result
}

/// (#2823 test 4) Movement of every semantic input — mode, base, config,
/// manifest content, lockfile content — changes the input identity. The
/// profile is bound to the mode by envelope validation
/// (`profile == mode`), so a distinct-profile construction cannot reach
/// the validator; the canonical string states `profile=` explicitly so a
/// future producer that separates the two is versioned honestly.
#[test]
fn repo_exposure_input_identity_tracks_every_semantic_input() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let baseline = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let expect_drift =
            |case: &str, moved: &RepoExposureArtifactContext| -> Result<(), String> {
                if moved.input_identity == baseline.input_identity {
                    return Err(format!("{case} must change the input identity"));
                }
                Ok(())
            };

        let moved_mode = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "deep".to_string(),
            None,
            &config,
        )?;
        expect_drift("mode movement", &moved_mode)?;

        let moved_base = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            Some("origin/main".to_string()),
            &config,
        )?;
        expect_drift("base revision movement", &moved_base)?;

        let moved_config =
            crate::config::tests_only_parse("[oracles]\nsnapshot_strength = \"strong\"\n")?;
        if crate::config::check_artifact_config_identity_hash(&moved_config)
            == crate::config::check_artifact_config_identity_hash(&config)
        {
            return Err(
                "the oracle-policy fixture must change the config identity hash".to_string(),
            );
        }
        let moved_config_context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &moved_config,
        )?;
        expect_drift("config identity movement", &moved_config_context)?;

        std::fs::write(root.join("Cargo.toml"), "[workspace]\n# moved manifest\n")
            .map_err(|error| format!("move manifest: {error}"))?;
        let moved_manifest = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        expect_drift("manifest content movement", &moved_manifest)?;

        // v4 scope: an untracked lockfile (what the first `cargo test`
        // writes in a crate that does not commit one) is build state, not
        // an analysis input, so creating or rewriting it keeps the
        // identity. Assert the precondition: Git does not track it.
        std::fs::write(
            root.join("Cargo.lock"),
            "# generated lockfile\nversion = 4\n",
        )
        .map_err(|error| format!("write untracked lockfile: {error}"))?;
        if !run_git(&root, &["ls-files", "--", "Cargo.lock"])?
            .trim()
            .is_empty()
        {
            return Err("the generated lockfile must start untracked".to_string());
        }
        let manifest_only = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let untracked_lockfile = |case: &str| -> Result<(), String> {
            let context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            if context.input_identity != manifest_only.input_identity {
                return Err(format!("{case} must not change the input identity"));
            }
            Ok(())
        };
        std::fs::remove_file(root.join("Cargo.lock"))
            .map_err(|error| format!("remove untracked lockfile: {error}"))?;
        untracked_lockfile("removing an untracked lockfile")?;
        std::fs::write(
            root.join("Cargo.lock"),
            "# regenerated lockfile\nversion = 4\n",
        )
        .map_err(|error| format!("rewrite untracked lockfile: {error}"))?;
        untracked_lockfile("rewriting an untracked lockfile")?;

        // Tracking the lockfile makes it an analysis input: staging it,
        // and then changing its content, each move the identity.
        run_git(&root, &["add", "Cargo.lock"])?;
        let tracked_lockfile = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        if tracked_lockfile.input_identity == manifest_only.input_identity {
            return Err("tracking the lockfile must change the input identity".to_string());
        }
        std::fs::write(root.join("Cargo.lock"), "# moved lockfile\nversion = 4\n")
            .map_err(|error| format!("move lockfile: {error}"))?;
        let moved_lockfile = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        if moved_lockfile.input_identity == tracked_lockfile.input_identity {
            return Err(
                "tracked lockfile content movement must change the input identity".to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// (#2823 review repair) The config boundary is scoped to what the
/// repo-exposure producer actually consumes: a config differing from the
/// default only in `typescript.resolve_tsconfig_paths`, `perl.*`, or
/// `languages.enabled` — inputs the Rust-only seam inventory never reads —
/// produces the SAME input identity (the pair stays comparable), while an
/// oracle-policy change still moves it (positive control, also covered by
/// test 4).
#[test]
#[cfg(feature = "lang-typescript")]
fn repo_exposure_input_identity_ignores_unconsumed_config_fields() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let baseline = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        // Negative controls: SPEC-0140 finding-affecting fields the seam
        // inventory does not consume must NOT move the identity. First
        // pin that each fixture really does move the diff-check config
        // hash, so a vacuous fixture cannot hide a real regression.
        let unconsumed = [
            (
                "typescript.resolve_tsconfig_paths",
                "[typescript]\nresolve_tsconfig_paths = false\n",
            ),
            (
                "perl.timeout_ms",
                "[typescript]\nresolve_tsconfig_paths = false\n",
            ),
        ];
        for (case, toml) in unconsumed {
            let moved = crate::config::tests_only_parse(toml)?;
            if crate::config::check_artifact_config_identity_hash(&moved)
                == crate::config::check_artifact_config_identity_hash(&config)
            {
                return Err(format!(
                    "{case} fixture must move the diff-check (SPEC-0140) config hash, otherwise this test proves nothing"
                ));
            }
            if crate::config::repo_exposure_config_identity_hash(&moved)
                != crate::config::repo_exposure_config_identity_hash(&config)
            {
                return Err(format!(
                    "{case} is not consumed by the repo-exposure producer and must not move its config identity"
                ));
            }
            let context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &moved,
            )?;
            if context.input_identity != baseline.input_identity {
                return Err(format!(
                    "{case} must leave the repo-exposure input identity unchanged (comparable pair)"
                ));
            }
        }
        // `languages.enabled` is recorded elsewhere in the diff-check
        // identity (SPEC-0140 CapturedElsewhere) and unconsumed by the
        // Rust-only seam inventory, so it must not move this identity
        // either.
        let languages_moved =
            crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"typescript\"]\n")?;
        let languages_context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &languages_moved,
        )?;
        if languages_context.input_identity != baseline.input_identity {
            return Err(
                "languages.enabled must leave the repo-exposure input identity unchanged"
                    .to_string(),
            );
        }
        // Positive control: a consumed oracle field still moves it.
        let oracles_moved =
            crate::config::tests_only_parse("[oracles]\nsnapshot_strength = \"strong\"\n")?;
        let oracles_context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &oracles_moved,
        )?;
        if oracles_context.input_identity == baseline.input_identity {
            return Err("a consumed oracle-policy change must move the input identity".to_string());
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// #4788: generated-file patterns now change the seam population, so they
/// are consumed config. A before/after pair that differs only in those
/// patterns must not pass comparability.
#[test]
fn repo_exposure_input_identity_tracks_generated_file_patterns() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let baseline = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let moved = crate::config::tests_only_parse(
            "[languages.rust]\ngenerated_file_patterns = [\"src/ffi.rs\"]\n",
        )?;
        if crate::config::check_artifact_config_identity_hash(&moved)
            == crate::config::check_artifact_config_identity_hash(&config)
        {
            return Err(
                "generated_file_patterns fixture must move the diff-check config hash".to_string(),
            );
        }
        if crate::config::repo_exposure_config_identity_hash(&moved)
            == crate::config::repo_exposure_config_identity_hash(&config)
        {
            return Err(
                "generated_file_patterns is consumed by seam inventory and must move the repo-exposure config identity"
                    .to_string(),
            );
        }
        let moved_context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &moved,
        )?;
        if moved_context.input_identity == baseline.input_identity {
            return Err(
                "generated_file_patterns must move the repo-exposure input identity".to_string(),
            );
        }
        let mut before = comparable_artifact();
        before.input_identity = baseline.input_identity.clone();
        let mut after = before.clone();
        after.input_identity = moved_context.input_identity.clone();
        match validate_comparable_pair(&before, &after) {
            Err(ComparablePairError::InputDrift) => Ok(()),
            other => Err(format!(
                "pattern-changed pair must be incomparable, got {other:?}"
            )),
        }
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}
#[test]
fn repo_exposure_input_identity_tracks_handwritten_files() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let baseline = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &config,
        )?;
        let moved = crate::config::tests_only_parse(
            "[languages.rust]\nhandwritten_files = [\"src/schema.rs\"]\n",
        )?;
        if crate::config::check_artifact_config_identity_hash(&moved)
            == crate::config::check_artifact_config_identity_hash(&config)
        {
            return Err(
                "handwritten_files fixture must move the diff-check config hash".to_string(),
            );
        }
        if crate::config::repo_exposure_config_identity_hash(&moved)
            == crate::config::repo_exposure_config_identity_hash(&config)
        {
            return Err(
                "handwritten_files is consumed by seam inventory and must move the repo-exposure config identity"
                    .to_string(),
            );
        }
        let moved_context = RepoExposureArtifactContext::for_repo_exposure(
            root.clone(),
            "draft".to_string(),
            None,
            &moved,
        )?;
        if moved_context.input_identity == baseline.input_identity {
            return Err("handwritten_files must move the repo-exposure input identity".to_string());
        }
        let mut before = comparable_artifact();
        before.input_identity = baseline.input_identity.clone();
        let mut after = before.clone();
        after.input_identity = moved_context.input_identity.clone();
        match validate_comparable_pair(&before, &after) {
            Err(ComparablePairError::InputDrift) => Ok(()),
            other => Err(format!(
                "inclusion-changed pair must be incomparable, got {other:?}"
            )),
        }
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}
/// byte-stable in both identities.
#[test]
fn repo_exposure_identity_is_byte_stable_across_equivalent_reruns() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let config = crate::config::RiprConfig::default();
        let (first, first_metadata) = artifact_metadata(&root, "draft", None, &config)?;
        let (second, second_metadata) = artifact_metadata(&root, "draft", None, &config)?;
        if first.input_identity != second.input_identity {
            return Err("same-root reruns must keep a byte-stable input identity".to_string());
        }
        if first_metadata["snapshot_identity"] != second_metadata["snapshot_identity"] {
            return Err(
                "same-root same-revision reruns must keep a byte-stable snapshot identity"
                    .to_string(),
            );
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// #7370: `artifact.repository.root` embedded the verbatim `\\?\` device
/// spelling that `Path::canonicalize` produces on Windows — the one
/// machine-consumed field using a spelling no other ripr surface uses.
/// The rendered root strips the prefix (plain drive-letter form, stable
/// separators) on Windows and keeps the native spelling elsewhere;
/// `agent verify` re-canonicalizes the declared root and the repo-seams
/// check compares against this same renderer, so no consumer depends on
/// the prefixed form.
#[test]
fn artifact_repository_root_renders_without_windows_verbatim_prefix() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shapes are assembled from parts.
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\tmp\ripr-audit-scratch");
    let root = Path::new(&verbatim);
    let windows = display_root_for_host(root, true);
    assert_eq!(windows, format!("{drive}/tmp/ripr-audit-scratch"));
    assert!(!windows.contains("/?/"), "{windows}");
    assert!(!windows.contains('\\'), "{windows}");
    let unix = display_root_for_host(root, false);
    assert_eq!(unix, verbatim);
    // A plain spelling is already portable and passes through unchanged
    // apart from separator stabilization.
    let plain = format!(r"{drive}\tmp\ripr-audit-scratch");
    assert_eq!(
        display_root_for_host(Path::new(&plain), true),
        format!("{drive}/tmp/ripr-audit-scratch")
    );
}

/// (#2823 test 6, removal-experiment oracle) Reintroducing the absolute
/// root into the canonical string — the v1 algorithm, rebuilt here in the
/// test — fails the two-root portability property. This proves the
/// portability test discriminates: it would catch a regression that
/// re-binds the identity to the concrete checkout.
#[test]
fn repo_exposure_root_bound_identity_is_not_portable_across_checkout_roots() -> Result<(), String> {
    let root_a = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root_a)?;
        let root_b = clone_git_root(&root_a)?;
        let result = (|| -> Result<(), String> {
            let v1_identity = |root: &Path| -> Result<String, String> {
                let canonical_root = canonical_root(root)?;
                // The v1 algorithm hashed absolute-path manifest/lockfile
                // identities as well; reproduce it faithfully.
                let (manifest_identity, lockfile_identity) =
                    crate::analysis::seam_cache::workspace_named_file_identities(&canonical_root);
                let input_canonical = format!(
                    "root={};base={:?};mode={};format=repo-exposure-json;manifest={:?};lockfile={:?};analyzer={}",
                    display_root(&canonical_root),
                    None::<String>,
                    "draft",
                    manifest_identity,
                    lockfile_identity,
                    env!("CARGO_PKG_VERSION"),
                );
                Ok(format!(
                    "input:{}",
                    crate::config::config_fingerprint(&input_canonical)
                ))
            };
            let identity_a = v1_identity(&root_a)?;
            let identity_b = v1_identity(&root_b)?;
            if identity_a == identity_b {
                return Err(
                    "the root-bound v1 algorithm must NOT be portable across checkout roots; \
                         if it is, the portability test does not discriminate"
                        .to_string(),
                );
            }
            // And the v2 identity must disagree with the v1 shape: the
            // version prefix is a real algorithm boundary, not a relabel.
            let config = crate::config::RiprConfig::default();
            let (context_a, _) = artifact_metadata(&root_a, "draft", None, &config)?;
            if context_a.input_identity == identity_a {
                return Err("v2 must not reproduce the v1 digest for the same checkout".to_string());
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_b).map_err(|error| format!("remove clone root: {error}"));
        result?;
        cleanup?;
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// (#2823 test 7) A previous-version input identity — the v1, v2, and v3
/// `input:<digest>` shape, or any non-`input:v4:` value — never validates
/// as current evidence, even when the artifact is otherwise internally
/// consistent; nor does a current-version identity whose digest is not
/// exactly `fnv1a64:<16 lowercase hex>`.
#[test]
fn repo_exposure_validation_rejects_unsupported_input_identity_version() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let head = document["artifact"]["repository"]["head"]
            .as_str()
            .ok_or_else(|| "fixture document omitted repository head".to_string())?
            .to_string();
        let legacy_identities = [
            "input:fnv1a64:0123456789abcdef",
            "input:legacy-unversioned",
            "input:v1:fnv1a64:0123456789abcdef",
            "input:v2:fnv1a64:0123456789abcdef",
            "input:v3:fnv1a64:0123456789abcdef",
        ];
        for legacy in legacy_identities {
            let legacy_snapshot = repo_exposure_snapshot_identity(legacy, &head);
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["analysis"]["input_identity"] = json!(legacy);
                document["artifact"]["snapshot_identity"] = json!(legacy_snapshot.as_str());
            })?;
            match mutated {
                Err(error) if error.contains("unsupported input identity version") => {}
                Err(error) => {
                    return Err(format!(
                        "legacy identity {legacy}: unexpected rejection reason (must name the unsupported input identity version): {error}"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "legacy identity {legacy} must never validate as current evidence"
                    ));
                }
            }
        }

        // Shape gate: the current version prefix with anything but
        // exactly `fnv1a64:<16 lowercase hex>` is malformed, not merely
        // an unknown version, and gets its own bounded reason.
        let malformed_identities = [
            "input:v4:garbage",
            "input:v4:fnv1a64:",
            "input:v4:fnv1a64:0123456789abcde",
            "input:v4:fnv1a64:0123456789abcdef0",
            "input:v4:fnv1a64:0123456789ABCDEF",
        ];
        for malformed in malformed_identities {
            let malformed_snapshot = repo_exposure_snapshot_identity(malformed, &head);
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["analysis"]["input_identity"] = json!(malformed);
                document["artifact"]["snapshot_identity"] = json!(malformed_snapshot.as_str());
            })?;
            match mutated {
                Err(error) if error.contains("malformed input identity digest") => {}
                Err(error) => {
                    return Err(format!(
                        "malformed identity {malformed}: unexpected rejection reason (must name the malformed input identity digest): {error}"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "malformed identity {malformed} must never validate as current evidence"
                    ));
                }
            }
        }

        // Positive control: the canonical producer shape validates, and a
        // well-formed foreign digest reaches the later checks (here: the
        // snapshot mismatch), proving the shape gate does not reject
        // well-formed identities.
        let well_formed = "input:v4:fnv1a64:fedcba9876543210";
        let mutated = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["analysis"]["input_identity"] = json!(well_formed);
        })?;
        match mutated {
            Err(error) if error.contains("snapshot identity does not match") => {}
            Err(error) => {
                return Err(format!(
                    "well-formed identity: unexpected rejection reason (must pass the version and shape gates): {error}"
                ));
            }
            Ok(_) => {
                return Err(
                    "well-formed identity with a stale snapshot must be rejected by the snapshot check, not accepted"
                        .to_string(),
                );
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// #9500 (c): a self-consistent envelope (content commitment recomputed)
/// whose `producer.version` is not this executable's used to pass
/// validation. It must be refused, while the genuine producer version
/// still validates (positive control).
#[test]
fn repo_exposure_validation_rejects_forged_producer_version() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        let genuine = validate_mutated_identity(&root, &document, |document| {
            document["artifact"]["producer"]["version"] = json!(env!("CARGO_PKG_VERSION"));
        })?;
        if let Err(error) = genuine {
            return Err(format!("genuine producer version must validate: {error}"));
        }
        for forged in ["0.10.9", "99.0.0", "0.11.0-forged"] {
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["producer"]["version"] = json!(forged);
            })?;
            match mutated {
                Err(error)
                    if error.contains(&format!("produced by RIPR {forged}"))
                        && error.contains(env!("CARGO_PKG_VERSION")) =>
                {
                    assert_producer_substitution_diagnostic(
                        &error,
                        &format!("ripr {forged}"),
                        crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
                    )?;
                }
                Err(error) => {
                    return Err(format!("forged {forged}: unexpected rejection: {error}"));
                }
                Ok(_) => {
                    return Err(format!("forged producer version {forged} was accepted"));
                }
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// #9665: rewriting `producer.tool` is refused by the producer-identity
/// gate whether or not the version is also forged, and that gate runs
/// before the version-equality gate. A genuine version under a foreign
/// tool is therefore not accepted, and a forged version under a foreign
/// tool reports the identity refusal rather than the version refusal.
#[test]
fn repo_exposure_validation_rejects_rewritten_producer_tool() -> Result<(), String> {
    let root = temporary_git_root()?;
    let result = (|| -> Result<(), String> {
        commit_fixture_file(&root)?;
        let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
        let document: Value = serde_json::from_str(&placeholder_raw)
            .map_err(|error| format!("parse placeholder document: {error}"))?;
        for version in [env!("CARGO_PKG_VERSION"), "0.10.9"] {
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["producer"]["tool"] = json!("not-ripr");
                document["artifact"]["producer"]["version"] = json!(version);
            })?;
            match mutated {
                Err(error) if error.contains("invalid or unknown producer identity") => {}
                Err(error) => {
                    return Err(format!(
                        "foreign tool with version {version}: unexpected rejection: {error}"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "foreign producer tool with version {version} was accepted"
                    ));
                }
            }
        }
        Ok(())
    })();
    let cleanup =
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
    result?;
    cleanup?;
    Ok(())
}

/// A producer-rendered repo-exposure snapshot with no seams at the fixture
/// repository's current head: whole-repository, or scoped to `seam_file`.
fn rendered_snapshot(
    root: &Path,
    seam_file: Option<&str>,
    limit_info: Option<&crate::analysis::SeamLimitInfo>,
) -> Result<String, String> {
    let context = RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        "draft".to_string(),
        None,
        &crate::config::RiprConfig::default(),
    )?
    .with_seam_file_scope(seam_file.map(Path::new));
    crate::output::repo_exposure::render_repo_exposure_json_with_context(
        &[],
        limit_info,
        None,
        None,
        None,
        &[],
        crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
        &context,
    )
}

/// #23777: the snapshot a repair attempt writes for one production file says
/// `"scope": "seam_file"` and names the file; the whole-repository snapshot
/// keeps `"scope": "repo"` and gains no member. Verify accepts a pair in one
/// scope and refuses a whole snapshot against a seam-file one, two different
/// files, a seam-file snapshot the limit cut, and a seam-file snapshot that
/// names no file.
#[test]
fn seam_file_snapshots_verify_only_against_the_same_scope() -> Result<(), String> {
    with_temporary_git_root(|root| {
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n")
            .map_err(|error| format!("write Cargo.toml: {error}"))?;
        run_git(root, &["add", "Cargo.toml"])?;
        commit_empty(root, "before")?;
        let whole_before = rendered_snapshot(root, None, None)?;
        let scoped_before = rendered_snapshot(root, Some("src/pricing.rs"), None)?;
        let cut = crate::analysis::SeamLimitInfo {
            analyzed: 1,
            total: 2,
            source: crate::analysis::SeamLimitSource::Default,
        };
        let cut_scoped = rendered_snapshot(root, Some("src/pricing.rs"), Some(&cut))?;
        commit_empty(root, "after")?;
        let whole_after = rendered_snapshot(root, None, None)?;
        let scoped_after = rendered_snapshot(root, Some("src/pricing.rs"), None)?;
        let other_after = rendered_snapshot(root, Some("src/checkout.rs"), None)?;

        // The bytes: a whole snapshot has no scope member beyond `repo`.
        if !whole_before.contains("\n  \"scope\": \"repo\",\n")
            || whole_before.contains("scope_file")
            || whole_before.contains("seam_file")
        {
            return Err(format!("whole snapshot scope changed: {whole_before}"));
        }
        if !scoped_before
            .contains("\n  \"scope\": \"seam_file\",\n  \"scope_file\": \"src/pricing.rs\",\n")
        {
            return Err(format!("scoped snapshot scope missing: {scoped_before}"));
        }

        let validate = |raw: &str, label: &str| validate_repo_exposure_artifact(root, raw, label);
        let whole_b = validate(&whole_before, "before")?;
        let whole_a = validate(&whole_after, "after")?;
        let scoped_b = validate(&scoped_before, "before")?;
        let scoped_a = validate(&scoped_after, "after")?;
        let other_a = validate(&other_after, "after")?;
        assert_eq!(whole_b.scope, SnapshotScope::Repo);
        assert_eq!(
            scoped_b.scope,
            SnapshotScope::SeamFile("src/pricing.rs".to_string())
        );

        // Positive controls: each scope compares with itself.
        validate_comparable_pair(&whole_b, &whole_a).map_err(|error| error.to_string())?;
        validate_comparable_pair(&scoped_b, &scoped_a).map_err(|error| error.to_string())?;

        // Mixed pairs, in both orders, and two different files.
        for (before, after, what) in [
            (&whole_b, &scoped_a, "repo before, seam_file after"),
            (&scoped_b, &whole_a, "seam_file before, repo after"),
            (&scoped_b, &other_a, "two different files"),
        ] {
            let Err(error) = validate_comparable_pair(before, after) else {
                return Err(format!("{what}: the pair must be refused"));
            };
            if !matches!(error, ComparablePairError::ScopeMismatch { .. }) {
                return Err(format!("{what}: wrong refusal class: {error:?}"));
            }
            let message = error.to_string();
            if !message.contains("cover different scopes")
                || !message.contains("`ripr repair` lists each gap's start command")
            {
                return Err(format!(
                    "{what}: refusal must name the next step: {message}"
                ));
            }
        }

        // A seam-file snapshot the limit cut is still refused as seam-limited.
        let Err(error) = validate(&cut_scoped, "before") else {
            return Err("a cut seam-file snapshot must be refused".to_string());
        };
        if !error.contains("seam-limited") || !error.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT") {
            return Err(format!("cut refusal must name the budget: {error}"));
        }

        // A seam-file snapshot lists only its own file's seams: one carrying
        // a seam of another file is refused. Control: the same seam in the
        // declared file is not refused for its file.
        let with_seam_in = |file: &str| -> Result<String, String> {
            let mut document: serde_json::Value =
                serde_json::from_str(&scoped_before).map_err(|error| error.to_string())?;
            document["seams"] = serde_json::json!([{
                "seam_id": "seam-a",
                "kind": "predicate_boundary",
                "file": file,
                "line": 1,
                "grip_class": "weakly_gripped"
            }]);
            serde_json::to_string(&document).map_err(|error| error.to_string())
        };
        match validate(&with_seam_in("src/checkout.rs")?, "before") {
            Err(error) if error.contains("lists a seam of another file") => {}
            other => {
                return Err(format!(
                    "a seam of another file must be refused for its file: {other:?}"
                ));
            }
        }
        if let Err(error) = validate(&with_seam_in("src/pricing.rs")?, "before")
            && error.contains("another file")
        {
            return Err(format!(
                "a seam of the declared file is not another file's: {error}"
            ));
        }

        // Unsupported scope spellings keep the unsupported-scope refusal.
        let unnamed = scoped_before.replace("  \"scope_file\": \"src/pricing.rs\",\n", "");
        let unknown = whole_before.replace("\"scope\": \"repo\"", "\"scope\": \"crate\"");
        let named_repo = whole_before.replace(
            "  \"scope\": \"repo\",\n",
            "  \"scope\": \"repo\",\n  \"scope_file\": \"src/pricing.rs\",\n",
        );
        for (raw, what) in [
            (&unnamed, "seam_file without a file"),
            (&unknown, "unknown scope"),
            (&named_repo, "repo naming a file"),
        ] {
            match validate(raw, "before") {
                Err(error) if error.contains("unsupported scope") => {}
                other => {
                    return Err(format!(
                        "{what}: expected the unsupported-scope refusal: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    })
}

/// #23777: a seam-file document from another producer is still recognised as
/// a repo-exposure document, so it gets the producer diagnosis instead of a
/// serde field error. Control: another scope spelling is not that format.
#[test]
fn producer_stamp_mismatch_recognises_a_seam_file_document() {
    let unversioned = serde_json::json!({
        "schema_version": "0.5",
        "scope": "seam_file",
        "scope_file": "src/a.rs",
        "seams": []
    });
    assert!(super::producer_stamp_mismatch(&unversioned).is_some());
    let mut other = unversioned;
    other["scope"] = serde_json::Value::String("directory".to_string());
    assert!(super::producer_stamp_mismatch(&other).is_none());
}
