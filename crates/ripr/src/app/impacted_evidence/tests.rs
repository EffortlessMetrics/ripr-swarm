#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
// cfg(test) only: drive argv through the CLI adapter (tracked in #5193).
use crate::cli::commands::impacted_evidence_command::parse_options;

#[test]
fn parse_rejects_blank_label_values() -> Result<(), String> {
    let err = match parse_options(&["--label".to_string(), "   ".to_string()]) {
        Ok(_) => return Err("blank --label should fail".to_string()),
        Err(err) => err,
    };
    assert_eq!(
        err,
        "impacted-evidence --label requires a non-empty value; pass `--label <value>`".to_string()
    );
    Ok(())
}

#[test]
fn parse_accepts_labels_and_check() -> Result<(), String> {
    let parsed = parse_options(&[
        "--label".to_string(),
        "release-risk".to_string(),
        "--labels".to_string(),
        "mutation, docs".to_string(),
        "--check".to_string(),
    ])?;
    assert_eq!(
        parsed.labels,
        vec![
            "docs".to_string(),
            "mutation".to_string(),
            "release-risk".to_string()
        ]
    );
    assert!(parsed.check);
    Ok(())
}

#[test]
fn impacted_evidence_preserves_targeted_mutation_route() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-route-{}",
        std::process::id()
    ));
    let input = repo.join("target/ripr/pr/repo-exposure.json");
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    fs::create_dir_all(
        input
            .parent()
            .ok_or_else(|| "missing input parent".to_string())?,
    )
    .map_err(|err| format!("create {}: {err}", repo.display()))?;
    let value = json!({
        "summary": {
            "ripr_severe_gap": true,
            "requires_targeted_mutation": true,
            "targeted_mutation_route": {
                "status": "candidate",
                "candidates": [{
                    "file": "src/lib.rs",
                    "line": 8,
                    "kind": "predicate_operator_flip",
                    "from": ">=",
                    "to": ">",
                    "command": "cargo mutants --file \"src/lib.rs\"",
                    "expected_observation": "boundary test observes operator flip"
                }],
                "limitations": [{
                    "kind": "no_safe_candidate",
                    "message": "helper dispatch remains static limitation"
                }]
            }
        }
    });
    fs::write(
        &input,
        serde_json::to_vec(&value).map_err(|err| err.to_string())?,
    )
    .map_err(|err| format!("write {}: {err}", input.display()))?;
    let packet = impacted_evidence_packet(
        &repo,
        &ImpactedEvidenceOptions {
            pr_evidence: "target/ripr/pr/repo-exposure.json".to_string(),
            labels: Vec::new(),
            check: false,
        },
    );
    assert_eq!(
        packet["summary"]["targeted_mutation_route"]["candidates"][0]["command"],
        "cargo mutants --file \"src/lib.rs\""
    );
    let markdown = render_impacted_evidence_markdown(&packet);
    assert!(markdown.contains("cargo mutants --file"));
    assert!(markdown.contains("helper dispatch remains static limitation"));
    fs::write(
        &input,
        br#"{"summary":{"ripr_severe_gap":true,"requires_targeted_mutation":true}}"#,
    )
    .map_err(|err| format!("rewrite {}: {err}", input.display()))?;
    let fallback = impacted_evidence_packet(
        &repo,
        &ImpactedEvidenceOptions {
            pr_evidence: "target/ripr/pr/repo-exposure.json".to_string(),
            labels: Vec::new(),
            check: false,
        },
    );
    assert_eq!(
        fallback["summary"]["targeted_mutation_route"]["status"],
        "static_limitation"
    );
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

#[test]
fn missing_or_invalid_pr_evidence_is_refused_with_an_actionable_message() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-refuse-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    fs::create_dir_all(&repo).map_err(|err| format!("create {}: {err}", repo.display()))?;

    let missing = require_pr_evidence(&repo, "nope.json")
        .err()
        .ok_or_else(|| "missing evidence must be refused".to_string())?;
    assert!(
        missing.contains("nope.json") && missing.contains("missing"),
        "{missing}"
    );
    assert!(missing.contains("ripr pr-evidence"), "{missing}");

    fs::write(repo.join("bad.json"), "not json").map_err(|err| format!("write bad.json: {err}"))?;
    let invalid = require_pr_evidence(&repo, "bad.json")
        .err()
        .ok_or_else(|| "invalid evidence must be refused".to_string())?;
    assert!(invalid.contains("not valid JSON"), "{invalid}");

    fs::write(repo.join("empty.json"), "{}").map_err(|err| format!("write empty.json: {err}"))?;
    let empty = require_pr_evidence(&repo, "empty.json")
        .err()
        .ok_or_else(|| "evidence without routing fields must be refused".to_string())?;
    assert!(empty.contains("summary.ripr_severe_gap"), "{empty}");
    assert!(
        empty.contains("summary.requires_targeted_mutation"),
        "{empty}"
    );

    fs::write(
        repo.join("ok.json"),
        r#"{"summary":{"ripr_severe_gap":false,"requires_targeted_mutation":false}}"#,
    )
    .map_err(|err| format!("write ok.json: {err}"))?;
    require_pr_evidence(&repo, "ok.json")?;
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

#[test]
fn markdown_states_packet_status() {
    let packet = json!({"status": "incomplete", "summary": {}, "inputs": {}});
    assert!(render_impacted_evidence_markdown(&packet).contains("- status: `incomplete`"));
}

#[test]
fn refusal_discards_previous_outputs_but_check_does_not() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-stale-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    fs::write(repo.join(IMPACTED_MD), "old").map_err(|err| err.to_string())?;

    let previous = stamp_outputs(&repo);
    let kept = refuse_with_stale_cleanup(&repo, "boom.".to_string(), true, &previous);
    assert_eq!(kept, "boom.");
    assert!(repo.join(IMPACTED_JSON).exists(), "--check must not delete");

    let cleaned = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    assert!(cleaned.contains("Removed stale"), "{cleaned}");
    assert!(!repo.join(IMPACTED_JSON).exists() && !repo.join(IMPACTED_MD).exists());
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

#[test]
fn failed_stale_removal_is_reported() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-undeletable-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    // A directory where the file belongs makes remove_file fail without NotFound.
    fs::create_dir_all(repo.join(IMPACTED_JSON))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    let previous = stamp_outputs(&repo);
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    assert!(
        message.contains("Could not remove stale output"),
        "{message}"
    );
    assert!(message.contains(IMPACTED_JSON), "{message}");
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}

/// #5307: a refusing run must not delete outputs a concurrent run wrote
/// after the refusing run started, whether they replaced older outputs or
/// appeared where none existed.
#[test]
fn refusal_leaves_outputs_a_concurrent_run_wrote() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-concurrent-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    // This run starts: the JSON exists, the Markdown does not.
    let previous = stamp_outputs(&repo);
    // A concurrent run with valid evidence then writes both outputs.
    fs::write(repo.join(IMPACTED_JSON), r#"{"status":"concurrent"}"#)
        .map_err(|err| err.to_string())?;
    fs::write(repo.join(IMPACTED_MD), "concurrent").map_err(|err| err.to_string())?;

    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    let json = fs::read_to_string(repo.join(IMPACTED_JSON));
    let markdown = fs::read_to_string(repo.join(IMPACTED_MD));
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;

    assert_eq!(
        json.map_err(|err| err.to_string())?,
        r#"{"status":"concurrent"}"#
    );
    assert_eq!(markdown.map_err(|err| err.to_string())?, "concurrent");
    assert!(!message.contains("Removed stale"), "{message}");
    assert!(
        message.contains(&format!("Left {IMPACTED_JSON} and {IMPACTED_MD} in place")),
        "{message}"
    );
    Ok(())
}

fn fresh_repo(tag: &str) -> Result<std::path::PathBuf, String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-{tag}-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    Ok(repo)
}

/// The production refusal path stamps before it reads evidence and hands
/// that stamp to cleanup, so outputs from before the run are removed.
#[test]
fn refusing_run_removes_outputs_that_predate_it() -> Result<(), String> {
    let repo = fresh_repo("run-refusal")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    fs::write(repo.join(IMPACTED_MD), "old").map_err(|err| err.to_string())?;
    // No PR evidence exists, so the run refuses.
    let result = execute_impacted_evidence_at(&repo, &ImpactedEvidenceOptions::default());
    let json_left = repo.join(IMPACTED_JSON).exists();
    let md_left = repo.join(IMPACTED_MD).exists();
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    let message = match result {
        Ok(()) => return Err("a run without PR evidence must refuse".to_string()),
        Err(message) => message,
    };
    assert!(message.contains("is missing or unreadable"), "{message}");
    assert!(
        message.contains(&format!("Removed stale {IMPACTED_JSON} and {IMPACTED_MD}")),
        "{message}"
    );
    assert!(!json_left && !md_left);
    Ok(())
}

/// The production path takes its stamp before reading the evidence: an
/// output a concurrent run writes while the evidence is read is left in
/// place (#6719). Moving the stamp after the read would remove it.
#[test]
fn output_written_while_evidence_is_read_is_left_by_the_real_run() -> Result<(), String> {
    let repo = fresh_repo("run-concurrent-write")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    fs::write(repo.join(IMPACTED_MD), "old").map_err(|err| err.to_string())?;
    let result = execute_impacted_evidence_with(
        &repo,
        &ImpactedEvidenceOptions::default(),
        |repo, _relative| {
            fs::write(repo.join(IMPACTED_JSON), r#"{"status":"concurrent"}"#)
                .map_err(|err| err.to_string())?;
            Err("PR evidence is missing or unreadable.".to_string())
        },
    );
    let json = fs::read_to_string(repo.join(IMPACTED_JSON));
    let md_left = repo.join(IMPACTED_MD).exists();
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    let message = match result {
        Ok(()) => return Err("a refused load must refuse the run".to_string()),
        Err(message) => message,
    };
    assert_eq!(
        json.map_err(|err| err.to_string())?,
        r#"{"status":"concurrent"}"#,
        "{message}"
    );
    assert!(md_left, "{message}");
    assert!(!message.contains("Removed stale"), "{message}");
    assert!(
        message.contains(&format!("Left {IMPACTED_JSON} and {IMPACTED_MD} in place")),
        "{message}"
    );
    Ok(())
}

/// The outputs are one receipt: when a concurrent run's Markdown appears,
/// the JSON beside it is not removed even though its stamp is unchanged.
#[test]
fn a_newer_markdown_keeps_its_unchanged_json_partner() -> Result<(), String> {
    let repo = fresh_repo("newer-partner")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    let previous = stamp_outputs(&repo);
    fs::write(repo.join(IMPACTED_MD), "concurrent").map_err(|err| err.to_string())?;
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    let json_left = repo.join(IMPACTED_JSON).exists();
    let md_left = repo.join(IMPACTED_MD).exists();
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    assert!(json_left && md_left, "{message}");
    assert!(!message.contains("Removed stale"), "{message}");
    assert!(
        message.contains(&format!("Left {IMPACTED_JSON} and {IMPACTED_MD} in place")),
        "{message}"
    );
    assert!(
        message.contains(
            "in place: another run wrote output after this run started, so they do not describe this refused run."
        ),
        "{message}"
    );
    Ok(())
}

/// Codex interleaving: a concurrent run publishes both outputs between the
/// two start reads, so the start pair holds the old JSON stamp and the new
/// Markdown stamp. Neither current output is removed.
#[test]
fn mixed_start_pair_from_an_interleaved_publish_keeps_both() -> Result<(), String> {
    let repo = fresh_repo("interleaved")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    let old_json = stamp_output(&repo, IMPACTED_JSON);
    fs::write(repo.join(IMPACTED_JSON), r#"{"status":"concurrent"}"#)
        .map_err(|err| err.to_string())?;
    fs::write(repo.join(IMPACTED_MD), "concurrent").map_err(|err| err.to_string())?;
    let new_md = stamp_output(&repo, IMPACTED_MD);
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &[old_json, new_md]);
    let json_left = repo.join(IMPACTED_JSON).exists();
    let md_left = repo.join(IMPACTED_MD).exists();
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    assert!(json_left && md_left, "{message}");
    assert!(!message.contains("Removed stale"), "{message}");
    Ok(())
}

/// A single output written by a concurrent run, with no partner on disk,
/// is named with singular wording.
#[test]
fn one_concurrent_output_is_left_with_singular_wording() -> Result<(), String> {
    let repo = fresh_repo("concurrent-one")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    let previous = stamp_outputs(&repo);
    fs::write(repo.join(IMPACTED_MD), "concurrent").map_err(|err| err.to_string())?;
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    assert!(
        message.contains(&format!(
            "Left {IMPACTED_MD} in place: another run wrote output after this run started, so it does not describe this refused run."
        )),
        "{message}"
    );
    Ok(())
}

/// A metadata error other than `NotFound` is reported as a cleanup
/// failure, never read as an absent output. Unix only: Windows reports a
/// file in a path's directory position as `NotFound`.
#[cfg(unix)]
#[test]
fn unreadable_output_metadata_is_reported_not_skipped() -> Result<(), String> {
    let repo = fresh_repo("unreadable-now")?;
    fs::create_dir_all(repo.join("target/xtask"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    // A file where the outputs directory belongs makes every output
    // lookup fail with a not-a-directory error, not `NotFound`.
    fs::write(repo.join("target/xtask/impacted-evidence"), "blocker")
        .map_err(|err| err.to_string())?;
    let previous = stamp_outputs(&repo);
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    assert!(
        previous
            .iter()
            .all(|state| matches!(state, OutputState::Unreadable(_))),
        "{previous:?}"
    );
    assert!(
        message.contains("Could not remove stale output"),
        "{message}"
    );
    assert!(
        message.contains(&format!("{IMPACTED_JSON}: could not read its metadata")),
        "{message}"
    );
    Ok(())
}

/// An output whose start stamp could not be read is neither deleted nor
/// claimed as a concurrent run's.
#[test]
fn output_with_unreadable_start_stamp_is_kept_and_reported() -> Result<(), String> {
    let repo = fresh_repo("unreadable-start")?;
    fs::create_dir_all(repo.join("target/xtask/impacted-evidence"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(repo.join(IMPACTED_JSON), "{}").map_err(|err| err.to_string())?;
    let previous = [
        OutputState::Unreadable("permission denied".to_string()),
        OutputState::Absent,
    ];
    let message = refuse_with_stale_cleanup(&repo, "boom.".to_string(), false, &previous);
    let json_left = repo.join(IMPACTED_JSON).exists();
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    assert!(
        json_left,
        "an output the run could not stamp must not be deleted"
    );
    assert!(!message.contains("Left "), "{message}");
    assert!(
        message.contains(&format!(
            "{IMPACTED_JSON}: could not read its metadata when this run started (permission denied)"
        )),
        "{message}"
    );
    Ok(())
}

#[test]
fn explicit_root_owns_evidence_and_outputs() -> Result<(), String> {
    let repo = env::temp_dir().join(format!(
        "ripr-impacted-evidence-root-{}",
        std::process::id()
    ));
    if repo.exists() {
        fs::remove_dir_all(&repo).map_err(|err| format!("remove {}: {err}", repo.display()))?;
    }
    fs::create_dir_all(repo.join("target/ripr/pr"))
        .map_err(|err| format!("create {}: {err}", repo.display()))?;
    fs::write(
        repo.join(DEFAULT_PR_EVIDENCE_JSON),
        r#"{"summary":{"ripr_severe_gap":false,"requires_targeted_mutation":false}}"#,
    )
    .map_err(|err| err.to_string())?;
    execute_impacted_evidence_at(&repo, &ImpactedEvidenceOptions::default())?;
    assert!(
        repo.join(IMPACTED_JSON).exists(),
        "outputs land under the given root"
    );
    assert!(repo.join(IMPACTED_MD).exists());
    fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
    Ok(())
}
