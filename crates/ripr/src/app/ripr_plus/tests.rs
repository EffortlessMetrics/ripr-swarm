#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
// cfg(test) only: drive argv through the CLI adapter (tracked in #5193).
use crate::cli::commands::ripr_plus_command::parse_options;

fn matching_markdown(json: &str) -> Result<String, String> {
    let value: Value =
        serde_json::from_str(json).map_err(|err| format!("seed receipt is not JSON: {err}"))?;
    Ok(ripr_plus_receipt_markdown(&value))
}

#[test]
fn parse_rejects_both_inputs() -> Result<(), String> {
    match parse_options(&[
        "--gap-ledger".to_string(),
        "ledger.json".to_string(),
        "--repo-exposure-summary".to_string(),
        "summary.json".to_string(),
    ]) {
        Err(msg) if msg.contains("not both") => Ok(()),
        other => Err(format!("expected `not both` error, got {other:?}")),
    }
}

#[test]
fn parse_requires_an_input() -> Result<(), String> {
    match parse_options(&[]) {
        Err(msg) if msg.contains("requires either") => Ok(()),
        other => Err(format!("expected `requires either` error, got {other:?}")),
    }
}

#[test]
fn parse_accepts_repo_exposure_summary() -> Result<(), String> {
    let options = parse_options(&[
        "--repo-exposure-summary".to_string(),
        "summary.json".to_string(),
    ])?;
    assert_eq!(
        options.repo_exposure_summary,
        Some(PathBuf::from("summary.json"))
    );
    assert!(options.gap_ledger.is_none());
    Ok(())
}

#[test]
fn parse_rejects_empty_gap_ledger() -> Result<(), String> {
    match parse_options(&["--gap-ledger".to_string(), "   ".to_string()]) {
        Err(msg) if msg.contains("non-empty path") => Ok(()),
        other => Err(format!("expected `non-empty path` error, got {other:?}")),
    }
}

/// #14317: the remedy for a malformed ledger names the command that
/// writes one; `ripr gap-ledger` is not a command.
#[test]
fn malformed_gap_ledger_remedy_names_the_real_producer() -> Result<(), String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-plus-malformed-ledger-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let ledger = dir.join("ledger.json");
    fs::write(&ledger, "not json {").map_err(|err| format!("write ledger: {err}"))?;
    let Err(err) = render_gap_ledger_repo_badge_json(&ledger) else {
        return Err("a malformed ledger must be refused".to_string());
    };
    fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))?;
    assert!(
        err.contains("`ripr reports gap-ledger`") && !err.contains("`ripr gap-ledger`"),
        "{err}"
    );
    Ok(())
}

#[test]
fn parse_rejects_unknown_arg() -> Result<(), String> {
    match parse_options(&["--bogus".to_string()]) {
        Err(msg) if msg.contains("--bogus") => Ok(()),
        other => Err(format!("expected unknown-arg error, got {other:?}")),
    }
}

#[test]
fn receipt_from_repo_exposure_summary_extracts_counts() -> Result<(), String> {
    let summary = json!({
        "format": "repo-exposure-summary-json",
        "basis": "canonical_actionable_gap",
        "metrics": {
            "unsuppressed_exposure_gaps": 3,
            "suppressed_exposure_gaps": 1,
            "raw_seams": 9,
            "headline_eligible_seams": 7
        },
        "reason_breakdown": {
            "actionability": { "missing_discriminator": 2, "no_static_path": 1 }
        },
        "top_files": [
            {
                "file": "src/pricing.rs",
                "unsuppressed_exposure_gaps": 2,
                "canonical_gap_records": 2,
                "headline_eligible_seams": 4,
                "raw_seams": 5
            }
        ],
        "limits": { "max_top_files": 25 }
    });
    let receipt = ripr_plus_receipt_from_repo_exposure_summary_json_with_source(
        &summary.to_string(),
        "deadbeef",
        "ripr check --root .",
        "ripr plus --repo-exposure-summary summary.json",
        Some(Path::new("summary.json")),
    )?;
    assert_eq!(receipt["status"], "warn");
    assert_eq!(receipt["basis"], "canonical_actionable_gap");
    assert_eq!(receipt["unresolved"], 3);
    assert_eq!(receipt["suppressed"], 1);
    assert_eq!(receipt["source_format"], "repo-exposure-summary-json");
    assert_eq!(receipt["source_artifact"], "summary.json");
    assert_eq!(receipt["reason_counts"]["missing_discriminator"], 2);
    assert_eq!(receipt["top_files"][0]["file"], "src/pricing.rs");
    Ok(())
}

/// The indeterminate receipt must disclose that no producer exists for its
/// missing evidence, not imply the reader skipped a step (#7375).
#[test]
fn indeterminate_warning_names_no_producer_instead_of_a_dead_end() -> Result<(), String> {
    let receipt = qualify_legacy_receipt(json!({ "status": "warn" }))?;
    assert_eq!(receipt["status"], "indeterminate");
    let warnings = receipt["warnings"].as_array().ok_or("warnings array")?;
    let warning = warnings
        .iter()
        .filter_map(Value::as_str)
        .find(|text| text.contains("do not establish complete RIPR+ zero"))
        .ok_or("missing the incomplete-evidence warning")?;
    assert!(
        warning.contains("no ripr command produces those inputs yet"),
        "{warning}"
    );
    assert!(warning.contains("#7222"), "{warning}");
    assert!(!warning.contains("by design"), "{warning}");
    // The help text carries the same disclosure (pinned so a revert fails).
    assert!(
        PLUS_HELP.contains("No ripr command produces the missing inputs yet"),
        "{PLUS_HELP}"
    );
    assert!(!PLUS_HELP.contains("by design"), "{PLUS_HELP}");
    assert!(
        !warning.contains("inspect the source evidence"),
        "{warning}"
    );
    // Every named cause is still listed machine-readably.
    assert_eq!(
        receipt["incomplete_evidence"],
        json!([
            "complete_test_efficiency_measurement",
            "current_candidate_binding",
            "blocked_and_unsupported_scope_disposition"
        ])
    );
    Ok(())
}

#[test]
fn receipt_from_repo_exposure_summary_rejects_wrong_basis() -> Result<(), String> {
    let summary = json!({
        "format": "repo-exposure-summary-json",
        "basis": "seam_native",
        "metrics": { "unsuppressed_exposure_gaps": 0 },
        "top_files": []
    });
    match ripr_plus_receipt_from_repo_exposure_summary_json_with_source(
        &summary.to_string(),
        "deadbeef",
        "ripr check --root .",
        "src",
        None,
    ) {
        Err(msg) if msg.contains("canonical_actionable_gap basis") => Ok(()),
        other => Err(format!("expected basis error, got {other:?}")),
    }
}

#[test]
fn receipt_from_badge_composes_unresolved_and_suppressed() -> Result<(), String> {
    let badge = BadgeNativeAuditSnapshot {
        label: "ripr".to_string(),
        kind: "ripr".to_string(),
        scope: "repo".to_string(),
        basis: "gap_decision_ledger".to_string(),
        message: "2".to_string(),
        status: "warn".to_string(),
        color: "yellow".to_string(),
        counts: [
            ("unsuppressed_exposure_gaps".to_string(), 2),
            ("suppressed_exposure_gaps".to_string(), 1),
            ("suppressed_test_efficiency_findings".to_string(), 1),
            ("analyzed_seams".to_string(), 4),
        ]
        .into_iter()
        .collect(),
        reason_counts: BTreeMap::new(),
        warnings: Vec::new(),
    };
    let receipt = ripr_plus_receipt_from_badge(
        &badge,
        "deadbeef",
        "ripr check --root .",
        Some(Path::new("ledger.json")),
    )?;
    assert_eq!(receipt["unresolved"], 2);
    assert_eq!(receipt["suppressed"], 2);
    assert_eq!(receipt["raw_inventory"]["raw_seams"], 4);
    assert_eq!(receipt["basis"], "gap_decision_ledger");
    assert_eq!(receipt["top_files"].as_array().map(Vec::len), Some(0));
    assert!(
        receipt["source_command"]
            .as_str()
            .map(|s| s.contains("--gap-ledger"))
            .unwrap_or(false)
    );
    Ok(())
}

#[test]
fn receipt_from_badge_rejects_seam_native_basis() -> Result<(), String> {
    let badge = BadgeNativeAuditSnapshot {
        label: "ripr".to_string(),
        kind: "ripr".to_string(),
        scope: "repo".to_string(),
        basis: "seam_native".to_string(),
        message: "0".to_string(),
        status: "pass".to_string(),
        color: "brightgreen".to_string(),
        counts: BTreeMap::new(),
        reason_counts: BTreeMap::new(),
        warnings: Vec::new(),
    };
    match ripr_plus_receipt_from_badge(&badge, "deadbeef", "ripr check --root .", None) {
        Err(msg) if msg.contains("canonical actionable or gap decision ledger basis") => Ok(()),
        other => Err(format!("expected basis error, got {other:?}")),
    }
}

/// #4727: a named `--gap-ledger` that cannot be read must not exit 0.
/// The indeterminate receipt is still written for CI, and the error is
/// returned so the process exits 2.
#[test]
fn unreadable_gap_ledger_writes_indeterminate_receipt_and_fails() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-unreadable-ledger-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&repo).map_err(|err| format!("mkdir {}: {err}", repo.display()))?;
    let options = RiprPlusOptions {
        repo_exposure_summary: None,
        gap_ledger: Some(repo.join("nope.json")),
        check: false,
        root: None,
    };
    let result = compose_and_write_receipt(&repo, &options, "deadbeef");
    let written = fs::read_to_string(repo.join(RIPR_PLUS_JSON));
    let _ = fs::remove_dir_all(&repo);
    match result {
        Err(msg) if msg.contains("failed to read gap ledger") => {}
        other => return Err(format!("expected read failure, got {other:?}")),
    }
    let receipt: Value = serde_json::from_str(
        &written.map_err(|err| format!("indeterminate receipt was not written: {err}"))?,
    )
    .map_err(|err| format!("receipt is not JSON: {err}"))?;
    assert_eq!(receipt["status"], "indeterminate");
    assert_eq!(receipt["machine_readable_cause"], "evaluation_error");
    Ok(())
}

/// A readable file that is not a gap ledger must fail with the exit code,
/// the written receipt, and a message naming the file and the fix agreeing.
#[test]
fn unrecognized_gap_ledger_fails_and_receipt_is_indeterminate() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-foreign-ledger-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&repo).map_err(|err| format!("mkdir {}: {err}", repo.display()))?;
    let ledger = repo.join("foreign.json");
    fs::write(&ledger, r#"{"foo":1}"#).map_err(|err| format!("write ledger: {err}"))?;
    let options = RiprPlusOptions {
        repo_exposure_summary: None,
        gap_ledger: Some(ledger),
        check: false,
        root: None,
    };
    let result = compose_and_write_receipt(&repo, &options, "deadbeef");
    let written = fs::read_to_string(repo.join(RIPR_PLUS_JSON));
    let _ = fs::remove_dir_all(&repo);
    match result {
        Err(msg) if msg.contains("foreign.json") && msg.contains("not a gap decision ledger") => {}
        other => return Err(format!("expected unrecognized-ledger error, got {other:?}")),
    }
    let receipt: Value =
        serde_json::from_str(&written.map_err(|err| format!("receipt was not written: {err}"))?)
            .map_err(|err| format!("receipt is not JSON: {err}"))?;
    assert_eq!(receipt["status"], "indeterminate");
    assert_ne!(receipt["zero_unresolved_established"], true);
    Ok(())
}

/// A failed run must not cost the last real receipt: it is set aside, and
/// the canonical path still says the run was indeterminate.
#[test]
fn failed_run_keeps_the_previous_real_receipt_beside_the_indeterminate_one() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-keep-last-good-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    fs::write(repo.join(RIPR_PLUS_JSON), r#"{"status":"pass"}"#)
        .map_err(|err| format!("seed json: {err}"))?;
    let matching_md = matching_markdown(r#"{"status":"pass"}"#)?;
    fs::write(repo.join(RIPR_PLUS_MD), &matching_md).map_err(|err| format!("seed md: {err}"))?;
    let ledger = repo.join("foreign.json");
    fs::write(&ledger, r#"{"foo":1}"#).map_err(|err| format!("write ledger: {err}"))?;
    let options = RiprPlusOptions {
        repo_exposure_summary: None,
        gap_ledger: Some(ledger),
        check: false,
        root: None,
    };

    let first = compose_and_write_receipt(&repo, &options, "deadbeef");
    let canonical = fs::read_to_string(repo.join(RIPR_PLUS_JSON));
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let kept_md = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_MD));
    // A second failure must not replace the kept pass with the indeterminate one.
    let second = compose_and_write_receipt(&repo, &options, "deadbeef");
    let kept_again = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let _ = fs::remove_dir_all(&repo);

    let message = match first {
        Err(message) => message,
        Ok(()) => return Err("a bad ledger must fail".to_string()),
    };
    assert!(message.contains("previous receipt"), "{message}");
    assert!(message.contains("ripr-plus.last-good.json"), "{message}");
    assert!(message.contains("ripr-plus.last-good.md"), "{message}");
    assert!(
        message.contains("may be stale for the current HEAD"),
        "{message}"
    );
    let canonical: Value = serde_json::from_str(&canonical.map_err(|err| err.to_string())?)
        .map_err(|err| format!("canonical receipt is not JSON: {err}"))?;
    assert_eq!(canonical["status"], "indeterminate");
    assert_eq!(
        kept_json.map_err(|err| err.to_string())?,
        r#"{"status":"pass"}"#
    );
    assert_eq!(kept_md.map_err(|err| err.to_string())?, matching_md);
    assert!(second.is_err());
    assert_eq!(
        kept_again.map_err(|err| err.to_string())?,
        r#"{"status":"pass"}"#,
        "an error receipt must never become the last good one"
    );
    Ok(())
}

#[test]
fn saved_markdown_is_dropped_when_the_previous_receipt_had_none() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo =
        std::env::temp_dir().join(format!("ripr-plus-stale-md-{}-{nanos}", std::process::id()));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    fs::write(repo.join(RIPR_PLUS_JSON), r#"{"status":"pass"}"#)
        .map_err(|err| format!("seed json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_LAST_GOOD_MD), "older run")
        .map_err(|err| format!("seed stale md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let stale_md = repo.join(RIPR_PLUS_LAST_GOOD_MD).exists();
    let json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(
        !kept.contains("ripr-plus.last-good.md"),
        "a dropped Markdown must not be named as kept: {kept}"
    );
    assert!(
        !stale_md,
        "a saved Markdown from an older run must not outlive its JSON"
    );
    assert_eq!(json.map_err(|err| err.to_string())?, r#"{"status":"pass"}"#);
    Ok(())
}

#[test]
fn saved_markdown_is_kept_when_it_matches_the_json() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-matching-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let json = r#"{"status":"warn","head":"run-b","unresolved":1}"#;
    let markdown = matching_markdown(json)?;
    fs::write(repo.join(RIPR_PLUS_JSON), json).map_err(|err| format!("seed json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &markdown).map_err(|err| format!("seed md: {err}"))?;
    fs::write(
        repo.join(RIPR_PLUS_LAST_GOOD_MD),
        "leftover from an older keep",
    )
    .map_err(|err| format!("seed leftover md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let kept_md = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_MD));
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.json"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.md"), "{kept}");
    assert_eq!(kept_json.map_err(|err| err.to_string())?, json);
    assert_eq!(kept_md.map_err(|err| err.to_string())?, markdown);
    Ok(())
}

#[test]
fn saved_markdown_is_dropped_when_it_does_not_match_the_json() -> Result<(), String> {
    // #6698: a later run wrote JSON and then failed to write Markdown, so
    // the canonical `.md` still belongs to an earlier run.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-mismatched-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let later = r#"{"status":"warn","head":"run-b","unresolved":3}"#;
    let earlier = r#"{"status":"pass","head":"run-a","unresolved":0}"#;
    let earlier_md = matching_markdown(earlier)?;
    assert_ne!(
        matching_markdown(later)?,
        earlier_md,
        "control: the two runs must render different Markdown"
    );
    fs::write(repo.join(RIPR_PLUS_JSON), later).map_err(|err| format!("seed later json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &earlier_md)
        .map_err(|err| format!("seed earlier md: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_LAST_GOOD_MD), "leftover saved markdown")
        .map_err(|err| format!("seed leftover md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let saved_md = repo.join(RIPR_PLUS_LAST_GOOD_MD).exists();
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(
        !kept.contains("ripr-plus.last-good.md"),
        "mismatched Markdown must not be named as kept: {kept}"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, later);
    assert!(
        !saved_md,
        "last-good.md from another run must not sit beside last-good.json"
    );
    Ok(())
}

#[test]
fn partial_preservation_is_reported_as_partial() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-partial-keep-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    fs::write(repo.join(RIPR_PLUS_JSON), r#"{"status":"pass"}"#)
        .map_err(|err| format!("seed json: {err}"))?;
    let matching_md = matching_markdown(r#"{"status":"pass"}"#)?;
    fs::write(repo.join(RIPR_PLUS_MD), &matching_md).map_err(|err| format!("seed md: {err}"))?;
    // A directory where the saved Markdown belongs makes only that copy fail.
    fs::create_dir_all(repo.join(RIPR_PLUS_LAST_GOOD_MD))
        .map_err(|err| format!("block saved md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let md_still_blocked = repo.join(RIPR_PLUS_LAST_GOOD_MD).is_dir();
    let _ = fs::remove_dir_all(&repo);
    assert!(md_still_blocked, "{kept}");
    assert!(kept.contains("only partly kept"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.md"), "{kept}");
    assert!(!kept.contains("ripr-plus.last-good.json:"), "{kept}");
    // The surviving copy is named, with the same authority limit.
    assert!(
        kept.contains("Kept: target/ripr/reports/ripr-plus.last-good.json."),
        "{kept}"
    );
    assert!(kept.contains("may be stale for the current HEAD"), "{kept}");
    assert_eq!(json.map_err(|err| err.to_string())?, r#"{"status":"pass"}"#);
    Ok(())
}

#[test]
fn no_surviving_copy_is_reported_as_not_kept() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-none-kept-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    fs::write(repo.join(RIPR_PLUS_JSON), r#"{"status":"pass"}"#)
        .map_err(|err| format!("seed json: {err}"))?;
    let matching_md = matching_markdown(r#"{"status":"pass"}"#)?;
    fs::write(repo.join(RIPR_PLUS_MD), &matching_md).map_err(|err| format!("seed md: {err}"))?;
    // Directories where both saved copies belong make both copies fail.
    for blocked in [RIPR_PLUS_LAST_GOOD_JSON, RIPR_PLUS_LAST_GOOD_MD] {
        fs::create_dir_all(repo.join(blocked)).map_err(|err| format!("block {blocked}: {err}"))?;
    }
    let kept = keep_last_good_receipt(&repo);
    let json_still_blocked = repo.join(RIPR_PLUS_LAST_GOOD_JSON).is_dir();
    let md_still_blocked = repo.join(RIPR_PLUS_LAST_GOOD_MD).is_dir();
    let _ = fs::remove_dir_all(&repo);
    // Neither copy was written over its blocked destination (#6714).
    assert!(json_still_blocked && md_still_blocked, "{kept}");
    assert!(kept.contains("could not be kept"), "{kept}");
    assert!(!kept.contains("partly kept"), "{kept}");
    assert!(!kept.contains("Kept:"), "{kept}");
    assert!(!kept.contains("A kept copy"), "{kept}");
    assert!(kept.contains("is not current evidence"), "{kept}");
    Ok(())
}

#[test]
fn markdown_is_not_kept_when_the_json_copy_fails() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-json-copy-fails-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let previous = r#"{"status":"pass","head":"run-a"}"#;
    let later = r#"{"status":"warn","head":"run-b","unresolved":1}"#;
    let previous_md = matching_markdown(previous)?;
    let later_md = matching_markdown(later)?;
    fs::write(repo.join(RIPR_PLUS_JSON), later).map_err(|err| format!("seed json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &later_md).map_err(|err| format!("seed md: {err}"))?;
    let last_good_json = repo.join(RIPR_PLUS_LAST_GOOD_JSON);
    fs::write(&last_good_json, previous).map_err(|err| format!("seed last-good json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_LAST_GOOD_MD), &previous_md)
        .map_err(|err| format!("seed last-good md: {err}"))?;
    let writable = fs::metadata(&last_good_json)
        .map_err(|err| format!("metadata: {err}"))?
        .permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&last_good_json, read_only)
        .map_err(|err| format!("chmod last-good json: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(&last_good_json);
    let kept_md = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_MD));
    let _ = fs::set_permissions(&last_good_json, writable);
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("could not be kept"), "{kept}");
    assert!(
        !kept.contains("ripr-plus.last-good.md"),
        "Markdown must not be named as kept when JSON was not saved: {kept}"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, previous);
    assert_eq!(
        kept_md.map_err(|err| err.to_string())?,
        previous_md,
        "a failed JSON copy must leave the previous matching last-good pair intact"
    );
    Ok(())
}

#[test]
fn json_is_kept_when_canonical_markdown_cannot_be_read() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-unreadable-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let json = r#"{"status":"warn","head":"run-b"}"#;
    fs::write(repo.join(RIPR_PLUS_JSON), json).map_err(|err| format!("seed json: {err}"))?;
    fs::create_dir_all(repo.join(RIPR_PLUS_MD))
        .map_err(|err| format!("block canonical md: {err}"))?;
    fs::write(
        repo.join(RIPR_PLUS_LAST_GOOD_MD),
        "leftover from another run",
    )
    .map_err(|err| format!("seed leftover md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let leftover_md = repo.join(RIPR_PLUS_LAST_GOOD_MD).exists();
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("only partly kept"), "{kept}");
    assert!(kept.contains("failed to read"), "{kept}");
    assert!(
        !kept.contains("ripr-plus.last-good.md"),
        "unreadable canonical Markdown must not be named as kept: {kept}"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, json);
    assert!(
        !leftover_md,
        "leftover last-good Markdown must be dropped after JSON is saved"
    );
    Ok(())
}

#[test]
fn matching_read_only_last_good_markdown_is_left_in_place() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-readonly-matching-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let json = r#"{"status":"pass","head":"run-a"}"#;
    let markdown = matching_markdown(json)?;
    fs::write(repo.join(RIPR_PLUS_JSON), json).map_err(|err| format!("seed json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &markdown).map_err(|err| format!("seed md: {err}"))?;
    let last_good_md = repo.join(RIPR_PLUS_LAST_GOOD_MD);
    fs::write(&last_good_md, &markdown).map_err(|err| format!("seed last-good md: {err}"))?;
    let writable = fs::metadata(&last_good_md)
        .map_err(|err| format!("metadata: {err}"))?
        .permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&last_good_md, read_only)
        .map_err(|err| format!("chmod last-good md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let kept_md = fs::read_to_string(&last_good_md);
    let still_read_only = fs::metadata(&last_good_md)
        .map(|metadata| metadata.permissions().readonly())
        .map_err(|err| format!("stat last-good md: {err}"));
    let _ = fs::set_permissions(&last_good_md, writable);
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.json"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.md"), "{kept}");
    assert_eq!(kept_json.map_err(|err| err.to_string())?, json);
    assert_eq!(kept_md.map_err(|err| err.to_string())?, markdown);
    assert!(
        still_read_only?,
        "matching last-good Markdown must not be unlinked and rewritten"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn matching_symlink_last_good_markdown_is_replaced_with_a_regular_file() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-symlink-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let json = r#"{"status":"pass","head":"run-a"}"#;
    let markdown = matching_markdown(json)?;
    fs::write(repo.join(RIPR_PLUS_JSON), json).map_err(|err| format!("seed json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &markdown).map_err(|err| format!("seed md: {err}"))?;
    let target = reports.join("outside.md");
    fs::write(&target, &markdown).map_err(|err| format!("seed symlink target: {err}"))?;
    std::os::unix::fs::symlink(&target, repo.join(RIPR_PLUS_LAST_GOOD_MD))
        .map_err(|err| format!("symlink last-good md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let last_good_md = repo.join(RIPR_PLUS_LAST_GOOD_MD);
    let metadata =
        fs::symlink_metadata(&last_good_md).map_err(|err| format!("stat last-good md: {err}"))?;
    let kept_md = fs::read_to_string(&last_good_md);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(kept.contains("ripr-plus.last-good.md"), "{kept}");
    assert!(
        metadata.file_type().is_file() && !metadata.file_type().is_symlink(),
        "a matching symlink must be replaced with a regular last-good Markdown file"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, json);
    assert_eq!(kept_md.map_err(|err| err.to_string())?, markdown);
    Ok(())
}

/// A leftover last-good Markdown that does not match this JSON is dropped
/// even when the leftover file is read-only. Skip-rewrite is matching-only.
#[test]
fn mismatched_read_only_last_good_markdown_is_dropped() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-readonly-mismatch-md-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    let later = r#"{"status":"warn","head":"run-b","unresolved":3}"#;
    let earlier = r#"{"status":"pass","head":"run-a","unresolved":0}"#;
    let earlier_md = matching_markdown(earlier)?;
    assert_ne!(
        matching_markdown(later)?,
        earlier_md,
        "control: the two runs must render different Markdown"
    );
    fs::write(repo.join(RIPR_PLUS_JSON), later).map_err(|err| format!("seed later json: {err}"))?;
    fs::write(repo.join(RIPR_PLUS_MD), &earlier_md)
        .map_err(|err| format!("seed earlier md: {err}"))?;
    let last_good_md = repo.join(RIPR_PLUS_LAST_GOOD_MD);
    fs::write(&last_good_md, "leftover from another run")
        .map_err(|err| format!("seed leftover md: {err}"))?;
    let writable = fs::metadata(&last_good_md)
        .map_err(|err| format!("metadata: {err}"))?
        .permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&last_good_md, read_only)
        .map_err(|err| format!("chmod leftover md: {err}"))?;
    let kept = keep_last_good_receipt(&repo);
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let leftover_exists = last_good_md.exists();
    if leftover_exists {
        let _ = fs::set_permissions(&last_good_md, writable);
    }
    let _ = fs::remove_dir_all(&repo);
    assert!(kept.contains("is kept at"), "{kept}");
    assert!(
        !kept.contains("ripr-plus.last-good.md"),
        "mismatched leftover Markdown must not be named as kept: {kept}"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, later);
    assert!(
        !leftover_exists,
        "a read-only leftover from another run must not sit beside last-good.json"
    );
    Ok(())
}

/// A receipt `ripr plus` composed is the last good one, even though every
/// composed receipt is `indeterminate` (#6295).
#[test]
fn composed_receipt_is_kept_when_a_later_run_fails() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-keep-composed-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&repo).map_err(|err| format!("mkdir {}: {err}", repo.display()))?;
    let summary = repo.join("summary.json");
    fs::write(
        &summary,
        json!({
            "schema_version": "0.1",
            "format": "repo-exposure-summary-json",
            "basis": "canonical_actionable_gap",
            "metadata": {"head": "abc", "root": "repo"},
            "metrics": {"unsuppressed_exposure_gaps": 2, "suppressed_exposure_gaps": 0, "raw_seams": 3},
            "reason_breakdown": {},
            "top_files": []
        })
        .to_string(),
    )
    .map_err(|err| format!("write summary: {err}"))?;
    let composed = compose_and_write_receipt(
        &repo,
        &RiprPlusOptions {
            repo_exposure_summary: Some(summary),
            gap_ledger: None,
            check: false,
            root: None,
        },
        "deadbeef",
    );
    let composed_json = fs::read_to_string(repo.join(RIPR_PLUS_JSON));
    let composed_md = fs::read_to_string(repo.join(RIPR_PLUS_MD));
    let failed = compose_and_write_receipt(
        &repo,
        &RiprPlusOptions {
            repo_exposure_summary: None,
            gap_ledger: Some(repo.join("missing.json")),
            check: false,
            root: None,
        },
        "deadbeef",
    );
    let kept_json = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_JSON));
    let kept_md = fs::read_to_string(repo.join(RIPR_PLUS_LAST_GOOD_MD));
    let _ = fs::remove_dir_all(&repo);

    composed?;
    let composed_json = composed_json.map_err(|err| err.to_string())?;
    let receipt: Value = serde_json::from_str(&composed_json)
        .map_err(|err| format!("composed receipt is not JSON: {err}"))?;
    assert_eq!(receipt["status"], "indeterminate");
    assert_eq!(receipt["machine_readable_cause"], COMPOSED_RECEIPT_CAUSE);
    let message = match failed {
        Err(message) => message,
        Ok(()) => return Err("a missing ledger must fail".to_string()),
    };
    assert!(
        message.contains(
            "The previous receipt (status `indeterminate`, cause `quality_evidence_incomplete`) is kept at"
        ),
        "{message}"
    );
    assert_eq!(kept_json.map_err(|err| err.to_string())?, composed_json);
    assert_eq!(
        kept_md.map_err(|err| err.to_string())?,
        composed_md.map_err(|err| err.to_string())?
    );
    Ok(())
}

/// An earlier failed run's error receipt describes no composition, so it
/// never becomes the last good copy.
#[test]
fn error_receipt_from_an_earlier_failure_is_not_kept() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-error-not-kept-{}-{nanos}",
        std::process::id()
    ));
    let reports = repo.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|err| format!("mkdir {}: {err}", reports.display()))?;
    for cause_text in ["failed to read ledger", "the scan timed out after 1000 ms"] {
        let receipt = error_ripr_plus_receipt("deadbeef", cause_text);
        fs::write(repo.join(RIPR_PLUS_JSON), receipt.to_string())
            .map_err(|err| format!("seed json: {err}"))?;
        fs::write(repo.join(RIPR_PLUS_MD), "error receipt")
            .map_err(|err| format!("seed md: {err}"))?;
        let kept = keep_last_good_receipt(&repo);
        assert_eq!(kept, "", "{cause_text}");
        assert!(
            !repo.join(RIPR_PLUS_LAST_GOOD_JSON).exists(),
            "{cause_text}"
        );
        assert!(!repo.join(RIPR_PLUS_LAST_GOOD_MD).exists(), "{cause_text}");
    }
    let _ = fs::remove_dir_all(&repo);
    Ok(())
}

#[test]
fn failed_run_without_a_previous_receipt_keeps_nothing() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-no-previous-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&repo).map_err(|err| format!("mkdir {}: {err}", repo.display()))?;
    let kept = keep_last_good_receipt(&repo);
    let exists = repo.join(RIPR_PLUS_LAST_GOOD_JSON).exists();
    let _ = fs::remove_dir_all(&repo);
    assert_eq!(kept, "");
    assert!(!exists);
    Ok(())
}

#[test]
fn error_receipt_is_indeterminate() -> Result<(), String> {
    let receipt = error_ripr_plus_receipt("unknown", "the scan timed out after 1000 ms");
    assert_eq!(receipt["status"], "indeterminate");
    assert_eq!(receipt["machine_readable_cause"], "evaluation_timeout");
    assert_eq!(receipt["unresolved"], serde_json::Value::Null);
    assert_eq!(receipt["basis"], serde_json::Value::Null);
    assert!(
        receipt["warnings"][0]
            .as_str()
            .unwrap_or_default()
            .contains("timed out")
    );
    Ok(())
}

#[test]
fn markdown_renders_basis_and_top_files() {
    let receipt = json!({
        "status": "warn",
        "basis": "canonical_actionable_gap",
        "source_format": "repo-exposure-summary-json",
        "unresolved": 3,
        "suppressed": 1,
        "head": "deadbeef",
        "reason_counts": { "missing_discriminator": 2 },
        "top_files": [
            {
                "file": "src/pricing.rs",
                "unsuppressed_exposure_gaps": 2,
                "canonical_gap_records": 2,
                "headline_eligible_seams": 4,
                "raw_seams": 5
            }
        ]
    });
    let markdown = ripr_plus_receipt_markdown(&receipt);
    assert!(markdown.contains("# ripr+ Repo Receipt"));
    assert!(markdown.contains("## Basis"));
    assert!(markdown.contains("`warn`"));
    assert!(markdown.contains("## Reason Counts"));
    assert!(markdown.contains("## Top Files"));
    assert!(markdown.contains("src/pricing.rs"));
    assert!(!markdown.contains("## Evaluation Status"));
}

#[test]
fn markdown_renders_indeterminate_evaluation_status() {
    let receipt = error_ripr_plus_receipt("unknown", "evaluation failed");
    let markdown = ripr_plus_receipt_markdown(&receipt);
    assert!(markdown.contains("## Evaluation Status"));
    assert!(markdown.contains("Indeterminate"));
    assert!(markdown.contains("N/A"));
}

#[test]
fn git_head_forwards_its_deadline_to_git() -> Result<(), String> {
    // #4363: a zero deadline is refused before spawn, so the stamp must
    // fall back to `unknown` even where HEAD resolves; dropping the
    // deadline would stamp the real commit.
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    let repo = std::env::temp_dir().join(format!(
        "ripr-plus-git-head-deadline-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&repo).map_err(|err| err.to_string())?;
    let result = (|| {
        fixture_git_ok(&repo, &["init", "--quiet"])?;
        fixture_git_ok(
            &repo,
            &[
                "-c",
                "user.email=ripr@example.invalid",
                "-c",
                "user.name=RIPR Test",
                "commit",
                "--quiet",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "init",
            ],
        )?;
        let bounded = git_head_within(&repo, std::time::Duration::from_mins(1));
        if bounded.len() != 40 {
            return Err(format!("control: expected a commit id, got {bounded}"));
        }
        let refused = git_head_within(&repo, std::time::Duration::ZERO);
        if refused != "unknown" {
            return Err(format!("zero deadline must stamp unknown, got {refused}"));
        }
        Ok(())
    })();
    let _ = remove_fixture_tree(&repo);
    result
}

#[test]
fn regeneration_hint_names_the_selected_root_not_the_current_directory() {
    let command = bound_check_command(Path::new("repo with space"));
    // The quoting is the host's shell rule (single quotes on Unix, double on
    // Windows), so the expectation is built from the same helper.
    let expected = format!(
        "ripr check --root {}",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
            "repo with space"
        ))
    );
    assert_eq!(command, expected);
    let quote = if cfg!(windows) { '"' } else { '\'' };
    assert!(
        command.starts_with(&format!("ripr check --root {quote}"))
            && command.ends_with(&format!("repo with space{quote}")),
        "{command}"
    );
    assert!(!command.contains("--root ."), "{command}");
    assert_eq!(bound_check_command(Path::new(".")), "ripr check --root .");
}

#[test]
fn refused_summary_hint_uses_the_root_bound_check_command() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-plus-refused-hint-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    let summary = dir.join("summary.json");
    let result = (|| {
        fs::write(&summary, r#"{"run_status":"refused","basis":"x"}"#)
            .map_err(|err| format!("write summary: {err}"))?;
        let bound = bound_check_command(Path::new("repo with space"));
        let err = read_repo_exposure_summary_artifact(&summary, &bound)
            .err()
            .ok_or_else(|| "a refused summary must be refused".to_string())?;
        if !err.contains(&format!(
            "rerun `{bound} --format repo-exposure-summary-json`"
        )) {
            return Err(format!("hint must carry the bound command: {err}"));
        }
        if err.contains("--root .") {
            return Err(format!("hint must not print the dot root: {err}"));
        }
        // Control: the dot root keeps the portable spelling.
        let dot =
            read_repo_exposure_summary_artifact(&summary, &bound_check_command(Path::new(".")))
                .err()
                .ok_or_else(|| "a refused summary must be refused".to_string())?;
        if !dot.contains("rerun `ripr check --root . --format repo-exposure-summary-json`") {
            return Err(format!("dot-root control: {dot}"));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}
