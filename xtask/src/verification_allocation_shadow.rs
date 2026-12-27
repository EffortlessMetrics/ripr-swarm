//! In-memory full-verification shadow runner skeleton (#4705, VA02).
//!
//! Records a #4704 allocation recommendation for each governed manifest subject in
//! an in-memory journal before running the manifest's full verification command,
//! then retains both in one receipt. Does not admit rules, reduce work, or emit
//! savings claims.
//!
//! Known limits (unwired slice; no caller). Recommendation commitment is durable
//! when `VerificationAllocationShadowRunOptionsV1::journal_path` is set; the
//! in-memory sink remains for tests that do not need recovery. Command authority is
//! checked inside the execution loop, not preflighted. Manifest, repository and
//! tool identity are caller-declared, not bound to a trusted current authority.
//! These must be repaired before the wiring leaf: #13528 (preflight),
//! #13529 (trusted identity).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "policy:4705: shadow runner surface lands before reporting leaf wiring"
    )
)]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::verification_allocation_policy::{
    VERIFICATION_ALLOCATION_POLICY_CLAIM_BOUNDARY, VerificationAllocationActionV1,
    VerificationAllocationDecisionV1, VerificationAllocationPolicyV1,
    VerificationAllocationSubjectEvidenceV1, recommend_action, resolve_admitted_rule,
    validate_policy,
};

pub(crate) const VERIFICATION_ALLOCATION_SHADOW_SCHEMA_VERSION: &str =
    "verification_allocation_shadow.v1";

pub(crate) const VERIFICATION_ALLOCATION_SHADOW_CLAIM_BOUNDARY: &str = "Shadow execution only: \
 recommendation is committed before the unchanged full verification command runs; this slice \
 does not judge recommendations, admit policy rules, or claim verification savings.";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShadowTerminalStateV1 {
    Clean,
    ProductFailure,
    TestFailure,
    BuildFailure,
    Timeout,
    Cancelled,
    InfrastructureFailure,
    Inconclusive,
    Equivalent,
    SetupFailure,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShadowCleanupDispositionV1 {
    Clean,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowSubjectManifestEntryV1 {
    pub subject_id: String,
    pub full_verification_command: String,
    pub evidence: VerificationAllocationSubjectEvidenceV1,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VerificationAllocationShadowManifestV1 {
    pub manifest_id: String,
    pub repository_identity: String,
    pub base_revision: String,
    pub head_revision: String,
    pub tree_identity: String,
    pub portable_root_identity: String,
    pub execution_root_identity: String,
    pub policy: VerificationAllocationPolicyV1,
    pub subjects: Vec<ShadowSubjectManifestEntryV1>,
    pub tool_identity: String,
    pub environment_class: String,
    pub working_directory: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommittedRecommendationV1 {
    pub sequence: u64,
    pub decision: VerificationAllocationDecisionV1,
    pub decision_digest: String,
    pub commitment_digest: String,
    pub committed_before_execution: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShadowCommandTerminationV1 {
    Exited { code: i32 },
    Cancelled,
    TimedOut,
    Signalled { signal: i32 },
    SpawnFailed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShadowTerminalObservationV1 {
    Clean,
    Equivalent,
    ProductFailure,
    TestFailure,
    BuildFailure,
    SetupFailure,
    Inconclusive,
}

pub(crate) const SHADOW_DETAIL_MAX_CHARS: usize = 512;
pub(crate) const SHADOW_OUTPUT_EXCERPT_MAX_CHARS: usize = 240;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowBoundedTextV1 {
    pub text: String,
    pub truncated: bool,
    pub original_char_count: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowStreamCaptureV1 {
    pub identity_digest: String,
    pub excerpt: ShadowBoundedTextV1,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowCommandOutputV1 {
    pub stdout: ShadowStreamCaptureV1,
    pub stderr: ShadowStreamCaptureV1,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowObservedExecutionV1 {
    pub argv: Vec<String>,
    pub working_directory: String,
    pub environment_class: String,
    pub tool_identity: String,
    pub environment_identity_digest: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FullVerificationExecutionV1 {
    pub declared_command_line: String,
    pub observed: ShadowObservedExecutionV1,
    pub termination: ShadowCommandTerminationV1,
    pub terminal_observation: ShadowTerminalObservationV1,
    pub terminal_state: ShadowTerminalStateV1,
    pub detail: ShadowBoundedTextV1,
    pub output: ShadowCommandOutputV1,
    pub elapsed_ms: u64,
    pub retry_attempt: u32,
    pub first_attempt_retained: bool,
    pub first_attempt_termination: Option<ShadowCommandTerminationV1>,
    pub first_attempt_detail: ShadowBoundedTextV1,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowSubjectReceiptV1 {
    pub subject_id: String,
    pub recommendation: CommittedRecommendationV1,
    pub full_verification: FullVerificationExecutionV1,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadowCleanupRecordV1 {
    pub disposition: ShadowCleanupDispositionV1,
    pub detail: String,
    pub owned_residue: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VerificationAllocationShadowReceiptV1 {
    pub schema_version: String,
    pub manifest_id: String,
    pub manifest_digest: String,
    pub repository_identity: String,
    pub base_revision: String,
    pub head_revision: String,
    pub tree_identity: String,
    pub portable_root_identity: String,
    pub execution_root_identity: String,
    pub policy_generation: u64,
    pub policy_semantic_digest: String,
    pub subjects: Vec<ShadowSubjectReceiptV1>,
    pub cleanup: ShadowCleanupRecordV1,
    pub claim_boundary: String,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ShadowCommandObservationV1 {
    pub termination: ShadowCommandTerminationV1,
    pub terminal_observation: ShadowTerminalObservationV1,
    pub detail: String,
    pub elapsed_ms: u64,
    pub observed: ShadowObservedExecutionV1,
    pub output: ShadowCommandOutputV1,
}

pub(crate) const DURABLE_RECOMMENDATION_JOURNAL_SCHEMA_VERSION: &str =
    "durable_recommendation_journal.v1";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DurableRecommendationRecordV1 {
    pub sequence: u64,
    pub subject_id: String,
    pub command_line: String,
    pub decision: VerificationAllocationDecisionV1,
    pub decision_digest: String,
    pub commitment_digest: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DurableRecommendationJournalFileV1 {
    pub schema_version: String,
    pub records: Vec<DurableRecommendationRecordV1>,
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct RecommendationCommitmentMaterialV1<'a> {
    schema_version: &'static str,
    decision_digest: &'a str,
    subject_id: &'a str,
    command_line: &'a str,
    recommended_action: VerificationAllocationActionV1,
}

pub(crate) fn recommendation_commitment_digest(
    decision_digest: &str,
    decision: &VerificationAllocationDecisionV1,
    command_line: &str,
) -> String {
    let material = RecommendationCommitmentMaterialV1 {
        schema_version: "recommendation_commitment_material.v1",
        decision_digest,
        subject_id: &decision.subject_id,
        command_line,
        recommended_action: decision.recommended_action,
    };
    let bytes = serde_json::to_vec(&material).unwrap_or_default();
    crate::verification_allocation_policy::sha256_hex(&bytes)
}

fn validate_durable_records(records: &[DurableRecommendationRecordV1]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for record in records {
        if record.subject_id != record.decision.subject_id {
            return Err(format!(
                "journal record sequence {} subject_id does not match embedded decision",
                record.sequence
            ));
        }
        let expected_decision_digest = decision_digest(&record.decision);
        if record.decision_digest != expected_decision_digest {
            return Err(format!(
                "journal record sequence {} decision_digest does not match decision payload",
                record.sequence
            ));
        }
        let expected_commitment = recommendation_commitment_digest(
            &record.decision_digest,
            &record.decision,
            &record.command_line,
        );
        if record.commitment_digest != expected_commitment {
            return Err(format!(
                "journal record sequence {} commitment_digest does not match bound identity",
                record.sequence
            ));
        }
        if !seen.insert(record.sequence) {
            return Err(format!(
                "journal record sequence {} is duplicated",
                record.sequence
            ));
        }
    }
    Ok(())
}

pub(crate) trait RecommendationCommitSink {
    fn commit_recommendation(
        &mut self,
        sequence: u64,
        decision: &VerificationAllocationDecisionV1,
        decision_digest: &str,
        command_line: &str,
    ) -> Result<String, String>;

    fn committed_count(&self) -> usize;
}

pub(crate) trait ShadowCleanupObserver {
    fn observe_cleanup(&self) -> ShadowCleanupRecordV1;
}

#[derive(Default)]
pub(crate) struct InMemoryRecommendationJournal {
    pub committed_digests: Vec<String>,
}

impl RecommendationCommitSink for InMemoryRecommendationJournal {
    fn commit_recommendation(
        &mut self,
        _sequence: u64,
        decision: &VerificationAllocationDecisionV1,
        decision_digest: &str,
        command_line: &str,
    ) -> Result<String, String> {
        let commitment_digest =
            recommendation_commitment_digest(decision_digest, decision, command_line);
        self.committed_digests.push(commitment_digest.clone());
        Ok(commitment_digest)
    }

    fn committed_count(&self) -> usize {
        self.committed_digests.len()
    }
}

pub(crate) struct DurableRecommendationJournal {
    path: PathBuf,
    records: Vec<DurableRecommendationRecordV1>,
}

impl DurableRecommendationJournal {
    pub(crate) fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let records = if path.exists() {
            let bytes = fs::read(&path).map_err(|error| {
                format!("read recommendation journal `{}`: {error}", path.display())
            })?;
            let file: DurableRecommendationJournalFileV1 =
                serde_json::from_slice(&bytes).map_err(|error| {
                    format!("parse recommendation journal `{}`: {error}", path.display())
                })?;
            if file.schema_version != DURABLE_RECOMMENDATION_JOURNAL_SCHEMA_VERSION {
                return Err(format!(
                    "recommendation journal schema_version must be {DURABLE_RECOMMENDATION_JOURNAL_SCHEMA_VERSION}"
                ));
            }
            validate_durable_records(&file.records)?;
            file.records
        } else {
            Vec::new()
        };
        Ok(Self { path, records })
    }

    pub(crate) fn recover_record(&self, sequence: u64) -> Option<&DurableRecommendationRecordV1> {
        self.records
            .iter()
            .find(|record| record.sequence == sequence)
    }

    fn persist(&self) -> Result<(), String> {
        let file = DurableRecommendationJournalFileV1 {
            schema_version: DURABLE_RECOMMENDATION_JOURNAL_SCHEMA_VERSION.to_string(),
            records: self.records.clone(),
        };
        let bytes = serde_json::to_vec(&file)
            .map_err(|error| format!("serialize recommendation journal: {error}"))?;
        durable_atomic_write(&self.path, &bytes)
    }

    fn record_matches_identity(
        record: &DurableRecommendationRecordV1,
        sequence: u64,
        decision: &VerificationAllocationDecisionV1,
        decision_digest: &str,
        command_line: &str,
        commitment_digest: &str,
    ) -> bool {
        record.sequence == sequence
            && record.subject_id == decision.subject_id
            && record.command_line == command_line
            && record.decision_digest == decision_digest
            && record.commitment_digest == commitment_digest
    }
}

impl RecommendationCommitSink for DurableRecommendationJournal {
    fn commit_recommendation(
        &mut self,
        sequence: u64,
        decision: &VerificationAllocationDecisionV1,
        decision_digest: &str,
        command_line: &str,
    ) -> Result<String, String> {
        let commitment_digest =
            recommendation_commitment_digest(decision_digest, decision, command_line);
        if let Some(existing) = self.recover_record(sequence) {
            if Self::record_matches_identity(
                existing,
                sequence,
                decision,
                decision_digest,
                command_line,
                &commitment_digest,
            ) {
                return Ok(existing.commitment_digest.clone());
            }
            return Err(format!(
                "recommendation journal sequence {sequence} already bound to a different identity"
            ));
        }
        self.records.push(DurableRecommendationRecordV1 {
            sequence,
            subject_id: decision.subject_id.clone(),
            command_line: command_line.to_string(),
            decision: decision.clone(),
            decision_digest: decision_digest.to_string(),
            commitment_digest: commitment_digest.clone(),
        });
        match self.persist() {
            Ok(()) => Ok(commitment_digest),
            Err(error) => {
                self.records.pop();
                Err(error)
            }
        }
    }

    fn committed_count(&self) -> usize {
        self.records.len()
    }
}

static DURABLE_ATOMIC_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn durable_atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "create recommendation journal directory `{}`: {error}",
                parent.display()
            )
        })?;
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let counter = DURABLE_ATOMIC_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = if let Some(parent) = path.parent() {
        parent.join(format!(
            ".{}.{}.{}.{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("journal"),
            std::process::id(),
            counter,
            nonce
        ))
    } else {
        PathBuf::from(format!(
            ".{}.{}.{}.{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("journal"),
            std::process::id(),
            counter,
            nonce
        ))
    };
    let write_result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("create temp journal `{}`: {error}", temp.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("write temp journal `{}`: {error}", temp.display()))?;
        file.sync_all()
            .map_err(|error| format!("sync temp journal `{}`: {error}", temp.display()))?;
        fs::rename(&temp, path).map_err(|error| {
            format!(
                "publish recommendation journal `{}`: {error}",
                path.display()
            )
        })
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }

    #[cfg(unix)]
    {
        let sync_parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        if let Ok(dir) = fs::File::open(&sync_parent) {
            let _ = dir.sync_all();
        }
    }

    Ok(())
}

struct OptionsCleanupObserver<'a> {
    options: &'a VerificationAllocationShadowRunOptionsV1,
}

impl ShadowCleanupObserver for OptionsCleanupObserver<'_> {
    fn observe_cleanup(&self) -> ShadowCleanupRecordV1 {
        if self.options.cleanup_succeeds {
            ShadowCleanupRecordV1 {
                disposition: ShadowCleanupDispositionV1::Clean,
                detail: "cleanup_ok".to_string(),
                owned_residue: Vec::new(),
            }
        } else {
            ShadowCleanupRecordV1 {
                disposition: ShadowCleanupDispositionV1::Failed,
                detail: "cleanup_failed".to_string(),
                owned_residue: self.options.cleanup_residue.clone(),
            }
        }
    }
}

pub(crate) trait ShadowCommandAdapter {
    fn run(
        &self,
        command: &str,
        cwd: &str,
        tool_identity: &str,
        environment_class: &str,
    ) -> ShadowCommandObservationV1;
}

#[derive(Clone, Debug)]
pub(crate) struct VerificationAllocationShadowRunOptionsV1 {
    pub expected_tool_identity: String,
    pub cleanup_succeeds: bool,
    pub cleanup_residue: Vec<String>,
    pub journal_path: Option<PathBuf>,
}

impl Default for VerificationAllocationShadowRunOptionsV1 {
    fn default() -> Self {
        Self {
            expected_tool_identity: String::new(),
            cleanup_succeeds: true,
            cleanup_residue: Vec::new(),
            journal_path: None,
        }
    }
}

pub(crate) fn manifest_semantic_digest(
    manifest: &VerificationAllocationShadowManifestV1,
) -> String {
    let mut clone = manifest.clone();
    clone.policy.semantic_digest = String::new();
    let bytes = serde_json::to_vec(&clone).unwrap_or_default();
    crate::verification_allocation_policy::sha256_hex(&bytes)
}

pub(crate) fn decision_digest(decision: &VerificationAllocationDecisionV1) -> String {
    let bytes = serde_json::to_vec(decision).unwrap_or_default();
    crate::verification_allocation_policy::sha256_hex(&bytes)
}

pub(crate) fn bound_shadow_text(value: &str, max_chars: usize) -> ShadowBoundedTextV1 {
    let original_char_count = value.chars().count();
    let mut chars = value.chars();
    let text: String = chars.by_ref().take(max_chars).collect();
    ShadowBoundedTextV1 {
        truncated: chars.next().is_some(),
        text,
        original_char_count,
    }
}

pub(crate) fn shadow_stream_capture(stream: &str) -> ShadowStreamCaptureV1 {
    let identity_digest = crate::verification_allocation_policy::sha256_hex(stream.as_bytes());
    ShadowStreamCaptureV1 {
        identity_digest,
        excerpt: bound_shadow_text(stream, SHADOW_OUTPUT_EXCERPT_MAX_CHARS),
    }
}

pub(crate) fn shadow_command_output(stdout: &str, stderr: &str) -> ShadowCommandOutputV1 {
    ShadowCommandOutputV1 {
        stdout: shadow_stream_capture(stdout),
        stderr: shadow_stream_capture(stderr),
    }
}

pub(crate) fn observed_execution_identity(
    argv: Vec<String>,
    cwd: &str,
    tool_identity: &str,
    environment_class: &str,
    environment_material: &str,
) -> ShadowObservedExecutionV1 {
    ShadowObservedExecutionV1 {
        argv,
        working_directory: cwd.to_string(),
        environment_class: environment_class.to_string(),
        tool_identity: tool_identity.to_string(),
        environment_identity_digest: crate::verification_allocation_policy::sha256_hex(
            environment_material.as_bytes(),
        ),
    }
}

pub(crate) fn classify_terminal_state(
    observation: ShadowTerminalObservationV1,
    termination: &ShadowCommandTerminationV1,
) -> ShadowTerminalStateV1 {
    match termination {
        ShadowCommandTerminationV1::TimedOut => ShadowTerminalStateV1::Timeout,
        ShadowCommandTerminationV1::Cancelled => ShadowTerminalStateV1::Cancelled,
        ShadowCommandTerminationV1::SpawnFailed => ShadowTerminalStateV1::InfrastructureFailure,
        ShadowCommandTerminationV1::Signalled { .. } => {
            ShadowTerminalStateV1::InfrastructureFailure
        }
        ShadowCommandTerminationV1::Exited { code: 0 } => match observation {
            ShadowTerminalObservationV1::Equivalent => ShadowTerminalStateV1::Equivalent,
            ShadowTerminalObservationV1::Clean => ShadowTerminalStateV1::Clean,
            ShadowTerminalObservationV1::Inconclusive => ShadowTerminalStateV1::Inconclusive,
            ShadowTerminalObservationV1::ProductFailure
            | ShadowTerminalObservationV1::TestFailure
            | ShadowTerminalObservationV1::BuildFailure
            | ShadowTerminalObservationV1::SetupFailure => ShadowTerminalStateV1::Inconclusive,
        },
        ShadowCommandTerminationV1::Exited { code: _ } => match observation {
            ShadowTerminalObservationV1::BuildFailure => ShadowTerminalStateV1::BuildFailure,
            ShadowTerminalObservationV1::TestFailure => ShadowTerminalStateV1::TestFailure,
            ShadowTerminalObservationV1::ProductFailure => ShadowTerminalStateV1::ProductFailure,
            ShadowTerminalObservationV1::SetupFailure => ShadowTerminalStateV1::SetupFailure,
            ShadowTerminalObservationV1::Inconclusive => ShadowTerminalStateV1::Inconclusive,
            ShadowTerminalObservationV1::Clean | ShadowTerminalObservationV1::Equivalent => {
                ShadowTerminalStateV1::Inconclusive
            }
        },
    }
}

pub(crate) fn termination_succeeded(termination: &ShadowCommandTerminationV1) -> bool {
    matches!(termination, ShadowCommandTerminationV1::Exited { code: 0 })
}

fn apply_same_command_retry<A: ShadowCommandAdapter>(
    mut execution: FullVerificationExecutionV1,
    adapter: &A,
    command_line: &str,
    working_directory: &str,
    tool_identity: &str,
    environment_class: &str,
) -> FullVerificationExecutionV1 {
    let first = execution.clone();
    let retry_observation = adapter.run(
        command_line,
        working_directory,
        tool_identity,
        environment_class,
    );
    execution.first_attempt_retained = true;
    execution.first_attempt_termination = Some(first.termination.clone());
    execution.first_attempt_detail = first.detail.clone();
    execution.retry_attempt = 1;
    execution.observed = retry_observation.observed.clone();
    execution.termination = retry_observation.termination.clone();
    execution.terminal_observation = retry_observation.terminal_observation;
    execution.detail = bound_shadow_text(&retry_observation.detail, SHADOW_DETAIL_MAX_CHARS);
    execution.output = retry_observation.output.clone();
    execution.elapsed_ms = first
        .elapsed_ms
        .saturating_add(retry_observation.elapsed_ms);
    execution.terminal_state = classify_terminal_state(
        retry_observation.terminal_observation,
        &retry_observation.termination,
    );
    execution
}

fn execution_from_observation(
    declared_command_line: &str,
    observation: &ShadowCommandObservationV1,
) -> FullVerificationExecutionV1 {
    FullVerificationExecutionV1 {
        declared_command_line: declared_command_line.to_string(),
        observed: observation.observed.clone(),
        termination: observation.termination.clone(),
        terminal_observation: observation.terminal_observation,
        terminal_state: classify_terminal_state(
            observation.terminal_observation,
            &observation.termination,
        ),
        detail: bound_shadow_text(&observation.detail, SHADOW_DETAIL_MAX_CHARS),
        output: observation.output.clone(),
        elapsed_ms: observation.elapsed_ms,
        retry_attempt: 0,
        first_attempt_retained: true,
        first_attempt_termination: None,
        first_attempt_detail: ShadowBoundedTextV1 {
            text: String::new(),
            truncated: false,
            original_char_count: 0,
        },
    }
}

pub(crate) fn authoritative_full_verification_command(
    policy: &VerificationAllocationPolicyV1,
    entry: &ShadowSubjectManifestEntryV1,
) -> Result<String, String> {
    let decision = recommend_action(policy, &entry.evidence);
    if let Some(rule) = resolve_admitted_rule(policy, &decision, &entry.evidence)
        && decision.recommended_action == VerificationAllocationActionV1::TargetedPlusAudit
    {
        return Ok(rule.full_audit_command.clone());
    }
    for rule in &policy.rules {
        if entry.full_verification_command.trim() == rule.targeted_command.trim()
            && entry.full_verification_command.trim() != rule.full_audit_command.trim()
        {
            return Err(format!(
                "subject `{}` declares targeted command as full verification",
                entry.subject_id
            ));
        }
    }
    Ok(entry.full_verification_command.clone())
}

fn validate_manifest(manifest: &VerificationAllocationShadowManifestV1) -> Result<(), String> {
    if manifest.manifest_id.trim().is_empty() {
        return Err("manifest_id must be non-empty".to_string());
    }
    if manifest.subjects.is_empty() {
        return Err("manifest must retain at least one governed subject".to_string());
    }
    validate_policy(&manifest.policy)?;
    let mut seen = std::collections::BTreeSet::new();
    for entry in &manifest.subjects {
        if entry.subject_id.trim().is_empty() {
            return Err("subject_id must be non-empty".to_string());
        }
        if entry.full_verification_command.trim().is_empty() {
            return Err(format!(
                "subject `{}` must declare a full verification command",
                entry.subject_id
            ));
        }
        if entry.evidence.subject_id != entry.subject_id {
            return Err(format!(
                "subject `{}` evidence identity does not match manifest row",
                entry.subject_id
            ));
        }
        if !seen.insert(entry.subject_id.clone()) {
            return Err(format!("duplicate manifest subject `{}`", entry.subject_id));
        }
    }
    if manifest.tool_identity.trim().is_empty() {
        return Err("tool_identity must be non-empty".to_string());
    }
    Ok(())
}

pub(crate) fn reject_recommendation_after_outcome(
    outcome_observed: bool,
    recommendation_committed: bool,
) -> Result<(), String> {
    if outcome_observed && !recommendation_committed {
        return Err(
            "actual outcome visible before recommendation commitment is forbidden".to_string(),
        );
    }
    Ok(())
}

pub(crate) fn reject_subset_command(
    declared_full_command: &str,
    attempted_command: &str,
) -> Result<(), String> {
    if declared_full_command.trim() != attempted_command.trim() {
        return Err(
            "full verification command cannot be replaced by a targeted subset".to_string(),
        );
    }
    Ok(())
}

pub(crate) fn validate_receipt_denominator(
    manifest: &VerificationAllocationShadowManifestV1,
    receipt: &VerificationAllocationShadowReceiptV1,
) -> Result<(), String> {
    if receipt.subjects.len() != manifest.subjects.len() {
        return Err("receipt omitted one or more manifest subjects".to_string());
    }
    let manifest_ids: Vec<_> = manifest
        .subjects
        .iter()
        .map(|row| row.subject_id.as_str())
        .collect();
    let receipt_ids: Vec<_> = receipt
        .subjects
        .iter()
        .map(|row| row.subject_id.as_str())
        .collect();
    if manifest_ids != receipt_ids {
        return Err("receipt subject order or identity does not match manifest".to_string());
    }
    Ok(())
}

pub(crate) fn validate_recommendation_precedes_execution(
    row: &ShadowSubjectReceiptV1,
) -> Result<(), String> {
    if !row.recommendation.committed_before_execution {
        return Err(format!(
            "subject `{}` recommendation was not committed before execution",
            row.subject_id
        ));
    }
    if row.recommendation.commitment_digest.is_empty() {
        return Err(format!(
            "subject `{}` missing recommendation commitment",
            row.subject_id
        ));
    }
    Ok(())
}

pub(crate) fn execute_verification_allocation_shadow_with_parts<
    A: ShadowCommandAdapter,
    C: ShadowCleanupObserver,
    S: RecommendationCommitSink,
>(
    manifest: &VerificationAllocationShadowManifestV1,
    adapter: &A,
    commit_sink: &mut S,
    cleanup: &C,
    options: &VerificationAllocationShadowRunOptionsV1,
    retry_same_command: bool,
) -> Result<VerificationAllocationShadowReceiptV1, String> {
    validate_manifest(manifest)?;
    if !options.expected_tool_identity.is_empty()
        && options.expected_tool_identity != manifest.tool_identity
    {
        return Err("tool_identity mismatch rejects shadow execution".to_string());
    }

    let manifest_digest = manifest_semantic_digest(manifest);
    let mut subject_rows = Vec::with_capacity(manifest.subjects.len());
    let mut sequence = 0_u64;
    let mut commitments_this_run = 0_u64;

    for entry in &manifest.subjects {
        sequence += 1;
        let authoritative = authoritative_full_verification_command(&manifest.policy, entry)?;
        reject_subset_command(&authoritative, &entry.full_verification_command)?;

        let decision = recommend_action(&manifest.policy, &entry.evidence);
        let digest = decision_digest(&decision);
        let command_line = entry.full_verification_command.clone();
        let commitment_digest =
            commit_sink.commit_recommendation(sequence, &decision, &digest, &command_line)?;
        commitments_this_run += 1;
        let recommendation = CommittedRecommendationV1 {
            sequence,
            decision,
            decision_digest: digest,
            commitment_digest,
            committed_before_execution: true,
        };

        let observation = adapter.run(
            &command_line,
            &manifest.working_directory,
            &manifest.tool_identity,
            &manifest.environment_class,
        );
        let mut full_verification = execution_from_observation(&command_line, &observation);
        if retry_same_command && !termination_succeeded(&full_verification.termination) {
            full_verification = apply_same_command_retry(
                full_verification,
                adapter,
                &command_line,
                &manifest.working_directory,
                &manifest.tool_identity,
                &manifest.environment_class,
            );
        }
        subject_rows.push(ShadowSubjectReceiptV1 {
            subject_id: entry.subject_id.clone(),
            recommendation,
            full_verification,
        });
    }

    let receipt = VerificationAllocationShadowReceiptV1 {
        schema_version: VERIFICATION_ALLOCATION_SHADOW_SCHEMA_VERSION.to_string(),
        manifest_id: manifest.manifest_id.clone(),
        manifest_digest,
        repository_identity: manifest.repository_identity.clone(),
        base_revision: manifest.base_revision.clone(),
        head_revision: manifest.head_revision.clone(),
        tree_identity: manifest.tree_identity.clone(),
        portable_root_identity: manifest.portable_root_identity.clone(),
        execution_root_identity: manifest.execution_root_identity.clone(),
        policy_generation: manifest.policy.generation,
        policy_semantic_digest: manifest.policy.semantic_digest.clone(),
        subjects: subject_rows,
        cleanup: cleanup.observe_cleanup(),
        claim_boundary: VERIFICATION_ALLOCATION_SHADOW_CLAIM_BOUNDARY.to_string(),
        non_claims: vec![
            VERIFICATION_ALLOCATION_POLICY_CLAIM_BOUNDARY.to_string(),
            "no_verification_savings_claim".to_string(),
            "no_policy_admission".to_string(),
        ],
    };

    validate_receipt_denominator(manifest, &receipt)?;
    for row in &receipt.subjects {
        validate_recommendation_precedes_execution(row)?;
    }
    if commitments_this_run != manifest.subjects.len() as u64 {
        return Err("recommendation journal missing committed subjects".to_string());
    }
    Ok(receipt)
}

fn execute_verification_allocation_shadow_with_sink<S: RecommendationCommitSink>(
    manifest: &VerificationAllocationShadowManifestV1,
    adapter: &impl ShadowCommandAdapter,
    commit_sink: &mut S,
    options: &VerificationAllocationShadowRunOptionsV1,
    retry_same_command: bool,
) -> Result<VerificationAllocationShadowReceiptV1, String> {
    let cleanup = OptionsCleanupObserver { options };
    execute_verification_allocation_shadow_with_parts(
        manifest,
        adapter,
        commit_sink,
        &cleanup,
        options,
        retry_same_command,
    )
}

pub(crate) fn execute_verification_allocation_shadow<A: ShadowCommandAdapter>(
    manifest: &VerificationAllocationShadowManifestV1,
    adapter: &A,
    options: &VerificationAllocationShadowRunOptionsV1,
) -> Result<VerificationAllocationShadowReceiptV1, String> {
    if let Some(path) = options.journal_path.as_ref() {
        let mut commit_sink = DurableRecommendationJournal::open(path)?;
        return execute_verification_allocation_shadow_with_sink(
            manifest,
            adapter,
            &mut commit_sink,
            options,
            false,
        );
    }
    let mut commit_sink = InMemoryRecommendationJournal::default();
    execute_verification_allocation_shadow_with_sink(
        manifest,
        adapter,
        &mut commit_sink,
        options,
        false,
    )
}

pub(crate) fn execute_verification_allocation_shadow_with_retry<A: ShadowCommandAdapter>(
    manifest: &VerificationAllocationShadowManifestV1,
    adapter: &A,
    options: &VerificationAllocationShadowRunOptionsV1,
    retry_same_command: bool,
) -> Result<VerificationAllocationShadowReceiptV1, String> {
    match options.journal_path.as_ref() {
        Some(path) => {
            let mut commit_sink = DurableRecommendationJournal::open(path)?;
            execute_verification_allocation_shadow_with_sink(
                manifest,
                adapter,
                &mut commit_sink,
                options,
                retry_same_command,
            )
        }
        None => {
            let mut commit_sink = InMemoryRecommendationJournal::default();
            execute_verification_allocation_shadow_with_sink(
                manifest,
                adapter,
                &mut commit_sink,
                options,
                retry_same_command,
            )
        }
    }
}

#[cfg(test)]
mod shadow_semantics {
    use super::*;
    use crate::verification_allocation_policy::{
        EvidenceStrengthV1, RuleAdmissionStatusV1, VERIFICATION_ALLOCATION_POLICY_SCHEMA_VERSION,
        VerificationAllocationRuleV1, policy_semantic_digest,
    };
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FixtureObservationParts<'a> {
        argv: Vec<String>,
        cwd: &'a str,
        tool_identity: &'a str,
        environment_class: &'a str,
        termination: ShadowCommandTerminationV1,
        terminal_observation: ShadowTerminalObservationV1,
        detail: &'a str,
        stdout: &'a str,
        stderr: &'a str,
    }

    fn fixture_observation(parts: FixtureObservationParts<'_>) -> ShadowCommandObservationV1 {
        ShadowCommandObservationV1 {
            termination: parts.termination,
            terminal_observation: parts.terminal_observation,
            detail: parts.detail.to_string(),
            elapsed_ms: 1,
            observed: observed_execution_identity(
                parts.argv,
                parts.cwd,
                parts.tool_identity,
                parts.environment_class,
                &format!("fixture-env:{}", parts.environment_class),
            ),
            output: shadow_command_output(parts.stdout, parts.stderr),
        }
    }

    fn exited_observation(
        argv: Vec<String>,
        cwd: &str,
        tool_identity: &str,
        environment_class: &str,
        code: i32,
        terminal_observation: ShadowTerminalObservationV1,
        detail: &str,
    ) -> ShadowCommandObservationV1 {
        fixture_observation(FixtureObservationParts {
            argv,
            cwd,
            tool_identity,
            environment_class,
            termination: ShadowCommandTerminationV1::Exited { code },
            terminal_observation,
            detail,
            stdout: "",
            stderr: "",
        })
    }

    fn argv_from_declared_line(command: &str) -> Vec<String> {
        vec![command.to_string()]
    }

    struct ScriptShadowAdapter {
        outcomes: std::collections::BTreeMap<String, ShadowCommandObservationV1>,
    }

    struct SequentialShadowAdapter {
        outcomes: Vec<ShadowCommandObservationV1>,
        index: std::cell::Cell<usize>,
    }

    impl SequentialShadowAdapter {
        fn new(
            _manifest: &VerificationAllocationShadowManifestV1,
            outcomes: &[ShadowCommandObservationV1],
        ) -> Self {
            Self {
                outcomes: outcomes.to_vec(),
                index: std::cell::Cell::new(0),
            }
        }
    }

    impl ShadowCommandAdapter for SequentialShadowAdapter {
        fn run(
            &self,
            command: &str,
            cwd: &str,
            tool_identity: &str,
            environment_class: &str,
        ) -> ShadowCommandObservationV1 {
            let idx = self.index.get();
            self.index.set(idx + 1);
            self.outcomes.get(idx).cloned().unwrap_or_else(|| {
                exited_observation(
                    argv_from_declared_line(command),
                    cwd,
                    tool_identity,
                    environment_class,
                    127,
                    ShadowTerminalObservationV1::ProductFailure,
                    "missing_script",
                )
            })
        }
    }

    impl ScriptShadowAdapter {
        fn new(
            manifest: &VerificationAllocationShadowManifestV1,
            outcomes: &[(&str, i32, ShadowTerminalObservationV1, &str)],
        ) -> Self {
            let mut map = std::collections::BTreeMap::new();
            for (command, code, observation, detail) in outcomes {
                map.insert(
                    (*command).to_string(),
                    exited_observation(
                        argv_from_declared_line(command),
                        &manifest.working_directory,
                        &manifest.tool_identity,
                        &manifest.environment_class,
                        *code,
                        *observation,
                        detail,
                    ),
                );
            }
            Self { outcomes: map }
        }
    }

    impl ShadowCommandAdapter for ScriptShadowAdapter {
        fn run(
            &self,
            command: &str,
            cwd: &str,
            tool_identity: &str,
            environment_class: &str,
        ) -> ShadowCommandObservationV1 {
            self.outcomes.get(command).cloned().unwrap_or_else(|| {
                exited_observation(
                    argv_from_declared_line(command),
                    cwd,
                    tool_identity,
                    environment_class,
                    127,
                    ShadowTerminalObservationV1::ProductFailure,
                    "missing_script",
                )
            })
        }
    }

    fn full_audit_command() -> String {
        sample_rule().full_audit_command
    }

    fn limited_evidence(subject_id: &str) -> VerificationAllocationSubjectEvidenceV1 {
        let mut evidence = sample_evidence(subject_id);
        evidence.evidence_strength = EvidenceStrengthV1::Limited;
        evidence
    }

    fn entry_with_full_audit(subject_id: &str) -> ShadowSubjectManifestEntryV1 {
        ShadowSubjectManifestEntryV1 {
            subject_id: subject_id.to_string(),
            full_verification_command: full_audit_command(),
            evidence: sample_evidence(subject_id),
        }
    }

    fn entry_with_command(subject_id: &str, command: &str) -> ShadowSubjectManifestEntryV1 {
        ShadowSubjectManifestEntryV1 {
            subject_id: subject_id.to_string(),
            full_verification_command: command.to_string(),
            evidence: limited_evidence(subject_id),
        }
    }
    fn sample_rule() -> VerificationAllocationRuleV1 {
        VerificationAllocationRuleV1 {
            rule_id: "rust-focused-clippy".to_string(),
            admission: RuleAdmissionStatusV1::AdmittedForAdvisoryDesignReview,
            behavior_families: vec!["rust_analysis".to_string()],
            targeted_command: "cargo clippy -p ripr".to_string(),
            full_audit_command: "cargo clippy --workspace --all-targets".to_string(),
            audit_selection_token: "audit-token-a".to_string(),
            later_owner: None,
        }
    }

    fn sample_policy() -> VerificationAllocationPolicyV1 {
        let mut policy = VerificationAllocationPolicyV1 {
            schema_version: VERIFICATION_ALLOCATION_POLICY_SCHEMA_VERSION.to_string(),
            generation: 1,
            semantic_digest: String::new(),
            rules: vec![sample_rule()],
            limitations: vec!["fixture_only".to_string()],
            non_claims: vec![VERIFICATION_ALLOCATION_POLICY_CLAIM_BOUNDARY.to_string()],
        };
        policy.semantic_digest = policy_semantic_digest(&policy);
        policy
    }

    fn sample_evidence(subject_id: &str) -> VerificationAllocationSubjectEvidenceV1 {
        VerificationAllocationSubjectEvidenceV1 {
            subject_id: subject_id.to_string(),
            behavior_family: "rust_analysis".to_string(),
            evidence_strength: EvidenceStrengthV1::Complete,
            ripr_input_identity: format!("sha256:{subject_id}"),
            route_state_digest: "sha256:route".to_string(),
        }
    }

    fn sample_manifest(
        subjects: Vec<ShadowSubjectManifestEntryV1>,
    ) -> VerificationAllocationShadowManifestV1 {
        VerificationAllocationShadowManifestV1 {
            manifest_id: "fixture-manifest".to_string(),
            repository_identity: "github:EffortlessMetrics/ripr-swarm".to_string(),
            base_revision: "base-deadbeef".to_string(),
            head_revision: "head-cafebabe".to_string(),
            tree_identity: "tree-001".to_string(),
            portable_root_identity: "portable:/workspace".to_string(),
            execution_root_identity: "exec:/tmp/shadow-run".to_string(),
            policy: sample_policy(),
            subjects,
            tool_identity: "xtask-test@sha256:tool".to_string(),
            environment_class: "fixture_local".to_string(),
            working_directory: "/workspace".to_string(),
        }
    }

    #[test]
    fn verification_allocation_shadow_commits_recommendation_before_execution() -> Result<(), String>
    {
        let manifest = sample_manifest(vec![entry_with_full_audit("subject-a")]);
        let command = full_audit_command();
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[(&command, 0, ShadowTerminalObservationV1::Clean, "clean")],
            ),
            &options,
        )?;
        assert_eq!(receipt.subjects.len(), 1);
        assert!(
            receipt.subjects[0]
                .recommendation
                .committed_before_execution
        );
        assert_eq!(
            receipt.subjects[0].full_verification.terminal_state,
            ShadowTerminalStateV1::Clean
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_rejects_outcome_before_recommendation() -> Result<(), String>
    {
        if reject_recommendation_after_outcome(true, false).is_ok() {
            return Err("expected outcome-before-recommendation rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_rejects_subset_command_substitution() -> Result<(), String> {
        if reject_subset_command(
            "cargo clippy --workspace --all-targets",
            "cargo clippy -p ripr",
        )
        .is_ok()
        {
            return Err("expected subset substitution rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_rejects_missing_subject_in_receipt() -> Result<(), String> {
        let manifest = sample_manifest(vec![
            entry_with_command("subject-a", "cmd-a"),
            entry_with_command("subject-b", "cmd-b"),
        ]);
        let mut receipt = VerificationAllocationShadowReceiptV1 {
            schema_version: VERIFICATION_ALLOCATION_SHADOW_SCHEMA_VERSION.to_string(),
            manifest_id: manifest.manifest_id.clone(),
            manifest_digest: manifest_semantic_digest(&manifest),
            repository_identity: manifest.repository_identity.clone(),
            base_revision: manifest.base_revision.clone(),
            head_revision: manifest.head_revision.clone(),
            tree_identity: manifest.tree_identity.clone(),
            portable_root_identity: manifest.portable_root_identity.clone(),
            execution_root_identity: manifest.execution_root_identity.clone(),
            policy_generation: manifest.policy.generation,
            policy_semantic_digest: manifest.policy.semantic_digest.clone(),
            subjects: vec![ShadowSubjectReceiptV1 {
                subject_id: "subject-a".to_string(),
                recommendation: CommittedRecommendationV1 {
                    sequence: 1,
                    decision: recommend_action(&manifest.policy, &limited_evidence("subject-a")),
                    decision_digest: String::new(),
                    commitment_digest: "committed".to_string(),
                    committed_before_execution: true,
                },
                full_verification: execution_from_observation(
                    "cmd-a",
                    &exited_observation(
                        vec!["cmd-a".to_string()],
                        &manifest.working_directory,
                        &manifest.tool_identity,
                        &manifest.environment_class,
                        0,
                        ShadowTerminalObservationV1::Clean,
                        "clean",
                    ),
                ),
            }],
            cleanup: ShadowCleanupRecordV1 {
                disposition: ShadowCleanupDispositionV1::Clean,
                detail: "ok".to_string(),
                owned_residue: Vec::new(),
            },
            claim_boundary: VERIFICATION_ALLOCATION_SHADOW_CLAIM_BOUNDARY.to_string(),
            non_claims: Vec::new(),
        };
        if validate_receipt_denominator(&manifest, &receipt).is_ok() {
            return Err("expected missing subject rejection".to_string());
        }
        receipt.subjects[0].recommendation.decision_digest =
            decision_digest(&receipt.subjects[0].recommendation.decision);
        let _ = receipt;
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_terminal_states_remain_distinct() -> Result<(), String> {
        let termination_cases = [
            (
                ShadowCommandTerminationV1::TimedOut,
                ShadowTerminalObservationV1::ProductFailure,
                ShadowTerminalStateV1::Timeout,
            ),
            (
                ShadowCommandTerminationV1::Cancelled,
                ShadowTerminalObservationV1::ProductFailure,
                ShadowTerminalStateV1::Cancelled,
            ),
            (
                ShadowCommandTerminationV1::Signalled { signal: 15 },
                ShadowTerminalObservationV1::ProductFailure,
                ShadowTerminalStateV1::InfrastructureFailure,
            ),
            (
                ShadowCommandTerminationV1::SpawnFailed,
                ShadowTerminalObservationV1::Clean,
                ShadowTerminalStateV1::InfrastructureFailure,
            ),
        ];
        for (termination, observation, expected) in termination_cases {
            assert_eq!(classify_terminal_state(observation, &termination), expected);
        }
        assert_eq!(
            classify_terminal_state(
                ShadowTerminalObservationV1::BuildFailure,
                &ShadowCommandTerminationV1::Exited { code: 101 },
            ),
            ShadowTerminalStateV1::BuildFailure
        );
        assert_eq!(
            classify_terminal_state(
                ShadowTerminalObservationV1::ProductFailure,
                &ShadowCommandTerminationV1::Exited { code: 1 },
            ),
            ShadowTerminalStateV1::ProductFailure
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_distinguishes_cancellation_timeout_and_exit()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        struct TerminationAdapter {
            termination: ShadowCommandTerminationV1,
        }

        impl ShadowCommandAdapter for TerminationAdapter {
            fn run(
                &self,
                command: &str,
                cwd: &str,
                tool_identity: &str,
                environment_class: &str,
            ) -> ShadowCommandObservationV1 {
                fixture_observation(FixtureObservationParts {
                    argv: argv_from_declared_line(command),
                    cwd,
                    tool_identity,
                    environment_class,
                    termination: self.termination.clone(),
                    terminal_observation: ShadowTerminalObservationV1::ProductFailure,
                    detail: "synthetic",
                    stdout: "",
                    stderr: "",
                })
            }
        }

        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        for (termination, expected_state) in [
            (
                ShadowCommandTerminationV1::Cancelled,
                ShadowTerminalStateV1::Cancelled,
            ),
            (
                ShadowCommandTerminationV1::TimedOut,
                ShadowTerminalStateV1::Timeout,
            ),
            (
                ShadowCommandTerminationV1::Exited { code: 7 },
                ShadowTerminalStateV1::ProductFailure,
            ),
        ] {
            let receipt = execute_verification_allocation_shadow(
                &manifest,
                &TerminationAdapter {
                    termination: termination.clone(),
                },
                &options,
            )?;
            assert_eq!(
                receipt.subjects[0].full_verification.terminal_state,
                expected_state
            );
            assert_eq!(
                receipt.subjects[0].full_verification.termination,
                termination
            );
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_detail_keywords_do_not_classify_outcomes()
    -> Result<(), String> {
        let misleading = "build_failure test_failure setup_failure equivalent timeout cancelled";
        assert_eq!(
            classify_terminal_state(
                ShadowTerminalObservationV1::ProductFailure,
                &ShadowCommandTerminationV1::Exited { code: 1 },
            ),
            ShadowTerminalStateV1::ProductFailure
        );
        let observation = fixture_observation(FixtureObservationParts {
            argv: vec!["cmd".to_string()],
            cwd: "/workspace",
            tool_identity: "tool",
            environment_class: "env",
            termination: ShadowCommandTerminationV1::Exited { code: 0 },
            terminal_observation: ShadowTerminalObservationV1::Clean,
            detail: misleading,
            stdout: "",
            stderr: "",
        });
        assert_eq!(
            classify_terminal_state(observation.terminal_observation, &observation.termination),
            ShadowTerminalStateV1::Clean
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_receipt_records_observed_execution_identity()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        struct MismatchAdapter;

        impl ShadowCommandAdapter for MismatchAdapter {
            fn run(
                &self,
                command: &str,
                _cwd: &str,
                _tool_identity: &str,
                _environment_class: &str,
            ) -> ShadowCommandObservationV1 {
                fixture_observation(FixtureObservationParts {
                    argv: argv_from_declared_line(command),
                    cwd: "/observed/wd",
                    tool_identity: "observed-tool@sha256:beef",
                    environment_class: "observed_env",
                    termination: ShadowCommandTerminationV1::Exited { code: 0 },
                    terminal_observation: ShadowTerminalObservationV1::Clean,
                    detail: "clean",
                    stdout: "",
                    stderr: "",
                })
            }
        }

        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt =
            execute_verification_allocation_shadow(&manifest, &MismatchAdapter, &options)?;
        let observed = &receipt.subjects[0].full_verification.observed;
        assert_eq!(observed.argv, vec!["cmd-a".to_string()]);
        assert_eq!(observed.working_directory, "/observed/wd");
        assert_eq!(observed.tool_identity, "observed-tool@sha256:beef");
        assert_eq!(observed.environment_class, "observed_env");
        assert_ne!(observed.working_directory, manifest.working_directory);
        assert_ne!(observed.tool_identity, manifest.tool_identity);
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_bounds_detail_and_output_captures() -> Result<(), String> {
        let long_detail: String = "x".repeat(SHADOW_DETAIL_MAX_CHARS + 50);
        let long_stream: String = "y".repeat(SHADOW_OUTPUT_EXCERPT_MAX_CHARS + 80);
        let observation = fixture_observation(FixtureObservationParts {
            argv: vec!["cmd".to_string()],
            cwd: "/workspace",
            tool_identity: "tool",
            environment_class: "env",
            termination: ShadowCommandTerminationV1::Exited { code: 1 },
            terminal_observation: ShadowTerminalObservationV1::ProductFailure,
            detail: &long_detail,
            stdout: &long_stream,
            stderr: "",
        });
        let execution = execution_from_observation("cmd", &observation);
        assert!(execution.detail.truncated);
        assert_eq!(execution.detail.text.len(), SHADOW_DETAIL_MAX_CHARS);
        assert!(execution.output.stdout.excerpt.truncated);
        assert_eq!(
            execution.output.stdout.excerpt.text.len(),
            SHADOW_OUTPUT_EXCERPT_MAX_CHARS
        );
        assert_eq!(
            execution.output.stdout.identity_digest,
            crate::verification_allocation_policy::sha256_hex(long_stream.as_bytes())
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_stale_policy_stops_before_execution() -> Result<(), String> {
        let mut manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        manifest.policy.semantic_digest = "stale".to_string();
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        if execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(&manifest, &[]),
            &options,
        )
        .is_ok()
        {
            return Err("expected stale policy rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_stale_subject_identity_stops_before_execution()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![ShadowSubjectManifestEntryV1 {
            subject_id: "subject-a".to_string(),
            full_verification_command: "cmd-a".to_string(),
            evidence: sample_evidence("subject-b"),
        }]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        if execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(&manifest, &[]),
            &options,
        )
        .is_ok()
        {
            return Err("expected subject identity mismatch rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_recommendation_does_not_alter_full_command()
    -> Result<(), String> {
        let command = "cargo  test -p xtask shadow".to_string();
        let manifest = sample_manifest(vec![entry_with_command("subject-a", &command)]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[(&command, 0, ShadowTerminalObservationV1::Clean, "clean")],
            ),
            &options,
        )?;
        assert_eq!(
            receipt.subjects[0].full_verification.declared_command_line,
            command
        );
        assert_eq!(
            receipt.subjects[0].full_verification.terminal_state,
            ShadowTerminalStateV1::Clean
        );
        assert_eq!(
            receipt.subjects[0].full_verification.observed.argv,
            vec![command.clone()]
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_observed_argv_preserves_multi_element_vector()
    -> Result<(), String> {
        let declared = "cargo test -p xtask".to_string();
        let observed_argv = vec![
            "cargo".to_string(),
            "test".to_string(),
            "-p".to_string(),
            "xtask".to_string(),
            "arg with spaces".to_string(),
        ];
        let manifest = sample_manifest(vec![entry_with_command("subject-a", &declared)]);
        struct MultiArgvAdapter {
            argv: Vec<String>,
        }

        impl ShadowCommandAdapter for MultiArgvAdapter {
            fn run(
                &self,
                _command: &str,
                cwd: &str,
                tool_identity: &str,
                environment_class: &str,
            ) -> ShadowCommandObservationV1 {
                fixture_observation(FixtureObservationParts {
                    argv: self.argv.clone(),
                    cwd,
                    tool_identity,
                    environment_class,
                    termination: ShadowCommandTerminationV1::Exited { code: 0 },
                    terminal_observation: ShadowTerminalObservationV1::Clean,
                    detail: "clean",
                    stdout: "",
                    stderr: "",
                })
            }
        }

        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &MultiArgvAdapter {
                argv: observed_argv.clone(),
            },
            &options,
        )?;
        assert_eq!(
            receipt.subjects[0].full_verification.declared_command_line,
            declared
        );
        assert_eq!(
            receipt.subjects[0].full_verification.observed.argv,
            observed_argv
        );
        assert_ne!(
            receipt.subjects[0].full_verification.observed.argv,
            vec![declared]
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_retry_retains_first_result() -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow_with_retry(
            &manifest,
            &SequentialShadowAdapter::new(
                &manifest,
                &[
                    exited_observation(
                        vec!["cmd-a".to_string()],
                        &manifest.working_directory,
                        &manifest.tool_identity,
                        &manifest.environment_class,
                        1,
                        ShadowTerminalObservationV1::ProductFailure,
                        "product_failure",
                    ),
                    exited_observation(
                        vec!["cmd-a".to_string()],
                        &manifest.working_directory,
                        &manifest.tool_identity,
                        &manifest.environment_class,
                        0,
                        ShadowTerminalObservationV1::Clean,
                        "clean",
                    ),
                ],
            ),
            &options,
            true,
        )?;
        assert!(receipt.subjects[0].full_verification.first_attempt_retained);
        assert_eq!(receipt.subjects[0].full_verification.retry_attempt, 1);
        assert_eq!(
            receipt.subjects[0]
                .full_verification
                .first_attempt_termination,
            Some(ShadowCommandTerminationV1::Exited { code: 1 })
        );
        assert_eq!(
            receipt.subjects[0].full_verification.termination,
            ShadowCommandTerminationV1::Exited { code: 0 }
        );
        assert_eq!(
            receipt.subjects[0]
                .full_verification
                .first_attempt_detail
                .text,
            "product_failure"
        );
        Ok(())
    }

    fn clean_observation(
        command: &str,
        manifest: &VerificationAllocationShadowManifestV1,
    ) -> ShadowCommandObservationV1 {
        exited_observation(
            argv_from_declared_line(command),
            &manifest.working_directory,
            &manifest.tool_identity,
            &manifest.environment_class,
            0,
            ShadowTerminalObservationV1::Clean,
            "clean",
        )
    }

    fn product_failure_observation(
        command: &str,
        manifest: &VerificationAllocationShadowManifestV1,
        code: i32,
        detail: &str,
    ) -> ShadowCommandObservationV1 {
        exited_observation(
            argv_from_declared_line(command),
            &manifest.working_directory,
            &manifest.tool_identity,
            &manifest.environment_class,
            code,
            ShadowTerminalObservationV1::ProductFailure,
            detail,
        )
    }

    #[test]
    fn verification_allocation_shadow_retry_only_retries_failing_subjects_in_order()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![
            entry_with_command("subject-a", "cmd-a"),
            entry_with_command("subject-b", "cmd-b"),
        ]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow_with_retry(
            &manifest,
            &SequentialShadowAdapter::new(
                &manifest,
                &[
                    clean_observation("cmd-a", &manifest),
                    product_failure_observation("cmd-b", &manifest, 1, "subject_b_fail_1"),
                    clean_observation("cmd-b", &manifest),
                ],
            ),
            &options,
            true,
        )?;
        assert_eq!(receipt.subjects.len(), 2);
        assert_eq!(receipt.subjects[0].subject_id, "subject-a");
        assert_eq!(receipt.subjects[1].subject_id, "subject-b");

        let row_a = &receipt.subjects[0].full_verification;
        assert_eq!(row_a.retry_attempt, 0);
        assert_eq!(
            row_a.first_attempt_termination, None,
            "successful subject must not record a discarded first attempt"
        );
        assert_eq!(
            row_a.termination,
            ShadowCommandTerminationV1::Exited { code: 0 }
        );

        let row_b = &receipt.subjects[1].full_verification;
        assert!(row_b.first_attempt_retained);
        assert_eq!(row_b.retry_attempt, 1);
        assert_eq!(
            row_b.first_attempt_termination,
            Some(ShadowCommandTerminationV1::Exited { code: 1 })
        );
        assert_eq!(row_b.first_attempt_detail.text, "subject_b_fail_1");
        assert_eq!(
            row_b.termination,
            ShadowCommandTerminationV1::Exited { code: 0 }
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_retry_retains_first_attempt_when_both_fail()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow_with_retry(
            &manifest,
            &SequentialShadowAdapter::new(
                &manifest,
                &[
                    product_failure_observation("cmd-a", &manifest, 1, "fail_attempt_1"),
                    product_failure_observation("cmd-a", &manifest, 2, "fail_attempt_2"),
                ],
            ),
            &options,
            true,
        )?;
        let row = &receipt.subjects[0].full_verification;
        assert_eq!(row.retry_attempt, 1);
        assert_eq!(
            row.first_attempt_termination,
            Some(ShadowCommandTerminationV1::Exited { code: 1 })
        );
        assert_eq!(row.first_attempt_detail.text, "fail_attempt_1");
        assert_eq!(
            row.termination,
            ShadowCommandTerminationV1::Exited { code: 2 }
        );
        assert_eq!(row.detail.text, "fail_attempt_2");
        assert_eq!(row.terminal_state, ShadowTerminalStateV1::ProductFailure);
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_retry_skipped_when_disabled_or_already_clean()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![
            entry_with_command("subject-a", "cmd-a"),
            entry_with_command("subject-b", "cmd-b"),
        ]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow_with_retry(
            &manifest,
            &SequentialShadowAdapter::new(
                &manifest,
                &[
                    product_failure_observation("cmd-a", &manifest, 1, "would_retry"),
                    clean_observation("cmd-b", &manifest),
                ],
            ),
            &options,
            false,
        )?;
        assert_eq!(receipt.subjects[0].full_verification.retry_attempt, 0);
        assert_eq!(
            receipt.subjects[0].full_verification.termination,
            ShadowCommandTerminationV1::Exited { code: 1 }
        );
        assert_eq!(
            receipt.subjects[0].full_verification.detail.text,
            "would_retry"
        );
        assert_eq!(receipt.subjects[1].full_verification.retry_attempt, 0);
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_retry_retains_non_exit_failure_first_attempt()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let spawn_failed = fixture_observation(FixtureObservationParts {
            argv: argv_from_declared_line("cmd-a"),
            cwd: &manifest.working_directory,
            tool_identity: &manifest.tool_identity,
            environment_class: &manifest.environment_class,
            termination: ShadowCommandTerminationV1::SpawnFailed,
            terminal_observation: ShadowTerminalObservationV1::Inconclusive,
            detail: "spawn_failed",
            stdout: "",
            stderr: "",
        });
        let receipt = execute_verification_allocation_shadow_with_retry(
            &manifest,
            &SequentialShadowAdapter::new(&manifest, &[spawn_failed.clone(), spawn_failed]),
            &options,
            true,
        )?;
        let row = &receipt.subjects[0].full_verification;
        assert_eq!(row.retry_attempt, 1);
        assert_eq!(
            row.first_attempt_termination,
            Some(ShadowCommandTerminationV1::SpawnFailed)
        );
        assert_eq!(row.first_attempt_detail.text, "spawn_failed");
        assert_eq!(row.termination, ShadowCommandTerminationV1::SpawnFailed);
        assert_eq!(
            row.terminal_state,
            ShadowTerminalStateV1::InfrastructureFailure
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_wrong_tool_identity_rejects() -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: "other-tool@sha256:dead".to_string(),
            ..Default::default()
        };
        if execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[("cmd-a", 0, ShadowTerminalObservationV1::Clean, "clean")],
            ),
            &options,
        )
        .is_ok()
        {
            return Err("expected tool identity rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_cleanup_failure_is_non_green() -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            cleanup_succeeds: false,
            cleanup_residue: vec!["tmp/shadow-artifact".to_string()],
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[("cmd-a", 0, ShadowTerminalObservationV1::Clean, "clean")],
            ),
            &options,
        )?;
        assert_eq!(
            receipt.cleanup.disposition,
            ShadowCleanupDispositionV1::Failed
        );
        assert_eq!(receipt.cleanup.owned_residue, vec!["tmp/shadow-artifact"]);
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_equivalent_roots_preserve_portable_identity()
    -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        assert_ne!(
            manifest.portable_root_identity,
            manifest.execution_root_identity
        );
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[(
                    "cmd-a",
                    0,
                    ShadowTerminalObservationV1::Equivalent,
                    "roots_equivalent",
                )],
            ),
            &options,
        )?;
        assert_eq!(
            receipt.portable_root_identity,
            manifest.portable_root_identity
        );
        assert_eq!(
            receipt.execution_root_identity,
            manifest.execution_root_identity
        );
        assert_eq!(
            receipt.subjects[0].full_verification.terminal_state,
            ShadowTerminalStateV1::Equivalent
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_retains_failed_subjects_in_denominator() -> Result<(), String>
    {
        let manifest = sample_manifest(vec![
            entry_with_command("subject-a", "cmd-a"),
            entry_with_command("subject-b", "cmd-b"),
        ]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[
                    ("cmd-a", 0, ShadowTerminalObservationV1::Clean, "clean"),
                    (
                        "cmd-b",
                        1,
                        ShadowTerminalObservationV1::TestFailure,
                        "test_failure",
                    ),
                ],
            ),
            &options,
        )?;
        assert_eq!(receipt.subjects.len(), 2);
        assert_eq!(
            receipt.subjects[1].full_verification.terminal_state,
            ShadowTerminalStateV1::TestFailure
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_emits_no_savings_or_admission_claims() -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(
                &manifest,
                &[("cmd-a", 0, ShadowTerminalObservationV1::Clean, "clean")],
            ),
            &options,
        )?;
        assert!(
            receipt
                .non_claims
                .iter()
                .any(|claim| claim.contains("no_policy_admission"))
        );
        assert!(
            receipt
                .non_claims
                .iter()
                .any(|claim| claim.contains("no_verification_savings_claim"))
        );
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_rejects_targeted_manifest_full_command() -> Result<(), String>
    {
        let manifest = sample_manifest(vec![ShadowSubjectManifestEntryV1 {
            subject_id: "subject-a".to_string(),
            full_verification_command: sample_rule().targeted_command.clone(),
            evidence: sample_evidence("subject-a"),
        }]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        if execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(&manifest, &[]),
            &options,
        )
        .is_ok()
        {
            return Err("expected targeted manifest full command rejection".to_string());
        }
        Ok(())
    }

    #[test]
    fn verification_allocation_shadow_does_not_skip_verification_work() -> Result<(), String> {
        let manifest = sample_manifest(vec![entry_with_command("subject-a", "cmd-a")]);
        let options = VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            ..Default::default()
        };
        let receipt = execute_verification_allocation_shadow(
            &manifest,
            &ScriptShadowAdapter::new(&manifest, &[]),
            &options,
        )?;
        assert_eq!(
            receipt.subjects[0].full_verification.termination,
            ShadowCommandTerminationV1::Exited { code: 127 }
        );
        assert_eq!(receipt.subjects[0].recommendation.sequence, 1_u64);
        Ok(())
    }

    struct RunCountingAdapter {
        runs: AtomicUsize,
    }

    impl RunCountingAdapter {
        fn new() -> Self {
            Self {
                runs: AtomicUsize::new(0),
            }
        }

        fn runs(&self) -> usize {
            self.runs.load(Ordering::SeqCst)
        }
    }

    impl ShadowCommandAdapter for RunCountingAdapter {
        fn run(
            &self,
            command: &str,
            cwd: &str,
            tool_identity: &str,
            environment_class: &str,
        ) -> ShadowCommandObservationV1 {
            self.runs.fetch_add(1, Ordering::SeqCst);
            exited_observation(
                argv_from_declared_line(command),
                cwd,
                tool_identity,
                environment_class,
                0,
                ShadowTerminalObservationV1::Clean,
                "clean",
            )
        }
    }

    struct FailingCommitSink;

    impl RecommendationCommitSink for FailingCommitSink {
        fn commit_recommendation(
            &mut self,
            _sequence: u64,
            _decision: &VerificationAllocationDecisionV1,
            _decision_digest: &str,
            _command_line: &str,
        ) -> Result<String, String> {
            Err("durable commit rejected".to_string())
        }

        fn committed_count(&self) -> usize {
            0
        }
    }

    struct JournalBeforeRunAdapter {
        journal_path: PathBuf,
        subject_sequence: u64,
        saw_journal_before_run: Cell<bool>,
    }

    impl ShadowCommandAdapter for JournalBeforeRunAdapter {
        fn run(
            &self,
            command: &str,
            cwd: &str,
            tool_identity: &str,
            environment_class: &str,
        ) -> ShadowCommandObservationV1 {
            let committed = match DurableRecommendationJournal::open(&self.journal_path) {
                Ok(journal) => journal
                    .recover_record(self.subject_sequence)
                    .is_some_and(|record| !record.commitment_digest.is_empty()),
                Err(_) => false,
            };
            self.saw_journal_before_run.set(committed);
            exited_observation(
                argv_from_declared_line(command),
                cwd,
                tool_identity,
                environment_class,
                0,
                ShadowTerminalObservationV1::Clean,
                "clean",
            )
        }
    }

    fn temp_journal_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ripr-shadow-journal-{name}-{}.json",
            std::process::id()
        ))
    }

    fn durable_options(
        manifest: &VerificationAllocationShadowManifestV1,
        journal_path: PathBuf,
    ) -> VerificationAllocationShadowRunOptionsV1 {
        VerificationAllocationShadowRunOptionsV1 {
            expected_tool_identity: manifest.tool_identity.clone(),
            journal_path: Some(journal_path),
            ..Default::default()
        }
    }

    fn single_subject_manifest(command: &str) -> VerificationAllocationShadowManifestV1 {
        sample_manifest(vec![entry_with_command("subject-a", command)])
    }

    #[test]
    fn durable_commit_survives_restart_and_idempotent_recovery() -> Result<(), String> {
        let journal_path = temp_journal_path("restart");
        let _ = fs::remove_file(&journal_path);
        let manifest = single_subject_manifest("cmd-a");
        let options = durable_options(&manifest, journal_path.clone());
        let adapter = RunCountingAdapter::new();
        let receipt = execute_verification_allocation_shadow(&manifest, &adapter, &options)?;
        let first_digest = receipt.subjects[0].recommendation.commitment_digest.clone();

        let reopened = DurableRecommendationJournal::open(&journal_path)?;
        assert_eq!(reopened.committed_count(), 1);
        let recovered = reopened
            .recover_record(1)
            .ok_or_else(|| "expected recovered commitment".to_string())?;
        assert_eq!(recovered.commitment_digest, first_digest);
        assert_eq!(recovered.command_line, "cmd-a");

        let mut sink = DurableRecommendationJournal::open(&journal_path)?;
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let again = sink.commit_recommendation(1, &decision, &digest, "cmd-a")?;
        assert_eq!(again, first_digest);
        assert_eq!(sink.committed_count(), 1);
        Ok(())
    }

    #[test]
    fn durable_commit_persists_before_adapter_run() -> Result<(), String> {
        let journal_path = temp_journal_path("before-run");
        let _ = fs::remove_file(&journal_path);
        let manifest = single_subject_manifest("cmd-a");
        let adapter = JournalBeforeRunAdapter {
            journal_path: journal_path.clone(),
            subject_sequence: 1,
            saw_journal_before_run: Cell::new(false),
        };
        let options = durable_options(&manifest, journal_path);
        execute_verification_allocation_shadow(&manifest, &adapter, &options)?;
        assert!(adapter.saw_journal_before_run.get());
        Ok(())
    }

    #[test]
    fn commit_failure_prevents_adapter_run() -> Result<(), String> {
        let manifest = single_subject_manifest("cmd-a");
        let adapter = RunCountingAdapter::new();
        let cleanup = OptionsCleanupObserver {
            options: &VerificationAllocationShadowRunOptionsV1::default(),
        };
        let mut sink = FailingCommitSink;
        if execute_verification_allocation_shadow_with_parts(
            &manifest,
            &adapter,
            &mut sink,
            &cleanup,
            &VerificationAllocationShadowRunOptionsV1 {
                expected_tool_identity: manifest.tool_identity.clone(),
                ..Default::default()
            },
            false,
        )
        .is_ok()
        {
            return Err("expected commit failure to stop shadow execution".to_string());
        }
        assert_eq!(adapter.runs(), 0);
        Ok(())
    }

    #[test]
    fn commitment_digest_binds_decision_subject_and_command() -> Result<(), String> {
        let manifest = single_subject_manifest("cmd-a");
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let first = recommendation_commitment_digest(&digest, &decision, "cmd-a");
        let other_command = recommendation_commitment_digest(&digest, &decision, "cmd-b");
        let mut other_subject = decision.clone();
        other_subject.subject_id = "subject-b".to_string();
        let other_subject_digest = decision_digest(&other_subject);
        let other_subject_commitment =
            recommendation_commitment_digest(&other_subject_digest, &other_subject, "cmd-a");
        if first == other_command || first == other_subject_commitment {
            return Err("commitment digest must bind decision, subject, and command".to_string());
        }
        Ok(())
    }

    #[test]
    fn commitment_digest_avoids_pipe_delimiter_ambiguity() -> Result<(), String> {
        let manifest = single_subject_manifest("cmd-a");
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let piped = recommendation_commitment_digest(&digest, &decision, "cargo test -p a|b");
        let distinct = recommendation_commitment_digest(&digest, &decision, "cargo test -p a");
        if piped == distinct {
            return Err(
                "pipe-containing command must not collapse commitment identity".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn durable_journal_rejects_conflicting_identity_at_same_sequence() -> Result<(), String> {
        let journal_path = temp_journal_path("conflict");
        let _ = fs::remove_file(&journal_path);
        let manifest = single_subject_manifest("cmd-a");
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let mut sink = DurableRecommendationJournal::open(&journal_path)?;
        let _ = sink.commit_recommendation(1, &decision, &digest, "cmd-a")?;
        if sink
            .commit_recommendation(1, &decision, &digest, "cmd-b")
            .is_ok()
        {
            return Err("expected conflicting command identity rejection".to_string());
        }
        Ok(())
    }

    fn journal_path_with_unwritable_parent(name: &str) -> PathBuf {
        let parent = std::env::temp_dir().join(format!(
            "ripr-shadow-journal-parent-{name}-{}.file",
            std::process::id()
        ));
        let _ = fs::write(&parent, b"blocks-create-dir");
        parent.join("journal.json")
    }

    #[test]
    fn durable_commit_persist_failure_leaves_count_unchanged_and_retry_fails() -> Result<(), String>
    {
        let journal_path = journal_path_with_unwritable_parent("persist-fail");
        let _ = fs::remove_file(&journal_path);
        let manifest = single_subject_manifest("cmd-a");
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let mut sink = DurableRecommendationJournal::open(&journal_path)?;
        if sink
            .commit_recommendation(1, &decision, &digest, "cmd-a")
            .is_ok()
        {
            return Err("expected persist failure for journal with unwritable parent".to_string());
        }
        assert_eq!(sink.committed_count(), 0);
        if sink
            .commit_recommendation(1, &decision, &digest, "cmd-a")
            .is_ok()
        {
            return Err("retry after failed persist must not falsely succeed".to_string());
        }
        assert!(!journal_path.exists());
        Ok(())
    }

    #[test]
    fn durable_journal_rejects_tampered_record_on_reopen() -> Result<(), String> {
        let journal_path = temp_journal_path("tampered");
        let _ = fs::remove_file(&journal_path);
        let manifest = single_subject_manifest("cmd-a");
        let decision = recommend_action(&manifest.policy, &manifest.subjects[0].evidence);
        let digest = decision_digest(&decision);
        let mut sink = DurableRecommendationJournal::open(&journal_path)?;
        let _ = sink.commit_recommendation(1, &decision, &digest, "cmd-a")?;
        let mut bytes =
            fs::read(&journal_path).map_err(|error| format!("read committed journal: {error}"))?;
        let payload = String::from_utf8_lossy(&bytes);
        let tampered = payload.replace(
            &sink
                .recover_record(1)
                .ok_or_else(|| "missing committed record".to_string())?
                .commitment_digest,
            "sha256:tamperedcommitmentdigestdeadbeef00000000000000000000",
        );
        if tampered == payload {
            return Err("expected tamper to rewrite commitment_digest".to_string());
        }
        bytes = tampered.into_bytes();
        durable_atomic_write(&journal_path, &bytes)?;
        if DurableRecommendationJournal::open(&journal_path).is_ok() {
            return Err("expected tampered journal rejection on reopen".to_string());
        }
        Ok(())
    }

    #[test]
    fn durable_journal_retains_all_commits_after_partial_shadow_run() -> Result<(), String> {
        let journal_path = temp_journal_path("two-subject");
        let _ = fs::remove_file(&journal_path);
        let manifest = sample_manifest(vec![
            entry_with_command("subject-a", "cmd-a"),
            entry_with_command("subject-b", "cmd-b"),
        ]);
        let first_subject = single_subject_manifest("cmd-a");
        let adapter = SequentialShadowAdapter::new(&first_subject, &[]);
        let options = durable_options(&first_subject, journal_path.clone());
        execute_verification_allocation_shadow(&first_subject, &adapter, &options)?;

        let second = &manifest.subjects[1];
        let decision = recommend_action(&manifest.policy, &second.evidence);
        let digest = decision_digest(&decision);
        let mut sink = DurableRecommendationJournal::open(&journal_path)?;
        sink.commit_recommendation(2, &decision, &digest, "cmd-b")?;

        let journal = DurableRecommendationJournal::open(&journal_path)?;
        assert_eq!(journal.committed_count(), 2);
        let first = journal
            .recover_record(1)
            .ok_or_else(|| "expected first subject commitment after partial run".to_string())?;
        assert_eq!(first.command_line, "cmd-a");
        let second_record = journal
            .recover_record(2)
            .ok_or_else(|| "expected second subject commitment after partial run".to_string())?;
        assert_eq!(second_record.command_line, "cmd-b");
        Ok(())
    }
}
