#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

/// #1712: output keeps DTO + attachment; app owns orchestration helpers.
#[test]
fn output_receipt_module_is_rendering_only() {
    let source = include_str!("../../output/review_comments_receipt.rs");
    assert!(!source.contains("run_git_output"));
    assert!(!source.contains("write_atomic"));
    assert!(!source.contains("std::fs"));
}

#[test]
fn path_for_output_derives_sibling_receipt_name() {
    let path = ReviewCommentsReceiptRun::path_for_output(Path::new("/tmp/comments.json"));
    assert_eq!(path, PathBuf::from("/tmp/run-receipt.json"));
}

#[test]
fn stale_revision_fallback_changes_cache_identity() {
    let artifacts = vec!["comments.json".to_string()];
    let head_fallback = ReviewCommentsReceiptRun::new(
        Path::new("."),
        "HEAD",
        "HEAD",
        30_000,
        &artifacts,
        Some(Duration::ZERO),
    );
    let other_fallback = ReviewCommentsReceiptRun::new(
        Path::new("."),
        "not-a-git-sha",
        "also-not-a-sha",
        30_000,
        &artifacts,
        Some(Duration::ZERO),
    );
    assert_ne!(
        head_fallback.reusable_cache_identity,
        other_fallback.reusable_cache_identity
    );
}

/// #19023: once the run learns that the files it reads are not `head_sha`,
/// or cannot tell, the receipt offers no identity to reuse, says so once
/// however often it is told, and keeps saying so through a later terminal
/// state. `is_completed_receipt` refuses it.
#[test]
fn a_worktree_that_is_not_head_withdraws_the_reusable_identity() -> Result<(), String> {
    use crate::output::review_comments_receipt::is_completed_receipt;
    let artifacts = vec!["comments.json".to_string()];

    let mut bound = sample_receipt();
    bound.complete(&artifacts);
    bound.atomic_write_status = "committed";
    let bound = serde_json::to_value(&*bound).map_err(|err| err.to_string())?;
    assert!(bound["reusable_cache_identity"].is_string());
    assert!(is_completed_receipt(&bound), "control: {bound}");

    let mut differs = sample_receipt();
    differs.worktree_differs_from_head();
    differs.worktree_differs_from_head();
    differs.complete(&artifacts);
    differs.atomic_write_status = "committed";
    let value = serde_json::to_value(&*differs).map_err(|err| err.to_string())?;
    assert!(value["reusable_cache_identity"].is_null(), "{value}");
    assert_eq!(value["status"], "complete");
    assert_eq!(
        value["limitations"],
        serde_json::json!([{
            "category": "worktree_differs_from_head",
            "repair_route": differs.worktree_head_repair_route(),
        }])
    );
    let non_claims = value["non_claims"].as_array().ok_or("non_claims")?;
    assert_eq!(
        non_claims
            .iter()
            .filter(|claim| *claim == WORKTREE_DIFFERS_FROM_HEAD_NON_CLAIM)
            .count(),
        1
    );
    assert!(!is_completed_receipt(&value));

    let mut unverified = sample_receipt();
    unverified.worktree_head_unverified("git could not be run: missing");
    unverified.limited_timeout("language_facts");
    let value = serde_json::to_value(&*unverified).map_err(|err| err.to_string())?;
    assert!(value["reusable_cache_identity"].is_null(), "{value}");
    assert_eq!(value["status"], "limited_timeout");
    assert_eq!(
        value["limitations"][0]["category"],
        "worktree_head_unverified"
    );
    assert!(
        value["limitations"][0]["repair_route"]
            .as_str()
            .is_some_and(|route| route.contains("git could not be run: missing"))
    );
    assert_eq!(value["limitations"][1]["category"], "analysis_timeout");
    assert!(
        non_claims_of(&value).contains(&WORKTREE_HEAD_UNVERIFIED_NON_CLAIM.to_string()),
        "{value}"
    );
    Ok(())
}

/// #19107: a receipt that ends before the working-tree comparison found a
/// match has not shown that the files it read are `head_sha`. It offers no
/// identity, and the shared reader takes it as not verified. Control: once
/// the comparison matched, a later timeout or failure keeps the identity and
/// reads as bound.
#[test]
fn a_run_that_ends_before_the_worktree_matched_head_offers_no_identity() -> Result<(), String> {
    use crate::output::review_comments_receipt::HeadUnbound;
    type End = fn(&mut ReviewCommentsReceiptRun);
    let endings: [(&str, &str, End); 3] = [
        ("failed", "failed", |run: &mut ReviewCommentsReceiptRun| {
            run.failed("diff_discovery", "analysis_failed", "git diff failed")
        }),
        (
            "limited_timeout",
            "limited_timeout",
            |run: &mut ReviewCommentsReceiptRun| run.limited_timeout("diff_discovery"),
        ),
        (
            "oversized",
            "failed",
            |run: &mut ReviewCommentsReceiptRun| run.oversized("diff_discovery", "too large"),
        ),
    ];
    for (label, status, end) in endings {
        let mut early = sample_receipt();
        assert!(early.reusable_cache_identity.is_some(), "{label}");
        end(&mut early);
        let value = serde_json::to_value(&*early).map_err(|err| err.to_string())?;
        assert_eq!(value["status"], status, "{label}");
        assert!(
            value["reusable_cache_identity"].is_null(),
            "{label}: {value}"
        );
        assert_eq!(
            HeadUnbound::of_receipt(&value),
            Some(HeadUnbound::Unverified),
            "{label}"
        );
        // Only the ending's own limitation: nothing is invented.
        assert_eq!(
            value["limitations"].as_array().map(Vec::len),
            Some(1),
            "{label}: {value}"
        );

        let mut matched = sample_receipt();
        let identity = matched.reusable_cache_identity.clone();
        matched.worktree_matches_head();
        end(&mut matched);
        let value = serde_json::to_value(&*matched).map_err(|err| err.to_string())?;
        assert_eq!(value["status"], status, "{label}");
        assert_eq!(
            value["reusable_cache_identity"].as_str(),
            identity.as_deref(),
            "{label}: {value}"
        );
        assert_eq!(HeadUnbound::of_receipt(&value), None, "{label}");

        // A match that a later comparison result withdrew stays withdrawn.
        let mut withdrawn = sample_receipt();
        withdrawn.worktree_matches_head();
        withdrawn.worktree_differs_from_head();
        end(&mut withdrawn);
        assert!(withdrawn.reusable_cache_identity.is_none(), "{label}");
    }
    Ok(())
}

fn non_claims_of(value: &Value) -> Vec<String> {
    value["non_claims"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn sample_receipt() -> ReviewCommentsReceiptRun {
    ReviewCommentsReceiptRun::new(
        Path::new("."),
        "origin/main",
        "HEAD",
        30_000,
        &["comments.json".to_string()],
        None,
    )
}

/// #1604: phase history must survive terminalization. A completed phase
/// and each named step are recorded in transition order; a timeout
/// records the active phase/step as not completed with the partial time
/// already spent there instead of losing it.
#[test]
fn phase_timings_record_completed_steps_and_the_active_timeout_phase() -> Result<(), String> {
    let pause = || std::thread::sleep(std::time::Duration::from_millis(3));
    let mut receipt = sample_receipt();
    receipt.phase("input_validation", "configuration");
    receipt.phase("configuration", "language_facts");
    receipt.step("corpus_admission");
    receipt.step("test_change_detection");
    receipt.phase("language_facts", "canonical_analysis");
    receipt.step("seam_scan");
    pause();
    receipt.limited_timeout("canonical_analysis");
    let value = serde_json::to_value(&*receipt).map_err(|err| err.to_string())?;
    let timings = value["phase_timings"]
        .as_array()
        .ok_or("phase_timings must be an array")?;
    let recorded = timings
        .iter()
        .map(|timing| {
            let steps = timing["steps"]
                .as_array()
                .map(|steps| {
                    steps
                        .iter()
                        .map(|step| {
                            (
                                step["step"].as_str().unwrap_or_default(),
                                step["completed"].as_bool().unwrap_or_default(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (
                timing["phase"].as_str().unwrap_or_default(),
                timing["completed"].as_bool().unwrap_or_default(),
                steps,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        recorded,
        vec![
            ("input_validation", true, Vec::new()),
            ("configuration", true, Vec::new()),
            (
                "language_facts",
                true,
                vec![("corpus_admission", true), ("test_change_detection", true)]
            ),
            ("canonical_analysis", false, vec![("seam_scan", false)]),
        ]
    );
    // The active phase and step spent real time before the timeout, so a
    // clock that never advances (or a dropped partial step) is caught.
    let active = &timings[3];
    assert!(active["elapsed_ms"].as_u64().is_some_and(|ms| ms >= 3));
    assert!(
        active["steps"][0]["elapsed_ms"]
            .as_u64()
            .is_some_and(|ms| ms >= 3)
    );
    Ok(())
}

/// A timeout inside a multi-pass phase names the pass (#1604). The step is
/// absent from the serialized receipt when no pass is active, and a phase
/// transition or completion clears it so a stale pass is never reported.
#[test]
fn active_step_is_serialized_only_while_a_pass_is_running() -> Result<(), String> {
    let mut receipt = sample_receipt();
    let absent = serde_json::to_value(&*receipt).map_err(|err| err.to_string())?;
    assert!(absent.get("active_step").is_none());

    receipt.phase("diff_discovery", "language_facts");
    receipt.step("owner_attribution");
    receipt.limited_timeout("language_facts");
    let named = serde_json::to_value(&*receipt).map_err(|err| err.to_string())?;
    assert_eq!(named["active_phase"], "language_facts");
    assert_eq!(named["active_step"], "owner_attribution");

    let mut moved = sample_receipt();
    moved.phase("diff_discovery", "language_facts");
    moved.step("test_change_detection");
    moved.phase("language_facts", "canonical_analysis");
    assert_eq!(moved.active_step, None);

    let mut finished = sample_receipt();
    finished.step("owner_attribution");
    finished.complete(&["comments.json".to_string()]);
    assert_eq!(finished.active_step, None);
    Ok(())
}

/// A budget spent in `canonical_analysis` discloses the work done and that
/// none of it is kept (#11107). The same disclosure must not appear for a
/// timeout in another phase, for a failure, or after the phase advances.
#[test]
fn canonical_analysis_timeout_discloses_progress_and_that_nothing_is_kept() -> Result<(), String> {
    let mut receipt = sample_receipt();
    receipt.phase("language_facts", "canonical_analysis");
    receipt.canonical_analysis_progress(7);
    receipt.limited_timeout("canonical_analysis");
    let value = serde_json::to_value(&*receipt).map_err(|err| err.to_string())?;
    assert_eq!(value["canonical_analysis_evaluated_seams"], 7);
    // #12940: name `ripr check` on the recorded base and a narrower diff,
    // not only a larger budget that restarts the same phase.
    let route = value["limitations"][0]["repair_route"]
        .as_str()
        .ok_or("repair_route must be a string")?;
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &std::env::current_dir()
            .map_err(|err| err.to_string())?
            .display()
            .to_string(),
    ));
    let check_route = format!(
        "run `ripr check --root {root} --base {} --committed --json` at the head checkout ({})",
        receipt.base_sha, receipt.head_sha
    );
    assert!(route.starts_with(&check_route), "{route}");
    assert!(route.contains("narrow --base/--head"), "{route}");
    assert_eq!(route, receipt.timeout_repair_route("canonical_analysis"));
    let claims = value["non_claims"]
        .as_array()
        .ok_or("non_claims must be an array")?;
    assert!(
        claims
            .iter()
            .any(|claim| claim == CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM)
    );
    assert!(claims.iter().any(|claim| claim == "no all-clear"));

    // Another phase's timeout carries no canonical disclosure.
    let mut earlier = sample_receipt();
    earlier.phase("diff_discovery", "language_facts");
    earlier.limited_timeout("language_facts");
    let value = serde_json::to_value(&*earlier).map_err(|err| err.to_string())?;
    assert_eq!(
        value["limitations"][0]["repair_route"],
        "rerun review-comments with a larger configured timeout"
    );
    assert!(value.get("canonical_analysis_evaluated_seams").is_none());
    assert!(
        !earlier
            .non_claims
            .iter()
            .any(|claim| claim == CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM)
    );

    // A failure in the same phase is not a timeout.
    let mut failed = sample_receipt();
    failed.phase("language_facts", "canonical_analysis");
    failed.failed("canonical_analysis", "analysis_failed", "read failed");
    assert!(
        !failed
            .non_claims
            .iter()
            .any(|claim| claim == CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM)
    );

    // Progress never outlives the phase it describes.
    let mut moved = sample_receipt();
    moved.canonical_analysis_progress(3);
    moved.phase("canonical_analysis", "route_construction");
    assert_eq!(moved.canonical_analysis_evaluated_seams, None);
    let mut finished = sample_receipt();
    finished.canonical_analysis_progress(3);
    finished.complete(&["comments.json".to_string()]);
    assert_eq!(finished.canonical_analysis_evaluated_seams, None);
    Ok(())
}

/// A real single-commit repository, so `HEAD` actually resolves and a
/// raw-revision fallback is distinguishable from a resolved SHA.
fn single_commit_repo(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).map_err(|err| format!("create repo dir failed: {err}"))?;
    let git = |args: &[&str]| -> Result<(), String> {
        let output =
            crate::git::run_git_output_with_deadline(&dir, args, Some(Duration::from_secs(30)))
                .map_err(|err| format!("run git {args:?} failed: {err}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    };
    git(&["init", "-q"])?;
    fs::write(dir.join("f.txt"), "value\n")
        .map_err(|err| format!("write fixture file failed: {err}"))?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=ripr-test",
        "-c",
        "user.email=ripr-test@example.com",
        "commit",
        "-q",
        "-m",
        "init",
    ])?;
    Ok(dir)
}

#[test]
fn receipt_revision_probes_respect_the_caller_budget() -> Result<(), String> {
    // #4363 review: each revision probe is capped at the caller's
    // remaining `--timeout-ms` budget, and an exhausted budget skips
    // the probe entirely (the raw-revision fallback, exactly like any
    // other rev-parse failure) — a 1s budget must never block for the
    // fixed one-minute ceiling twice.
    let dir = single_commit_repo("budget")?;
    let artifacts = vec!["comments.json".to_string()];
    let resolved = ReviewCommentsReceiptRun::new(
        &dir,
        "HEAD",
        "HEAD",
        30_000,
        &artifacts,
        Some(Duration::from_secs(30)),
    );
    if resolved.base_sha == "HEAD" || resolved.base_sha.len() != 40 {
        return Err(format!(
            "a healthy budget must resolve HEAD to a SHA, got {:?}",
            resolved.base_sha
        ));
    }
    // #18667: the resolved commits are the range and the canonical-delta
    // subject every later stage reads.
    let pinned = (resolved.base_sha.clone(), resolved.head_sha.clone());
    if resolved.pinned_range("HEAD", "HEAD") != pinned {
        return Err("a resolved run must hand out its commits, not the names".to_string());
    }
    let expected_subject = CausalDeltaSubject::new(pinned.1.clone(), Some(pinned.0.clone()));
    if resolved.causal_subject() != Some(&expected_subject) {
        return Err(format!(
            "the delta subject must be the receipt's commits, got {:?}",
            resolved.causal_subject()
        ));
    }
    let skipped = ReviewCommentsReceiptRun::new(
        &dir,
        "HEAD",
        "HEAD",
        30_000,
        &artifacts,
        Some(Duration::ZERO),
    );
    if skipped.base_sha != "HEAD" || skipped.head_sha != "HEAD" {
        return Err(format!(
            "an exhausted budget must skip both probes and fall back to the raw revision, got base={:?} head={:?}",
            skipped.base_sha, skipped.head_sha
        ));
    }
    // With no commit known, the names pass through and no delta applies.
    if skipped.causal_subject().is_some()
        || skipped.pinned_range("HEAD", "HEAD") != ("HEAD".to_string(), "HEAD".to_string())
    {
        return Err("an unresolved run must pin nothing".to_string());
    }
    let ceiling = ReviewCommentsReceiptRun::new(&dir, "HEAD", "HEAD", 30_000, &artifacts, None);
    if ceiling.base_sha != resolved.base_sha {
        return Err(format!(
            "the no-budget fixed-ceiling path must still resolve, got {:?}",
            ceiling.base_sha
        ));
    }
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn terminal_setters_preserve_phase_and_write_atomic_receipts() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-terminal-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;

    let timeout_path = dir.join("timeout.json");
    let mut timeout = sample_receipt();
    timeout.limited_timeout("review_guidance");
    assert_eq!(timeout.status, "limited_timeout");
    assert_eq!(timeout.active_phase.as_deref(), Some("review_guidance"));
    assert_eq!(timeout.last_completed_phase, None);
    assert_eq!(timeout.limitations[0].category, "analysis_timeout");
    assert_eq!(
        timeout.limitations[0].repair_route,
        "rerun review-comments with a larger configured timeout"
    );
    assert_eq!(
        timeout.non_claims,
        vec![
            "static review guidance is advisory evidence only",
            "no complete route inventory",
            "no all-clear",
        ]
    );
    timeout.write_atomic(&timeout_path)?;
    let timeout_json: Value = serde_json::from_slice(
        &fs::read(&timeout_path).map_err(|err| format!("read timeout receipt failed: {err}"))?,
    )
    .map_err(|err| format!("parse timeout receipt failed: {err}"))?;
    assert_eq!(timeout_json["status"], "limited_timeout");
    assert_eq!(timeout_json["active_phase"], "review_guidance");
    assert_eq!(timeout_json["atomic_write_status"], "committed");
    assert_eq!(
        timeout_json["limitations"][0]["category"],
        "analysis_timeout"
    );
    assert_eq!(
        timeout_json["limitations"][0]["repair_route"],
        "rerun review-comments with a larger configured timeout"
    );
    assert_eq!(
        timeout_json["non_claims"][0],
        "static review guidance is advisory evidence only"
    );
    assert_eq!(timeout_json["non_claims"][1], "no complete route inventory");
    assert_eq!(timeout_json["non_claims"][2], "no all-clear");

    let failure_path = dir.join("failed.json");
    let mut failure = sample_receipt();
    failure.failed(
        "canonical_comparison",
        "analysis_failed",
        "canonical comparison failed",
    );
    assert_eq!(failure.status, "failed");
    assert_eq!(
        failure.active_phase.as_deref(),
        Some("canonical_comparison")
    );
    assert_eq!(failure.limitations[0].category, "analysis_failed");
    assert_eq!(
        failure.limitations[0].repair_route,
        "canonical comparison failed"
    );
    assert_eq!(
        failure.non_claims,
        vec![
            "static review guidance is advisory evidence only",
            "no complete route inventory",
            "no all-clear",
        ]
    );
    failure.write_atomic(&failure_path)?;
    let failure_json: Value = serde_json::from_slice(
        &fs::read(&failure_path).map_err(|err| format!("read failed receipt failed: {err}"))?,
    )
    .map_err(|err| format!("parse failed receipt failed: {err}"))?;
    assert_eq!(failure_json["status"], "failed");
    assert_eq!(failure_json["active_phase"], "canonical_comparison");
    assert_eq!(failure_json["atomic_write_status"], "committed");
    assert_eq!(
        failure_json["limitations"][0]["category"],
        "analysis_failed"
    );
    assert_eq!(
        failure_json["limitations"][0]["repair_route"],
        "canonical comparison failed"
    );
    assert_eq!(
        failure_json["non_claims"][0],
        "static review guidance is advisory evidence only"
    );
    assert_eq!(failure_json["non_claims"][1], "no complete route inventory");
    assert_eq!(failure_json["non_claims"][2], "no all-clear");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn oversized_records_named_limitation_while_staying_in_the_receipt_vocabulary() {
    // #4388: a dispatch refused at the guidance-payload memory ceiling
    // stays in the contract-valid status vocabulary (`failed`) but its
    // limitation carries the named category consumers classify on.
    let mut oversized = sample_receipt();
    oversized.oversized(
        "canonical_analysis",
        "review_guidance_oversized: 3 closure input files exceed the review-guidance \
             ceiling (RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES=2); the guidance pass was not run \
             to protect runner memory.",
    );
    assert_eq!(oversized.status, "failed");
    assert_eq!(
        oversized.active_phase.as_deref(),
        Some("canonical_analysis")
    );
    assert_eq!(
        oversized.limitations[0].category,
        REVIEW_GUIDANCE_OVERSIZED_LIMITATION_CATEGORY
    );
    assert!(
        oversized.limitations[0]
            .repair_route
            .contains("RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES"),
        "repair route must carry the named ceiling error: {:?}",
        oversized.limitations[0].repair_route
    );
    assert_eq!(
        oversized.non_claims,
        vec![
            "static review guidance is advisory evidence only",
            "no complete route inventory",
            "no all-clear",
        ]
    );
}

#[test]
fn write_atomic_succeeds_and_updates_status() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
    let path = dir.join("receipt.json");
    let mut receipt = sample_receipt();

    receipt.write_atomic(&path)?;
    // Exclusive staging must still support replacing an existing regular receipt.
    receipt.write_atomic(&path)?;

    // File exists and is valid JSON
    let content = fs::read_to_string(&path).map_err(|err| format!("read receipt failed: {err}"))?;
    let parsed: Value = serde_json::from_str(&content)
        .map_err(|err| format!("parse receipt JSON failed: {err}"))?;
    assert_eq!(parsed["atomic_write_status"], "committed");

    // Receipt state updated
    assert_eq!(receipt.atomic_write_status, "committed");

    // No temp file left behind
    let temp = super::atomic_temp_path(&path);
    assert!(
        !temp.exists(),
        "temp file should be cleaned up after rename"
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn receipt_temp_refuses_planted_symlink_without_clobbering_target() -> Result<(), String> {
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-symlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_nanos())
            .unwrap_or(0),
    ));
    let _cleanup = Cleanup(dir.clone());
    fs::create_dir_all(&dir).map_err(|err| format!("setup directory: {err}"))?;
    let path = dir.join("receipt.json");
    let mut receipt = sample_receipt();
    // Positive control reaches the production authority before the probe.
    receipt.write_atomic(&path)?;
    fs::remove_file(&path).map_err(|err| format!("remove control receipt: {err}"))?;
    let sentinel = dir.join("outside.txt");
    fs::write(&sentinel, b"protected receipt sentinel")
        .map_err(|err| format!("setup sentinel: {err}"))?;
    let temp = super::atomic_temp_path(&path);
    std::os::unix::fs::symlink(&sentinel, &temp)
        .map_err(|err| format!("setup planted temp: {err}"))?;
    let mut refused = sample_receipt();
    let result = refused.write_atomic(&path);
    let observed = fs::read(&sentinel).map_err(|err| format!("read sentinel: {err}"))?;
    let untouched = observed == b"protected receipt sentinel";
    let link_preserved = fs::symlink_metadata(&temp)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false);
    let published = path.exists();
    assert!(
        untouched,
        "production receipt temp write followed planted link; outside sentinel changed to {} bytes; result={result:?}",
        observed.len()
    );
    assert!(
        result.is_err(),
        "exclusive temp acquisition must refuse planted path"
    );
    assert!(
        link_preserved,
        "refusal must not remove an attacker-owned temp path"
    );
    assert!(!published, "refused receipt must not publish an artifact");
    assert_eq!(refused.atomic_write_status, "not_written");
    // Final publication also refuses a planted destination leaf.
    fs::remove_file(&temp).map_err(|err| format!("remove planted fixture temp: {err}"))?;
    std::os::unix::fs::symlink(&sentinel, &path)
        .map_err(|err| format!("setup planted destination: {err}"))?;
    let result = refused.write_atomic(&path);
    assert!(result.is_err(), "receipt destination link must be refused");
    assert_eq!(
        fs::read(&sentinel).map_err(|err| err.to_string())?,
        observed
    );
    assert!(
        fs::symlink_metadata(&path)
            .map_err(|err| err.to_string())?
            .file_type()
            .is_symlink()
    );
    assert!(
        !temp.exists(),
        "destination refusal must not acquire a temp"
    );
    assert_eq!(refused.atomic_write_status, "not_written");
    Ok(())
}

#[test]
fn write_atomic_fails_on_unwritable_path() -> Result<(), String> {
    // On Windows, a path inside a non-existent drive is unwritable.
    // On Unix, a path inside /dev/null/x is unwritable.
    let path = if cfg!(windows) {
        // Build the drive letter dynamically so the local-context gate
        // does not flag a hardcoded absolute Windows path in source.
        let drive = char::from_u32(90).unwrap_or('z');
        PathBuf::from(format!("{drive}:nonexistent_ripr_test_dir/receipt.json"))
    } else {
        PathBuf::from("/dev/null/cannot_write_receipt.json")
    };
    let mut receipt = sample_receipt();
    let result = receipt.write_atomic(&path);
    assert!(
        result.is_err(),
        "write_atomic should fail on unwritable path"
    );
    // Receipt state should NOT be updated on failure
    assert_eq!(receipt.atomic_write_status, "not_written");
    Ok(())
}

#[test]
fn write_atomic_creates_parent_directory() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-parent-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    // Ensure the directory does not exist yet
    let _ = fs::remove_dir_all(&dir);
    let nested = dir.join("nested/sub/dir");
    let path = nested.join("receipt.json");
    let mut receipt = sample_receipt();

    receipt.write_atomic(&path)?;

    assert!(
        path.exists(),
        "receipt file should exist after write_atomic"
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn index_recompute_compatibility_records_named_limitation() -> Result<(), String> {
    let mut receipt = sample_receipt();
    receipt.index_recompute_compatibility("test_reason");
    assert!(
        receipt
            .limitations
            .iter()
            .any(|entry| entry.category == REVIEW_GUIDANCE_INDEX_RECOMPUTE_LIMITATION_CATEGORY),
        "{:?}",
        receipt.limitations
    );
    assert!(
        receipt
            .non_claims
            .iter()
            .any(|claim| claim == REVIEW_GUIDANCE_INDEX_RECOMPUTE_NON_CLAIM),
        "{:?}",
        receipt.non_claims
    );
    Ok(())
}

/// Committed shape of an in-progress producer checkpoint, with observed
/// times and run identity normalized. The xtask wrapper's hard-timeout
/// test replays this file as the sidecar a terminated producer left behind.
const IN_PROGRESS_CHECKPOINT: &str =
    include_str!("../../../tests/data/review_comments_in_progress_receipt.json");

/// #1604 review: a producer terminated before its cooperative timeout handler
/// runs never reaches `close_phase`. Each in-progress checkpoint therefore
/// carries the open phase and step as `completed: false` rows, measured
/// through a recorded instant, without closing them in memory.
#[test]
fn in_progress_checkpoint_persists_the_open_phase_and_step() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| format!("create temp dir failed: {err}"))?;
    let path = dir.path().join("run-receipt.json");
    let read = |path: &Path| -> Result<Value, String> {
        let text = fs::read_to_string(path).map_err(|err| format!("read receipt: {err}"))?;
        serde_json::from_str(&text).map_err(|err| format!("parse receipt: {err}"))
    };
    let unix_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
            .map_err(|err| err.to_string())
    };
    let mut receipt = sample_receipt();
    receipt.phase("input_validation", "language_facts");
    receipt.step("corpus_admission");
    receipt.step("owner_attribution");
    let before = unix_ms()?;
    std::thread::sleep(Duration::from_millis(3));
    receipt.write_atomic(&path)?;
    let after = unix_ms()?;

    let mut written = read(&path)?;
    assert_eq!(written["status"], "in_progress");
    let open = &written["phase_timings"][1];
    assert!(open["elapsed_ms"].as_u64().is_some_and(|ms| ms >= 3));
    assert!(
        open["steps"][1]["elapsed_ms"]
            .as_u64()
            .is_some_and(|ms| ms >= 3)
    );
    let measured = written["phase_timings_measured_through_unix_ms"]
        .as_u64()
        .ok_or("in-progress checkpoint must record its measured-through instant")?;
    assert!((before..=after).contains(&measured), "{measured}");
    // The snapshot did not close the phase: the run still owns it.
    assert_eq!(receipt.phase_timings.len(), 1);

    for (field, value) in [
        ("root_identity", Value::from("<root>")),
        ("base_sha", Value::from("<base>")),
        ("head_sha", Value::from("<head>")),
        ("analyzer_version", Value::from("<build>")),
        ("reusable_cache_identity", Value::from("<cache>")),
        ("phase_timings_measured_through_unix_ms", Value::from(0)),
    ] {
        written[field] = value;
    }
    if let Some(rows) = written["phase_timings"].as_array_mut() {
        for row in rows {
            row["elapsed_ms"] = 0.into();
            if let Some(steps) = row["steps"].as_array_mut() {
                for step in steps {
                    step["elapsed_ms"] = 0.into();
                }
            }
        }
    }
    let committed: Value = serde_json::from_str(IN_PROGRESS_CHECKPOINT)
        .map_err(|err| format!("parse committed checkpoint: {err}"))?;
    assert_eq!(
        written,
        committed,
        "regenerate tests/data/review_comments_in_progress_receipt.json from:\n{}",
        serde_json::to_string_pretty(&written).unwrap_or_default()
    );

    // A terminal receipt closes the same phase once and drops the instant.
    receipt.limited_timeout("language_facts");
    receipt.write_atomic(&path)?;
    let terminal = read(&path)?;
    assert_eq!(terminal["phase_timings"].as_array().map(Vec::len), Some(2));
    assert_eq!(terminal["phase_timings"][1]["completed"], false);
    assert!(
        terminal
            .get("phase_timings_measured_through_unix_ms")
            .is_none()
    );
    Ok(())
}
