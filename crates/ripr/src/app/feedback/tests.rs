#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::domain::{FeedbackReason, ReviewStatus};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn capture_skipped_feedback_receipt_warnings() {
    super::SKIPPED_FEEDBACK_RECEIPT_WARNINGS.with(|cell| *cell.borrow_mut() = Some(Vec::new()));
}

fn take_skipped_feedback_receipt_warnings() -> Vec<String> {
    super::SKIPPED_FEEDBACK_RECEIPT_WARNINGS
        .with(|cell| cell.borrow_mut().take().unwrap_or_default())
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-feedback-{label}-{}-{stamp}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).map_err(|error| format!("create temp root: {error}"))?;
        Ok(Self { path })
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn payload(snapshot: &str, item: Option<&str>, reason: FeedbackReason) -> FeedbackPayload {
    FeedbackPayload {
        identity: ResultIdentity {
            snapshot_id: snapshot.to_string(),
            canonical_item: item.map(str::to_string),
            route_digest: Some("add_missing_test".to_string()),
            attempt_id: None,
            receipt_id: None,
        },
        actor_kind: ActorKind::Human,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason,
        judgment_override: None,
        note: None,
    }
}

fn record(root: &Path, payload: FeedbackPayload, key: &str) -> Result<RecordedFeedback, String> {
    record_feedback(&RecordFeedbackOptions {
        root: root.to_path_buf(),
        payload,
        idempotency_key: Some(key.to_string()),
        recorded_at: Some("unix_ms:1".to_string()),
        live_identity: None,
    })
}

fn seed_policy_artifacts(root: &Path) -> Result<String, String> {
    let suppressions = root.join(".ripr/suppressions.toml");
    let baseline = root.join(".ripr/gate-baseline.json");
    let gate = root.join("target/ripr/reports/gate-decision.json");
    let suppressions_parent = suppressions
        .parent()
        .ok_or_else(|| "suppressions path has no parent".to_string())?;
    let gate_parent = gate
        .parent()
        .ok_or_else(|| "gate path has no parent".to_string())?;
    fs::create_dir_all(suppressions_parent).map_err(|e| e.to_string())?;
    fs::create_dir_all(gate_parent).map_err(|e| e.to_string())?;
    fs::write(&suppressions, "[[suppression]]\nid = \"keep\"\n").map_err(|e| e.to_string())?;
    fs::write(&baseline, "{\"schema_version\":\"0.1\"}\n").map_err(|e| e.to_string())?;
    fs::write(
        &gate,
        "{\"schema_version\":\"0.1\",\"decision\":\"pass\"}\n",
    )
    .map_err(|e| e.to_string())?;
    digest_tree(root)
}

fn digest_tree(root: &Path) -> Result<String, String> {
    let mut hasher = Sha256::new();
    for relative in [
        ".ripr/suppressions.toml",
        ".ripr/gate-baseline.json",
        "target/ripr/reports/gate-decision.json",
    ] {
        let bytes = fs::read(root.join(relative)).map_err(|error| error.to_string())?;
        hasher.update(relative.as_bytes());
        hasher.update(&bytes);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[test]
fn recording_the_same_key_and_payload_is_idempotent() -> Result<(), String> {
    let root = TempRoot::new("idempotent")?;
    let payload = payload(
        "snap-1",
        Some("gap:alpha"),
        FeedbackReason::UsefulLimitation,
    );
    let first = record(&root.path, payload.clone(), "key-one")?;
    let second = record(&root.path, payload, "key-one")?;
    assert_eq!(first.status, RecordStatus::Created);
    assert_eq!(second.status, RecordStatus::AlreadyRecorded);
    assert_eq!(first.receipt.feedback_id, second.receipt.feedback_id);
    let files: Vec<_> = fs::read_dir(root.path.join(FEEDBACK_DIRECTORY))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    assert_eq!(
        files.len(),
        1,
        "repeat recording must not create a second file"
    );
    Ok(())
}

#[test]
fn matching_explicit_judgment_is_idempotent_with_the_derived_class() -> Result<(), String> {
    let root = TempRoot::new("matching-judgment")?;
    let mut explicit = payload("snap-1", None, FeedbackReason::UsefulLimitation);
    explicit.judgment_override = Some(FeedbackJudgment::Useful);
    let first = record(&root.path, explicit, "shared")?;
    let derived = payload("snap-1", None, FeedbackReason::UsefulLimitation);
    let second = record(&root.path, derived, "shared")?;
    assert_eq!(first.status, RecordStatus::Created);
    assert_eq!(second.status, RecordStatus::AlreadyRecorded);
    assert!(first.receipt.judgment_override.is_none());
    let files: Vec<_> = fs::read_dir(root.path.join(FEEDBACK_DIRECTORY))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    assert_eq!(
        files.len(),
        1,
        "repeat recording must not create a second file"
    );
    Ok(())
}

#[test]
fn same_key_with_a_different_payload_is_a_conflict() -> Result<(), String> {
    let root = TempRoot::new("conflict")?;
    let first = payload(
        "snap-1",
        Some("gap:alpha"),
        FeedbackReason::UsefulLimitation,
    );
    record(&root.path, first, "shared")?;
    let mut second = payload(
        "snap-1",
        Some("gap:alpha"),
        FeedbackReason::WrongDiscriminator,
    );
    second.note = None;
    let error = record(&root.path, second, "shared")
        .err()
        .ok_or_else(|| "conflict".to_string())?;
    assert!(error.contains("idempotency conflict"));
    Ok(())
}

#[test]
fn useful_limitation_does_not_require_an_attempt_or_item() -> Result<(), String> {
    let root = TempRoot::new("no-action")?;
    let recorded = record(
        &root.path,
        payload("snap-1", None, FeedbackReason::UsefulLimitation),
        "limit",
    )?;
    assert!(recorded.receipt.identity.canonical_item.is_none());
    assert!(recorded.receipt.identity.attempt_id.is_none());
    assert_eq!(recorded.receipt.judgment(), FeedbackJudgment::Useful);
    assert_eq!(recorded.receipt.reference_state, ReferenceState::Current);
    Ok(())
}

#[test]
fn recording_does_not_mutate_policy_or_gate_artifacts() -> Result<(), String> {
    let root = TempRoot::new("policy")?;
    let before = seed_policy_artifacts(&root.path)?;
    record(
        &root.path,
        payload("snap-1", Some("gap:alpha"), FeedbackReason::FalseActionable),
        "policy-key",
    )?;
    let after = digest_tree(&root.path)?;
    assert_eq!(before, after, "recording must not touch policy artifacts");
    Ok(())
}

#[test]
fn a_later_attempt_does_not_relabel_historical_feedback() -> Result<(), String> {
    let root = TempRoot::new("historical")?;
    let mut stored = payload("snap-1", Some("gap:alpha"), FeedbackReason::TooSlow);
    stored.identity.attempt_id = Some("attempt-a".to_string());
    let recorded = record(&root.path, stored.clone(), "hist")?;
    let mut live = stored.identity.clone();
    live.attempt_id = Some("attempt-b".to_string());
    assert_eq!(
        classify_reference(&recorded.receipt.identity, Some(&live)),
        ReferenceState::Historical
    );
    Ok(())
}

#[test]
fn mismatched_snapshot_stays_visible_and_is_not_current() -> Result<(), String> {
    let stored = ResultIdentity {
        snapshot_id: "snap-old".to_string(),
        canonical_item: Some("gap:alpha".to_string()),
        route_digest: Some("add_missing_test".to_string()),
        attempt_id: None,
        receipt_id: None,
    };
    let live = ResultIdentity {
        snapshot_id: "snap-new".to_string(),
        canonical_item: Some("gap:alpha".to_string()),
        route_digest: Some("add_missing_test".to_string()),
        attempt_id: None,
        receipt_id: None,
    };
    assert_eq!(
        classify_reference(&stored, Some(&live)),
        ReferenceState::Mismatched
    );
    Ok(())
}

#[test]
fn agent_feedback_is_never_counted_as_human_reviewed() -> Result<(), String> {
    let root = TempRoot::new("agent")?;
    let mut agent = payload("snap-1", Some("gap:alpha"), FeedbackReason::WrongTarget);
    agent.actor_kind = ActorKind::Agent;
    record(&root.path, agent, "agent-key")?;
    let mut human = payload(
        "snap-1",
        Some("gap:alpha"),
        FeedbackReason::UsefulActionable,
    );
    human.review_status = ReviewStatus::ReviewedAccepted;
    human.review_actor_kind = Some(ActorKind::Human);
    record(&root.path, human, "human-key")?;
    let (_, join) = export_feedback_join(&ExportFeedbackOptions {
        root: root.path.clone(),
        route_quality: None,
        live_identity: None,
    })?;
    assert_eq!(join["denominators"]["actor_agent_total"], 1);
    assert_eq!(join["denominators"]["reviewed_human_total"], 1);
    assert_eq!(join["denominators"]["unreviewed_total"], 1);
    assert!(join["reviewed_human_useful_rate"].is_null());
    assert_eq!(
        join["denominators"]["rate_eligible_reviewed_human_total"],
        0
    );
    Ok(())
}

#[test]
fn unreviewed_and_missing_feedback_do_not_become_success_rates() -> Result<(), String> {
    let root = TempRoot::new("rates")?;
    record(
        &root.path,
        payload(
            "snap-1",
            Some("gap:alpha"),
            FeedbackReason::UsefulActionable,
        ),
        "unreviewed",
    )?;
    let route_quality = root.path.join("route-quality.json");
    fs::write(
        &route_quality,
        r#"{
              "repair_route_quality_latest": [
                {
                  "repair_kind": "add_missing_test",
                  "repair_kind_attempted": 2,
                  "repair_kind_improved": 1,
                  "sample_canonical_gap_ids": ["gap:other"],
                  "sample_attempt_ids": []
                }
              ]
            }"#,
    )
    .map_err(|error| error.to_string())?;
    let (_, join) = export_feedback_join(&ExportFeedbackOptions {
        root: root.path.clone(),
        route_quality: Some(route_quality),
        live_identity: None,
    })?;
    assert!(join["reviewed_human_useful_rate"].is_null());
    assert_eq!(join["denominators"]["missing_feedback_rows"], 1);
    assert_eq!(join["denominators"]["unmatched_total"], 1);
    assert!(
        join["must_not_infer"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item
                .as_str()
                .is_some_and(|text| text.contains("success percentages"))))
    );
    Ok(())
}

#[test]
fn join_attaches_to_existing_route_quality_rows_without_a_second_ledger() -> Result<(), String> {
    let root = TempRoot::new("join")?;
    record(
        &root.path,
        payload(
            "snap-1",
            Some("gap:alpha"),
            FeedbackReason::UsefulActionable,
        ),
        "join-key",
    )?;
    let route_quality = root.path.join("route-quality.json");
    fs::write(
        &route_quality,
        r#"{
              "repair_route_quality_latest": [
                {
                  "repair_kind": "add_missing_test",
                  "repair_kind_attempted": 4,
                  "repair_kind_improved": 1,
                  "sample_canonical_gap_ids": ["gap:alpha"],
                  "sample_attempt_ids": []
                }
              ]
            }"#,
    )
    .map_err(|error| error.to_string())?;
    let (_, join) = export_feedback_join(&ExportFeedbackOptions {
        root: root.path.clone(),
        route_quality: Some(route_quality),
        live_identity: None,
    })?;
    assert_eq!(join["kind"], "usefulness_feedback_join");
    assert_eq!(join["rows"][0]["objective"]["repair_kind_attempted"], 4);
    assert_eq!(join["rows"][0]["feedback"]["total"], 1);
    assert_eq!(join["unmatched_receipts"].as_array().map(Vec::len), Some(0));
    Ok(())
}

fn reviewed_payload(reason: FeedbackReason) -> FeedbackPayload {
    let mut reviewed = payload("snap-current", Some("gap:alpha"), reason);
    reviewed.review_status = ReviewStatus::ReviewedAccepted;
    reviewed.review_actor_kind = Some(ActorKind::Human);
    reviewed
}

fn rate_rows() -> serde_json::Value {
    serde_json::json!({
        "repair_route_quality_latest": [{
            "repair_kind": "add_missing_test",
            "repair_kind_attempted": 4,
            "repair_kind_improved": 1,
            "sample_canonical_gap_ids": ["gap:alpha"]
        }],
        "language_repair_route_quality_latest": [{
            "repair_kind": "add_missing_test",
            "language": "rust",
            "repair_kind_attempted": 4,
            "repair_kind_improved": 1,
            "sample_canonical_gap_ids": ["gap:alpha"]
        }]
    })
}

#[test]
fn usefulness_rate_requires_a_comparison_and_a_matching_row() -> Result<(), String> {
    let root = TempRoot::new("rate-subject")?;
    let reviewed = reviewed_payload(FeedbackReason::UsefulActionable);
    let live = reviewed.identity.clone();
    let receipt = record(&root.path, reviewed, "reviewed")?.receipt;
    let rows = rate_rows();
    let path = root.path.join("route-quality.json");
    for (label, document, comparison) in [
        ("no comparison", Some(&rows), None),
        ("no route document", None, Some(&live)),
    ] {
        let join = build_join(std::slice::from_ref(&receipt), document, comparison, &path);
        assert!(join["reviewed_human_useful_rate"].is_null(), "{label}");
        assert_eq!(join["denominators"]["reviewed_human_total"], 1, "{label}");
        assert_eq!(
            join["denominators"]["rate_eligible_reviewed_human_total"], 0,
            "{label}"
        );
        assert_eq!(
            join["denominators"]["rate_excluded_reviewed_human_total"], 1,
            "{label}"
        );
    }
    let unrelated_rows = serde_json::json!({
        "repair_route_quality_latest": [{
            "sample_canonical_gap_ids": ["gap:unrelated"]
        }]
    });
    let join = build_join(&[receipt], Some(&unrelated_rows), Some(&live), &path);
    assert!(join["reviewed_human_useful_rate"].is_null());
    assert_eq!(join["denominators"]["unmatched_total"], 1);
    assert_eq!(join["denominators"]["missing_feedback_rows"], 1);
    Ok(())
}

#[test]
fn usefulness_rate_excludes_each_ineligible_review_without_losing_counts() -> Result<(), String> {
    let root = TempRoot::new("rate-exclusions")?;
    let valid = reviewed_payload(FeedbackReason::UsefulActionable);
    let live = valid.identity.clone();
    let mut historical = valid.clone();
    historical.identity.attempt_id = Some("older-attempt".to_string());
    let mut mismatched = valid.clone();
    mismatched.identity.snapshot_id = "older-snapshot".to_string();
    let mut rejected = valid.clone();
    rejected.review_status = ReviewStatus::ReviewedRejected;
    let mut agent_review = valid.clone();
    agent_review.review_actor_kind = Some(ActorKind::Agent);
    let unreviewed = payload(
        "snap-current",
        Some("gap:alpha"),
        FeedbackReason::UsefulActionable,
    );
    let rows = rate_rows();
    for (key, feedback, human_total) in [
        ("historical", historical, 1),
        ("mismatched", mismatched, 1),
        ("rejected", rejected, 1),
        ("agent-review", agent_review, 0),
        ("unreviewed", unreviewed, 0),
    ] {
        let receipt = record(&root.path, feedback, key)?.receipt;
        let join = build_join(&[receipt], Some(&rows), Some(&live), &root.path);
        assert!(join["reviewed_human_useful_rate"].is_null(), "{key}");
        assert_eq!(join["denominators"]["receipts_total"], 1, "{key}");
        assert_eq!(
            join["denominators"]["reviewed_human_total"], human_total,
            "{key}"
        );
        assert_eq!(
            join["denominators"]["rate_eligible_reviewed_human_total"], 0,
            "{key}"
        );
        assert_eq!(join["judgments"]["useful"]["total"], 1, "{key}");
    }
    Ok(())
}

#[test]
fn usefulness_rate_counts_eligible_receipts_once_across_aggregate_rows() -> Result<(), String> {
    let root = TempRoot::new("rate-mixed")?;
    let before_policy = seed_policy_artifacts(&root.path)?;
    let useful = reviewed_payload(FeedbackReason::UsefulActionable);
    let live = useful.identity.clone();
    record(&root.path, useful.clone(), "useful")?;
    record(
        &root.path,
        reviewed_payload(FeedbackReason::WrongTarget),
        "incorrect",
    )?;
    let mut stale = useful.clone();
    stale.identity.snapshot_id = "old-snapshot".to_string();
    record(&root.path, stale, "stale")?;
    let mut historical = useful.clone();
    historical.identity.attempt_id = Some("old-attempt".to_string());
    record(&root.path, historical, "historical")?;
    let mut rejected = useful;
    rejected.review_status = ReviewStatus::ReviewedRejected;
    record(&root.path, rejected, "rejected")?;
    let route_quality = root.path.join("route-quality.json");
    fs::write(&route_quality, rate_rows().to_string()).map_err(|error| error.to_string())?;
    let (rendered, join) = export_feedback_join(&ExportFeedbackOptions {
        root: root.path.clone(),
        route_quality: Some(route_quality),
        live_identity: Some(live),
    })?;
    let parsed: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(parsed, join);
    assert_eq!(join["rate_comparison_provided"], true);
    assert_eq!(join["denominators"]["receipts_total"], 5);
    assert_eq!(join["denominators"]["reviewed_human_total"], 5);
    assert_eq!(
        join["denominators"]["rate_eligible_reviewed_human_total"],
        2
    );
    assert_eq!(
        join["denominators"]["rate_eligible_reviewed_human_useful"],
        1
    );
    assert_eq!(
        join["denominators"]["rate_excluded_reviewed_human_total"],
        3
    );
    assert_eq!(join["reviewed_human_useful_rate"], 0.5);
    assert_eq!(join["denominators"]["historical_total"], 1);
    assert_eq!(join["denominators"]["mismatched_total"], 1);
    assert_eq!(join["rows"].as_array().map(Vec::len), Some(2));
    assert_eq!(join["rows"][0]["objective"]["repair_kind_attempted"], 4);
    assert_eq!(join["rows"][0]["objective"]["repair_kind_improved"], 1);
    assert_eq!(join["rows"][0]["feedback"]["total"], 5);
    assert_eq!(join["rows"][1]["feedback"]["total"], 5);
    assert_eq!(before_policy, digest_tree(&root.path)?);
    Ok(())
}

#[test]
fn usefulness_rate_keeps_a_current_negative_opinion_in_the_denominator() -> Result<(), String> {
    let root = TempRoot::new("rate-negative")?;
    let negative = reviewed_payload(FeedbackReason::WrongDiscriminator);
    let live = negative.identity.clone();
    let receipt = record(&root.path, negative, "negative")?.receipt;
    let join = build_join(&[receipt], Some(&rate_rows()), Some(&live), &root.path);
    assert_eq!(
        join["denominators"]["rate_eligible_reviewed_human_total"],
        1
    );
    assert_eq!(
        join["denominators"]["rate_eligible_reviewed_human_useful"],
        0
    );
    assert_eq!(join["reviewed_human_useful_rate"], 0.0);
    Ok(())
}

#[test]
fn path_escape_and_secret_notes_fail_closed() -> Result<(), String> {
    let root = TempRoot::new("escape")?;
    let mut secret = payload("snap-1", None, FeedbackReason::Other);
    secret.judgment_override = Some(FeedbackJudgment::Unclear);
    secret.note = Some("token ghp_notarealsecretvalue".to_string());
    let error = record(&root.path, secret, "secret")
        .err()
        .ok_or_else(|| "secret note".to_string())?;
    assert!(error.contains("secret pattern"));

    let escaped = record_feedback(&RecordFeedbackOptions {
        root: root.path.clone(),
        payload: payload("snap-1", None, FeedbackReason::UsefulLimitation),
        idempotency_key: Some("../outside".to_string()),
        recorded_at: Some("unix_ms:1".to_string()),
        live_identity: None,
    })
    .err()
    .ok_or_else(|| "escaped key".to_string())?;
    assert!(
        escaped.contains("idempotency-key") || escaped.contains("escaped"),
        "{escaped}"
    );
    Ok(())
}

#[test]
fn oversized_notes_fail_closed() -> Result<(), String> {
    let root = TempRoot::new("oversize")?;
    let mut payload = payload("snap-1", None, FeedbackReason::UnclearExplanation);
    payload.note = Some("n".repeat(FEEDBACK_NOTE_MAX_BYTES + 1));
    let error = record(&root.path, payload, "big")
        .err()
        .ok_or_else(|| "oversize".to_string())?;
    assert!(error.contains("exceeds"));
    Ok(())
}

#[test]
fn leftover_temp_files_are_not_loaded_as_receipts() -> Result<(), String> {
    let root = TempRoot::new("tmp")?;
    record(
        &root.path,
        payload("snap-1", None, FeedbackReason::UsefulLimitation),
        "real",
    )?;
    let directory = root.path.join(FEEDBACK_DIRECTORY);
    fs::write(
        directory.join(".ripr-atomic-interrupted.tmp"),
        "{not-a-receipt",
    )
    .map_err(|error| error.to_string())?;
    let receipts = load_feedback_receipts(&root.path)?;
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].idempotency_key, "real");
    Ok(())
}

#[test]
fn malformed_receipt_fails_closed() -> Result<(), String> {
    let root = TempRoot::new("malformed")?;
    let directory = root.path.join(FEEDBACK_DIRECTORY);
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    fs::write(directory.join("bad.json"), "{\"kind\":\"gate-decision\"}\n")
        .map_err(|error| error.to_string())?;
    let error = record(
        &root.path,
        payload("snap-1", None, FeedbackReason::UsefulLimitation),
        "bad",
    )
    .err()
    .ok_or_else(|| "malformed".to_string())?;
    assert!(
        error.contains("usefulness_feedback_receipt"),
        "recording over a corrupt existing receipt must still fail closed: {error}"
    );
    Ok(())
}

#[test]
fn export_skips_a_malformed_receipt_and_keeps_a_well_formed_one() -> Result<(), String> {
    let root = TempRoot::new("export-skip-malformed")?;
    record(
        &root.path,
        payload("snap-1", None, FeedbackReason::UsefulLimitation),
        "good",
    )?;
    let directory = root.path.join(FEEDBACK_DIRECTORY);
    let bad_path = directory.join("bad.json");
    fs::write(&bad_path, "{not-json").map_err(|error| error.to_string())?;
    let receipts = load_feedback_receipts(&root.path)?;
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].idempotency_key, "good");
    capture_skipped_feedback_receipt_warnings();
    let (rendered, join) = export_feedback_join(&ExportFeedbackOptions {
        root: root.path.clone(),
        route_quality: None,
        live_identity: None,
    })?;
    let warnings = take_skipped_feedback_receipt_warnings();
    let parsed: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(parsed, join);
    assert_eq!(join["kind"], "usefulness_feedback_join");
    assert_eq!(join["denominators"]["receipts_total"], 1);
    assert_eq!(
        warnings.len(),
        1,
        "exactly one skipped-receipt warning, got {warnings:?}"
    );
    let warning = &warnings[0];
    assert!(
        // Windows prints the canonical (verbatim-prefix) spelling of the
        // path, so match the unique scratch directory and file name.
        warning.contains("bad.json")
            && root
                .path
                .file_name()
                .is_some_and(|dir| warning.contains(&dir.to_string_lossy().into_owned())),
        "skip warning must name the skipped file: {warning}"
    );
    assert!(
        warning.contains("parse") && warning.contains("failed"),
        "skip warning must name the parse failure: {warning}"
    );
    Ok(())
}

#[test]
fn production_source_does_not_reach_policy_process_or_network_surfaces() {
    let source = include_str!("../feedback.rs");
    let production = source.split("#[cfg(test)]").next().unwrap_or(source);
    let spawn = concat!("Command", "::", "new");
    let process = concat!("std::", "process");
    let tcp = concat!("Tcp", "Stream");
    let udp = concat!("Udp", "Socket");
    let http = concat!("req", "west");
    for needle in [
        "output::gate",
        "output::suppressions",
        "output::baseline",
        spawn,
        process,
        tcp,
        udp,
        http,
    ] {
        assert!(
            !production.contains(needle),
            "feedback recorder production path contains {needle}"
        );
    }
    assert!(
        production.contains("atomic_file::write"),
        "recording must use the shared atomic writer"
    );
}
