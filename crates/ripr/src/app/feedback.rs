//! Record and join local usefulness-feedback receipts (RIPR-SPEC-0179 / #4585).
//!
//! Recording writes one ignored JSON artifact under `target/ripr/feedback/`.
//! It does not load or mutate diagnostics, classification, baseline,
//! suppressions, gates, or gap closure. Export joins stored receipts onto
//! existing route-quality rows without creating a second attempt ledger.

use crate::atomic_file;
use crate::domain::{
    ActorKind, FEEDBACK_NOTE_MAX_BYTES, FEEDBACK_SCHEMA_VERSION, FeedbackJudgment, FeedbackPayload,
    FeedbackReceipt, ReferenceState, ResultIdentity, classify_reference,
};
use crate::output::feedback::{
    render_join_document, render_receipt_document, rendered_receipt_from_value,
};
use crate::output::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const FEEDBACK_DIRECTORY: &str = "target/ripr/feedback";
const DEFAULT_ROUTE_QUALITY: &str = "target/ripr/reports/route-quality.json";
const MAX_IDEMPOTENCY_KEY_BYTES: usize = 128;

/// Best-effort note redaction patterns. These are not a guarantee of detecting
/// every secret.
const SECRET_PATTERNS: &[&str] = &[
    "akia",
    "begin private key",
    "begin rsa private key",
    "aws_secret_access_key",
    "ghp_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordFeedbackOptions {
    pub root: PathBuf,
    pub payload: FeedbackPayload,
    pub idempotency_key: Option<String>,
    pub recorded_at: Option<String>,
    pub live_identity: Option<ResultIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedFeedback {
    pub status: RecordStatus,
    pub receipt: FeedbackReceipt,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordStatus {
    Created,
    AlreadyRecorded,
}

impl RecordStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::AlreadyRecorded => "already_recorded",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExportFeedbackOptions {
    pub root: PathBuf,
    pub route_quality: Option<PathBuf>,
    pub live_identity: Option<ResultIdentity>,
}

/// Record one local usefulness-feedback receipt.
pub(crate) fn record_feedback(options: &RecordFeedbackOptions) -> Result<RecordedFeedback, String> {
    let payload = options.payload.clone().normalized();
    payload.validate()?;
    check_note_privacy(payload.note.as_deref())?;
    let root = confine_root(&options.root)?;
    let key = resolve_idempotency_key(&payload, options.idempotency_key.as_deref())?;
    let directory = feedback_directory(&root)?;
    let path = receipt_path(&directory, &key)?;
    if let Some(existing) = load_receipt_file(&path)? {
        let existing_payload = FeedbackPayload::from_receipt(&existing).normalized();
        if existing_payload == payload {
            return Ok(RecordedFeedback {
                status: RecordStatus::AlreadyRecorded,
                receipt: existing,
                path,
            });
        }
        return Err(format!(
            "feedback idempotency conflict for key `{key}`: payload differs from the existing receipt"
        ));
    }

    let recorded_at = match &options.recorded_at {
        Some(value) => value.clone(),
        None => unix_ms_now()?,
    };
    let feedback_id = feedback_id_for(&payload, &key);
    let reference_state = classify_reference(&payload.identity, options.live_identity.as_ref());
    let receipt = FeedbackReceipt {
        feedback_id,
        idempotency_key: key,
        identity: payload.identity.clone(),
        actor_kind: payload.actor_kind,
        review_status: payload.review_status,
        review_actor_kind: payload.review_actor_kind,
        reason: payload.reason,
        judgment_override: payload.judgment_override,
        note: payload.note.clone(),
        reference_state,
        recorded_at,
    };
    let rendered = render_receipt_document(&receipt, RecordStatus::Created.as_str())?;
    atomic_file::write(&path, rendered.as_bytes(), "usefulness-feedback receipt")?;
    Ok(RecordedFeedback {
        status: RecordStatus::Created,
        receipt,
        path,
    })
}

/// Load every well-formed receipt under the default feedback directory.
/// Unreadable or malformed `.json` files are skipped; each skipped file and
/// reason is named on stderr. Directory listing failures still abort.
pub(crate) fn load_feedback_receipts(root: &Path) -> Result<Vec<FeedbackReceipt>, String> {
    let root = confine_root(root)?;
    let directory = root.join(FEEDBACK_DIRECTORY);
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut receipts = Vec::new();
    for entry in fs::read_dir(&directory).map_err(|error| {
        format!(
            "read {} failed: {error}; check the directory is readable",
            directory.display()
        )
    })? {
        let entry = entry.map_err(|error| {
            format!(
                "read {} failed: {error}; check the directory is readable",
                directory.display()
            )
        })?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        match load_receipt_file(&path) {
            Ok(Some(receipt)) => receipts.push(receipt),
            Ok(None) => {}
            Err(reason) => report_skipped_feedback_receipt(&path, &reason),
        }
    }
    receipts.sort_by(|left, right| left.feedback_id.cmp(&right.feedback_id));
    Ok(receipts)
}

/// Join local receipts onto existing route-quality rows.
pub(crate) fn export_feedback_join(
    options: &ExportFeedbackOptions,
) -> Result<(String, serde_json::Value), String> {
    let root = confine_root(&options.root)?;
    let receipts = load_feedback_receipts(&root)?;
    let route_quality_path = options
        .route_quality
        .clone()
        .unwrap_or_else(|| root.join(DEFAULT_ROUTE_QUALITY));
    if route_quality_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("feedback export --route-quality must not contain `..`; pass the path without `..` components".to_string());
    }
    let route_quality = load_optional_json(&route_quality_path)?;
    let join = build_join(
        &receipts,
        route_quality.as_ref(),
        options.live_identity.as_ref(),
        &route_quality_path,
    );
    let rendered = render_join_document(&join)?;
    Ok((rendered, join))
}

pub(crate) fn feedback_directory(root: &Path) -> Result<PathBuf, String> {
    let directory = root.join(FEEDBACK_DIRECTORY);
    fs::create_dir_all(&directory)
        .map_err(|error| format!("create {} failed: {error}; check the directory is writable or pass `--root` in a writable location", directory.display()))?;
    Ok(directory)
}

fn confine_root(root: &Path) -> Result<PathBuf, String> {
    if root.as_os_str().is_empty() {
        return Err(
            "feedback --root must be a non-empty directory; pass `--root <dir>`".to_string(),
        );
    }
    if root
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(
            "feedback --root must not contain `..`; pass the directory without `..` components"
                .to_string(),
        );
    }
    if !root.exists() {
        fs::create_dir_all(root)
            .map_err(|error| format!("create {} failed: {error}; check the parent directory is writable or pass another `--root`", root.display()))?;
    }
    fs::canonicalize(root)
        .map_err(|error| format!("canonicalize {} failed: {error}; check the path is accessible or pass another `--root`", root.display()))
}

fn receipt_path(directory: &Path, key: &str) -> Result<PathBuf, String> {
    if key
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'))
    {
        return Err(
            "feedback --idempotency-key may contain only ASCII letters, digits, `.`, `_`, and `-`; pass a key made of those characters"
                .to_string(),
        );
    }
    let path = directory.join(format!("{key}.json"));
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("feedback receipt path escaped the feedback directory".to_string());
    }
    Ok(path)
}

fn resolve_idempotency_key(
    payload: &FeedbackPayload,
    explicit: Option<&str>,
) -> Result<String, String> {
    if let Some(key) = explicit {
        if key.trim().is_empty() {
            return Err("feedback --idempotency-key requires a non-empty value; pass a key or omit the flag to use the automatic one".to_string());
        }
        if key.len() > MAX_IDEMPOTENCY_KEY_BYTES {
            return Err(format!(
                "feedback --idempotency-key exceeds {MAX_IDEMPOTENCY_KEY_BYTES} bytes; pass a shorter key"
            ));
        }
        return Ok(key.to_string());
    }
    Ok(format!("auto-{}", short_digest(&payload.canonical_bytes())))
}

fn feedback_id_for(payload: &FeedbackPayload, key: &str) -> String {
    format!(
        "fb-{}",
        short_digest(&format!("{key}\n{}", payload.canonical_bytes()))
    )
}

fn short_digest(bytes: &str) -> String {
    let digest = Sha256::digest(bytes.as_bytes());
    digest
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn unix_ms_now() -> Result<String, String> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("clock error: {error}"))?
        .as_millis();
    Ok(format!("unix_ms:{ms}"))
}

fn check_note_privacy(note: Option<&str>) -> Result<(), String> {
    let Some(note) = note else {
        return Ok(());
    };
    if note.len() > FEEDBACK_NOTE_MAX_BYTES {
        return Err(format!(
            "feedback --note exceeds {FEEDBACK_NOTE_MAX_BYTES} bytes; pass a shorter note"
        ));
    }
    let lowered = note.to_ascii_lowercase();
    for pattern in SECRET_PATTERNS {
        if lowered.contains(pattern) {
            return Err(
                "feedback --note matches a known secret pattern; omit credentials and retry"
                    .to_string(),
            );
        }
    }
    Ok(())
}

fn load_receipt_file(path: &Path) -> Result<Option<FeedbackReceipt>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|error| {
        format!(
            "read {} failed: {error}; check the file is readable",
            path.display()
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "parse {} failed: {error}; fix the JSON or delete the file",
            path.display()
        )
    })?;
    Ok(Some(rendered_receipt_from_value(&value)?))
}

fn skipped_feedback_receipt_warning(path: &Path, reason: &str) -> String {
    format!(
        "ripr: skipping feedback receipt {}: {reason}",
        path.display()
    )
}

fn report_skipped_feedback_receipt(path: &Path, reason: &str) {
    let warning = skipped_feedback_receipt_warning(path, reason);
    eprintln!("{warning}");
    SKIPPED_FEEDBACK_RECEIPT_WARNINGS.with(|cell| {
        if let Some(buf) = cell.borrow_mut().as_mut() {
            buf.push(warning);
        }
    });
}

thread_local! {
    static SKIPPED_FEEDBACK_RECEIPT_WARNINGS: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

fn load_optional_json(path: &Path) -> Result<Option<serde_json::Value>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|error| {
        format!(
            "read {} failed: {error}; check the file is readable",
            path.display()
        )
    })?;
    let value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "parse {} failed: {error}; fix the JSON or delete the file",
            path.display()
        )
    })?;
    Ok(Some(value))
}

fn build_join(
    receipts: &[FeedbackReceipt],
    route_quality: Option<&serde_json::Value>,
    live_identity: Option<&ResultIdentity>,
    route_quality_path: &Path,
) -> serde_json::Value {
    let rows = route_quality_rows(route_quality);
    let mut unmatched = Vec::new();
    let mut row_feedback: Vec<Vec<&FeedbackReceipt>> = vec![Vec::new(); rows.len()];
    let mut rate_eligible_reviewed_human_total = 0usize;
    let mut rate_eligible_reviewed_human_useful = 0usize;
    for receipt in receipts {
        let mut matched = false;
        for (index, row) in rows.iter().enumerate() {
            if receipt_matches_row(receipt, row) {
                row_feedback[index].push(receipt);
                matched = true;
            }
        }
        if !matched {
            unmatched.push(receipt);
        }
        // A receipt can appear in several aggregate rows, but contributes at
        // most once to this receipt-based rate. Raw counts below retain every
        // opinion, including rejected, unmatched, and historical feedback.
        // No comparison subject is not evidence of staleness, but it also
        // cannot establish eligibility for a current-result usefulness rate.
        if matched
            && receipt.review_status == crate::domain::ReviewStatus::ReviewedAccepted
            && receipt.review_actor_kind == Some(ActorKind::Human)
            && live_identity.is_some_and(|live| {
                classify_reference(&receipt.identity, Some(live)) == ReferenceState::Current
            })
        {
            rate_eligible_reviewed_human_total += 1;
            if receipt.judgment() == FeedbackJudgment::Useful {
                rate_eligible_reviewed_human_useful += 1;
            }
        }
    }

    let mut row_values = Vec::new();
    let mut missing_feedback_rows = 0usize;
    for (row, attached) in rows.iter().zip(row_feedback.iter()) {
        if attached.is_empty() {
            missing_feedback_rows += 1;
        }
        row_values.push(serde_json::json!({
            "repair_kind": row.repair_kind,
            "language": row.language,
            "objective": {
                "repair_kind_attempted": row.attempted,
                "repair_kind_improved": row.improved,
            },
            "feedback": feedback_counts(attached, live_identity),
        }));
    }

    let reviewed_human_total = count_reviewed_human(receipts);
    let reviewed_human_useful_rate = if rate_eligible_reviewed_human_total == 0 {
        serde_json::Value::Null
    } else {
        serde_json::json!(
            rate_eligible_reviewed_human_useful as f64 / rate_eligible_reviewed_human_total as f64
        )
    };

    serde_json::json!({
        "schema_version": FEEDBACK_SCHEMA_VERSION,
        "kind": "usefulness_feedback_join",
        "status": "advisory",
        "route_quality_path": crate::output::path::display_path(route_quality_path),
        "route_quality_present": route_quality.is_some(),
        "rate_comparison_provided": live_identity.is_some(),
        "must_not_infer": [
            "helpful feedback does not establish correctness",
            "a negative opinion does not automatically establish a false positive",
            "silence and absent feedback are not votes",
            "unreviewed agent feedback is not human-approved",
            "unreviewed, stale, unmatched, and missing-feedback states are not success percentages",
            "recording feedback does not change diagnostics, classification, baseline, suppressions, gates, or gap closure"
        ],
        "denominators": {
            "receipts_total": receipts.len(),
            "reviewed_total": receipts.iter().filter(|receipt| receipt.review_status.is_reviewed()).count(),
            "reviewed_human_total": reviewed_human_total,
            "rate_eligible_reviewed_human_total": rate_eligible_reviewed_human_total,
            "rate_eligible_reviewed_human_useful": rate_eligible_reviewed_human_useful,
            "rate_excluded_reviewed_human_total": reviewed_human_total - rate_eligible_reviewed_human_total,
            "unreviewed_total": receipts.iter().filter(|receipt| !receipt.review_status.is_reviewed()).count(),
            "actor_agent_total": receipts.iter().filter(|receipt| receipt.actor_kind == ActorKind::Agent).count(),
            "unmatched_total": unmatched.len(),
            "historical_total": receipts.iter().filter(|receipt| classify_reference(&receipt.identity, live_identity) == ReferenceState::Historical).count(),
            "mismatched_total": receipts.iter().filter(|receipt| classify_reference(&receipt.identity, live_identity) == ReferenceState::Mismatched).count(),
            "missing_feedback_rows": missing_feedback_rows
        },
        "reviewed_human_useful_rate": reviewed_human_useful_rate,
        "judgments": {
            "useful": judgment_counts(receipts, FeedbackJudgment::Useful),
            "incorrect": judgment_counts(receipts, FeedbackJudgment::Incorrect),
            "unclear": judgment_counts(receipts, FeedbackJudgment::Unclear),
            "expensive": judgment_counts(receipts, FeedbackJudgment::Expensive),
            "intentional_no_action": judgment_counts(receipts, FeedbackJudgment::IntentionalNoAction)
        },
        "rows": row_values,
        "unmatched_receipts": unmatched.iter().map(|receipt| serde_json::json!({
            "feedback_id": receipt.feedback_id,
            "idempotency_key": receipt.idempotency_key,
            "snapshot_id": receipt.identity.snapshot_id,
            "canonical_item": receipt.identity.canonical_item,
            "reason": receipt.reason.as_str(),
            "judgment": receipt.judgment().as_str(),
            "actor_kind": receipt.actor_kind.as_str(),
            "review_status": receipt.review_status.as_str(),
        })).collect::<Vec<_>>(),
        "sample_feedback_ids": receipts.iter().take(8).map(|receipt| receipt.feedback_id.clone()).collect::<Vec<_>>(),
    })
}

struct RouteQualityRow {
    repair_kind: Option<String>,
    language: Option<String>,
    attempted: i64,
    improved: i64,
    sample_canonical_gap_ids: Vec<String>,
    sample_attempt_ids: Vec<String>,
}

fn route_quality_rows(route_quality: Option<&serde_json::Value>) -> Vec<RouteQualityRow> {
    let Some(document) = route_quality else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for key in [
        "repair_route_quality_latest",
        "language_repair_route_quality_latest",
    ] {
        let Some(array) = document.get(key).and_then(|value| value.as_array()) else {
            continue;
        };
        for value in array {
            rows.push(RouteQualityRow {
                repair_kind: value
                    .get("repair_kind")
                    .and_then(|item| item.as_str())
                    .map(str::to_string),
                language: value
                    .get("language")
                    .and_then(|item| item.as_str())
                    .map(str::to_string),
                attempted: value
                    .get("repair_kind_attempted")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                improved: value
                    .get("repair_kind_improved")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                sample_canonical_gap_ids: string_array(value.get("sample_canonical_gap_ids")),
                sample_attempt_ids: string_array(value.get("sample_attempt_ids")),
            });
        }
    }
    rows
}

fn string_array(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(|item| item.as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect()
}

fn receipt_matches_row(receipt: &FeedbackReceipt, row: &RouteQualityRow) -> bool {
    if let Some(item) = &receipt.identity.canonical_item
        && row
            .sample_canonical_gap_ids
            .iter()
            .any(|candidate| candidate == item)
    {
        return true;
    }
    if let Some(attempt) = &receipt.identity.attempt_id
        && row
            .sample_attempt_ids
            .iter()
            .any(|candidate| candidate == attempt)
    {
        return true;
    }
    // Repair-kind / route-digest coincidence is not identity: many rows share
    // a kind. Unmatched receipts stay unmatched rather than attaching to every
    // similarly named route.
    false
}

fn feedback_counts(
    receipts: &[&FeedbackReceipt],
    live_identity: Option<&ResultIdentity>,
) -> serde_json::Value {
    serde_json::json!({
        "total": receipts.len(),
        "reviewed": receipts.iter().filter(|receipt| receipt.review_status.is_reviewed()).count(),
        "reviewed_human": receipts.iter().filter(|receipt| is_reviewed_human(receipt)).count(),
        "unreviewed": receipts.iter().filter(|receipt| !receipt.review_status.is_reviewed()).count(),
        "useful": receipts.iter().filter(|receipt| receipt.judgment() == FeedbackJudgment::Useful).count(),
        "incorrect": receipts.iter().filter(|receipt| receipt.judgment() == FeedbackJudgment::Incorrect).count(),
        "unclear": receipts.iter().filter(|receipt| receipt.judgment() == FeedbackJudgment::Unclear).count(),
        "expensive": receipts.iter().filter(|receipt| receipt.judgment() == FeedbackJudgment::Expensive).count(),
        "intentional_no_action": receipts.iter().filter(|receipt| receipt.judgment() == FeedbackJudgment::IntentionalNoAction).count(),
        "historical": receipts.iter().filter(|receipt| classify_reference(&receipt.identity, live_identity) == ReferenceState::Historical).count(),
        "mismatched": receipts.iter().filter(|receipt| classify_reference(&receipt.identity, live_identity) == ReferenceState::Mismatched).count(),
        "sample_feedback_ids": receipts.iter().take(3).map(|receipt| receipt.feedback_id.clone()).collect::<Vec<_>>(),
    })
}

fn judgment_counts(receipts: &[FeedbackReceipt], judgment: FeedbackJudgment) -> serde_json::Value {
    let matching: Vec<&FeedbackReceipt> = receipts
        .iter()
        .filter(|receipt| receipt.judgment() == judgment)
        .collect();
    serde_json::json!({
        "total": matching.len(),
        "reviewed": matching.iter().filter(|receipt| receipt.review_status.is_reviewed()).count(),
        "reviewed_human": matching.iter().filter(|receipt| is_reviewed_human(receipt)).count(),
        "unreviewed": matching.iter().filter(|receipt| !receipt.review_status.is_reviewed()).count(),
    })
}

fn is_reviewed_human(receipt: &FeedbackReceipt) -> bool {
    receipt.review_status.is_reviewed() && receipt.review_actor_kind == Some(ActorKind::Human)
}

fn count_reviewed_human(receipts: &[FeedbackReceipt]) -> usize {
    receipts
        .iter()
        .filter(|receipt| is_reviewed_human(receipt))
        .count()
}

pub(crate) fn record_result_json(recorded: &RecordedFeedback) -> Result<String, String> {
    let mut document = render_receipt_document(&recorded.receipt, recorded.status.as_str())?;
    let mut value: serde_json::Value = serde_json::from_str(&document)
        .map_err(|error| format!("parse recorded feedback JSON failed: {error}; this is a ripr bug, report it with the command you ran"))?;
    value["path"] = serde_json::json!(crate::output::path::display_path(&recorded.path));
    document = json::render_pretty_with_newline(&value, "usefulness-feedback receipt")?;
    Ok(document)
}

#[cfg(test)]
mod tests;
