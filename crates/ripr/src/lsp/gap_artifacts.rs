use crate::domain::command_tokens;
use crate::domain::{CommandSpec, LanguageId, LanguageStatus, StaticLimitKind};
use crate::output::first_useful_action::DEFAULT_FIRST_USEFUL_ACTION_OUT;
use crate::output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_OUT;
use crate::output::gap_source_subject::{self, SourceSubjectCheck};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Component, Path};

const DEFAULT_ACTIONABLE_GAPS_OUT: &str = "target/ripr/reports/actionable-gaps.json";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GapArtifactValidationContext<'a> {
    pub(super) root: &'a Path,
    pub(super) enabled_languages: &'a [LanguageId],
    pub(super) repo_config: &'a crate::config::RiprConfig,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GapArtifactCorpusCurrentness {
    CurrentRustWorkspace,
    PreviewOrMixedUnavailable,
    EmptyActionableQueueUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedGapArtifactCommon {
    pub(super) root: Option<String>,
    pub(super) language: Option<LanguageId>,
    pub(super) language_status: Option<LanguageStatus>,
    pub(super) gap_state: Option<String>,
    pub(super) related_paths: Vec<String>,
    pub(super) static_limit_kinds: Vec<String>,
    pub(super) has_text_static_limit: bool,
    /// Root-relative directory the first verify command runs from for a
    /// nested project (#18020); absent when it runs from the selected root.
    pub(super) verify_cwd: Option<String>,
    /// The repair kind of the gap `identities().first()` names, when the
    /// report carries one per gap (#20523).
    pub(super) repair_kind: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedActionableGapsArtifact {
    pub(super) common: ValidatedGapArtifactCommon,
    pub(super) corpus_currentness: GapArtifactCorpusCurrentness,
    pub(super) identities: Vec<GapArtifactIdentity>,
    pub(super) verify_commands: Vec<String>,
    pub(super) receipt_commands: Vec<String>,
    pub(super) verify_command_specs: Vec<CommandSpec>,
    pub(super) receipt_command_specs: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedGapDecisionLedgerArtifact {
    pub(super) common: ValidatedGapArtifactCommon,
    pub(super) corpus_currentness: GapArtifactCorpusCurrentness,
    pub(super) identities: Vec<GapArtifactIdentity>,
    pub(super) verify_commands: Vec<String>,
    pub(super) receipt_commands: Vec<String>,
    pub(super) verify_command_specs: Vec<CommandSpec>,
    pub(super) receipt_command_specs: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedFirstUsefulActionArtifact {
    pub(super) common: ValidatedGapArtifactCommon,
    pub(super) identity: GapArtifactIdentity,
    pub(super) verify_commands: Vec<String>,
    pub(super) receipt_commands: Vec<String>,
    pub(super) verify_command_specs: Vec<CommandSpec>,
    pub(super) receipt_command_specs: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedEvidenceRecordArtifact {
    pub(super) common: ValidatedGapArtifactCommon,
    pub(super) identity: GapArtifactIdentity,
    pub(super) verify_commands: Vec<String>,
    pub(super) verify_command_specs: Vec<CommandSpec>,
    pub(super) receipt_command_specs: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ValidatedAgentReceiptArtifact {
    pub(super) common: ValidatedGapArtifactCommon,
    pub(super) identity: GapArtifactIdentity,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ValidatedGapArtifact {
    ActionableGaps(ValidatedActionableGapsArtifact),
    EvidenceRecord(ValidatedEvidenceRecordArtifact),
    FirstUsefulAction(ValidatedFirstUsefulActionArtifact),
    GapDecisionLedger(ValidatedGapDecisionLedgerArtifact),
    AgentReceipt(ValidatedAgentReceiptArtifact),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct GapArtifactValidationReport {
    pub(super) artifacts: Vec<ValidatedGapArtifact>,
    pub(super) rejections: Vec<GapArtifactRejection>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GapArtifactKind {
    ActionableGaps,
    EvidenceRecord,
    FirstUsefulAction,
    GapDecisionLedger,
    AgentReceipt,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GapArtifactIdentity {
    pub(super) canonical_gap_id: Option<String>,
    pub(super) seam_id: Option<String>,
    pub(super) finding_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum GapArtifactRejection {
    DisabledLanguage(String),
    MalformedArtifact(&'static str),
    MalformedCommandPayload(String),
    MissingIdentity,
    OutOfWorkspacePath(String),
    StaleArtifact,
    /// A file the artifact's records name no longer has the content the
    /// artifact was computed from (#4544). Carries the repo-relative path.
    StaleSubject(String),
    /// The full analyzed Rust source/test corpus changed, including files
    /// outside the artifact's named repair route.
    StaleCorpus,
    /// The artifact carries no usable `source_subject` stamp, so it cannot be
    /// matched to the current workspace (#4544). Carries the reason code.
    UnverifiableSubject(&'static str),
    UnavailableLanguage(String),
    UnsupportedSchema(String),
    UnsupportedStaticLimitKind(String),
    UnsupportedKind(String),
    WrongRoot(String),
}

impl GapArtifactIdentity {
    pub(super) fn is_present(&self) -> bool {
        self.canonical_gap_id.is_some() || self.seam_id.is_some() || self.finding_id.is_some()
    }
}

impl ValidatedGapArtifact {
    pub(super) fn kind(&self) -> GapArtifactKind {
        match self {
            Self::ActionableGaps(_) => GapArtifactKind::ActionableGaps,
            Self::EvidenceRecord(_) => GapArtifactKind::EvidenceRecord,
            Self::FirstUsefulAction(_) => GapArtifactKind::FirstUsefulAction,
            Self::GapDecisionLedger(_) => GapArtifactKind::GapDecisionLedger,
            Self::AgentReceipt(_) => GapArtifactKind::AgentReceipt,
        }
    }

    pub(super) fn common(&self) -> &ValidatedGapArtifactCommon {
        match self {
            Self::ActionableGaps(payload) => &payload.common,
            Self::EvidenceRecord(payload) => &payload.common,
            Self::FirstUsefulAction(payload) => &payload.common,
            Self::GapDecisionLedger(payload) => &payload.common,
            Self::AgentReceipt(payload) => &payload.common,
        }
    }

    pub(super) fn identities(&self) -> &[GapArtifactIdentity] {
        match self {
            Self::ActionableGaps(payload) => &payload.identities,
            Self::GapDecisionLedger(payload) => &payload.identities,
            Self::EvidenceRecord(payload) => std::slice::from_ref(&payload.identity),
            Self::FirstUsefulAction(payload) => std::slice::from_ref(&payload.identity),
            Self::AgentReceipt(payload) => std::slice::from_ref(&payload.identity),
        }
    }

    pub(super) fn language_status(&self) -> Option<LanguageStatus> {
        self.common().language_status
    }

    pub(super) fn gap_state(&self) -> Option<&str> {
        self.common().gap_state.as_deref()
    }

    pub(super) fn repair_kind(&self) -> Option<&str> {
        self.common().repair_kind.as_deref()
    }

    pub(super) fn related_paths(&self) -> &[String] {
        &self.common().related_paths
    }

    pub(super) fn verify_cwd(&self) -> Option<&str> {
        self.common().verify_cwd.as_deref()
    }

    pub(super) fn verify_commands(&self) -> &[String] {
        match self {
            Self::ActionableGaps(payload) => &payload.verify_commands,
            Self::GapDecisionLedger(payload) => &payload.verify_commands,
            Self::FirstUsefulAction(payload) => &payload.verify_commands,
            Self::EvidenceRecord(payload) => &payload.verify_commands,
            Self::AgentReceipt(_) => &[],
        }
    }

    pub(super) fn receipt_commands(&self) -> &[String] {
        match self {
            Self::ActionableGaps(payload) => &payload.receipt_commands,
            Self::GapDecisionLedger(payload) => &payload.receipt_commands,
            Self::FirstUsefulAction(payload) => &payload.receipt_commands,
            Self::EvidenceRecord(_) | Self::AgentReceipt(_) => &[],
        }
    }

    pub(super) fn verify_command_specs(&self) -> &[CommandSpec] {
        match self {
            Self::ActionableGaps(payload) => &payload.verify_command_specs,
            Self::GapDecisionLedger(payload) => &payload.verify_command_specs,
            Self::FirstUsefulAction(payload) => &payload.verify_command_specs,
            Self::EvidenceRecord(payload) => &payload.verify_command_specs,
            Self::AgentReceipt(_) => &[],
        }
    }

    pub(super) fn receipt_command_specs(&self) -> &[CommandSpec] {
        match self {
            Self::ActionableGaps(payload) => &payload.receipt_command_specs,
            Self::GapDecisionLedger(payload) => &payload.receipt_command_specs,
            Self::FirstUsefulAction(payload) => &payload.receipt_command_specs,
            Self::EvidenceRecord(payload) => &payload.receipt_command_specs,
            Self::AgentReceipt(_) => &[],
        }
    }

    pub(super) fn static_limit_kinds(&self) -> &[String] {
        &self.common().static_limit_kinds
    }

    pub(super) fn has_text_static_limit(&self) -> bool {
        self.common().has_text_static_limit
    }

    pub(super) fn corpus_currentness_json(&self) -> Option<Value> {
        let (kind, currentness) = match self {
            Self::GapDecisionLedger(payload) => ("gap_decision_ledger", payload.corpus_currentness),
            Self::ActionableGaps(payload) => ("actionable_gaps", payload.corpus_currentness),
            Self::EvidenceRecord(_) | Self::FirstUsefulAction(_) | Self::AgentReceipt(_) => {
                return None;
            }
        };
        let (scope, currentness, limitation) = match currentness {
            GapArtifactCorpusCurrentness::CurrentRustWorkspace => {
                ("rust_workspace", "current", None)
            }
            GapArtifactCorpusCurrentness::PreviewOrMixedUnavailable => (
                "preview_or_mixed_language",
                "unavailable",
                Some("preview_or_mixed_corpus_provenance_unavailable"),
            ),
            GapArtifactCorpusCurrentness::EmptyActionableQueueUnavailable => (
                "empty_actionable_queue",
                "unavailable",
                Some("empty_actionable_queue_corpus_scope_unavailable"),
            ),
        };
        Some(serde_json::json!({
            "kind": kind,
            "scope": scope,
            "corpus_currentness": currentness,
            "limitation": limitation,
        }))
    }

    pub(super) fn is_safe_projection_input(&self) -> bool {
        let common = self.common();
        let root_is_present_or_deferred = common
            .root
            .as_ref()
            .is_none_or(|root| !root.trim().is_empty());
        let identity_is_present = match self {
            Self::ActionableGaps(payload) => {
                payload
                    .identities
                    .iter()
                    .any(GapArtifactIdentity::is_present)
                    || self.is_no_action_gap()
            }
            Self::GapDecisionLedger(payload) => payload
                .identities
                .iter()
                .any(GapArtifactIdentity::is_present),
            Self::EvidenceRecord(payload) => payload.identity.is_present(),
            Self::FirstUsefulAction(payload) => payload.identity.is_present(),
            Self::AgentReceipt(payload) => payload.identity.is_present(),
        };
        let language_is_supported = common
            .language
            .is_none_or(|language| language.is_available());
        let status_is_supported = common.language_status.is_none_or(|status| {
            matches!(status, LanguageStatus::Stable | LanguageStatus::Preview)
        });
        let gap_state_is_present_or_deferred = common
            .gap_state
            .as_ref()
            .is_none_or(|state| !state.trim().is_empty());
        let path_payloads_are_present = common
            .related_paths
            .iter()
            .all(|path| !path.trim().is_empty());
        let command_payloads_are_present = self
            .verify_commands()
            .iter()
            .chain(self.receipt_commands().iter())
            .all(|command| !command.trim().is_empty());
        let typed_command_specs_are_valid = self
            .verify_command_specs()
            .iter()
            .chain(self.receipt_command_specs().iter())
            .all(|command| command.validate().is_ok());
        let static_limits_are_structured_or_text = common
            .static_limit_kinds
            .iter()
            .all(|kind| known_static_limit_kind(kind))
            || common.has_text_static_limit;

        root_is_present_or_deferred
            && identity_is_present
            && language_is_supported
            && status_is_supported
            && gap_state_is_present_or_deferred
            && path_payloads_are_present
            && command_payloads_are_present
            && typed_command_specs_are_valid
            && static_limits_are_structured_or_text
    }

    pub(super) fn is_actionable_gap(&self) -> bool {
        self.gap_state() == Some("actionable")
    }

    pub(super) fn is_no_action_gap(&self) -> bool {
        matches!(
            self.gap_state(),
            Some(
                "already_improved"
                    | "baseline_only"
                    | "no_actionable_seam"
                    | "suppressed"
                    | "acknowledged"
                    | "waived"
            )
        )
    }

    pub(super) fn is_preview(&self) -> bool {
        self.language_status() == Some(LanguageStatus::Preview)
    }

    pub(super) fn has_static_limit(&self) -> bool {
        !self.static_limit_kinds().is_empty() || self.has_text_static_limit()
    }
}

impl GapArtifactRejection {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::DisabledLanguage(_) => "disabled_language",
            Self::MalformedArtifact(_) => "malformed_artifact",
            Self::MalformedCommandPayload(_) => "malformed_command_payload",
            Self::MissingIdentity => "missing_identity",
            Self::OutOfWorkspacePath(_) => "out_of_workspace_path",
            Self::StaleArtifact => "stale_artifact",
            Self::StaleSubject(_) => "stale_subject",
            Self::StaleCorpus => "stale_corpus",
            Self::UnverifiableSubject(_) => "unverifiable_subject",
            Self::UnavailableLanguage(_) => "unavailable_language",
            Self::UnsupportedSchema(_) => "unsupported_schema",
            Self::UnsupportedStaticLimitKind(_) => "unsupported_static_limit_kind",
            Self::UnsupportedKind(_) => "unsupported_kind",
            Self::WrongRoot(_) => "wrong_root",
        }
    }
}

pub(super) fn validate_workspace_gap_artifact_report(
    root: &Path,
    enabled_languages: &[LanguageId],
    repo_config: &crate::config::RiprConfig,
) -> GapArtifactValidationReport {
    let context = GapArtifactValidationContext {
        root,
        enabled_languages,
        repo_config,
    };
    let mut report = GapArtifactValidationReport::default();
    for relative in [
        DEFAULT_ACTIONABLE_GAPS_OUT,
        DEFAULT_FIRST_USEFUL_ACTION_OUT,
        DEFAULT_GAP_DECISION_LEDGER_OUT,
    ] {
        match validate_workspace_gap_artifact(root, relative, &context) {
            Some(Ok(artifact)) => report.artifacts.push(artifact),
            Some(Err(rejection)) => report.rejections.push(rejection),
            None => {}
        }
    }
    report
}

fn validate_workspace_gap_artifact(
    root: &Path,
    relative: &str,
    context: &GapArtifactValidationContext<'_>,
) -> Option<Result<ValidatedGapArtifact, GapArtifactRejection>> {
    let text = match crate::bounded_input::read_repository_artifact(root.join(relative)) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(Err(GapArtifactRejection::MalformedArtifact(
                "gap artifact file must be readable",
            )));
        }
    };
    let value = match serde_json::from_str::<Value>(&text) {
        Ok(value) => value,
        Err(_) => {
            return Some(Err(GapArtifactRejection::MalformedArtifact(
                "gap artifact JSON must parse",
            )));
        }
    };
    Some(validate_gap_artifact(&value, context))
}

enum PendingGapArtifact {
    ActionableGaps {
        common: ValidatedGapArtifactCommon,
        identities: Vec<GapArtifactIdentity>,
        verify_commands: Vec<String>,
        receipt_commands: Vec<String>,
        verify_command_specs: Vec<CommandSpec>,
        receipt_command_specs: Vec<CommandSpec>,
    },
    GapDecisionLedger {
        common: ValidatedGapArtifactCommon,
        identities: Vec<GapArtifactIdentity>,
        verify_commands: Vec<String>,
        receipt_commands: Vec<String>,
        verify_command_specs: Vec<CommandSpec>,
        receipt_command_specs: Vec<CommandSpec>,
    },
    FirstUsefulAction(ValidatedFirstUsefulActionArtifact),
    EvidenceRecord(ValidatedEvidenceRecordArtifact),
    AgentReceipt(ValidatedAgentReceiptArtifact),
}

impl PendingGapArtifact {
    fn common(&self) -> &ValidatedGapArtifactCommon {
        match self {
            Self::ActionableGaps { common, .. } | Self::GapDecisionLedger { common, .. } => common,
            Self::FirstUsefulAction(payload) => &payload.common,
            Self::EvidenceRecord(payload) => &payload.common,
            Self::AgentReceipt(payload) => &payload.common,
        }
    }

    fn common_mut(&mut self) -> &mut ValidatedGapArtifactCommon {
        match self {
            Self::ActionableGaps { common, .. } | Self::GapDecisionLedger { common, .. } => common,
            Self::FirstUsefulAction(payload) => &mut payload.common,
            Self::EvidenceRecord(payload) => &mut payload.common,
            Self::AgentReceipt(payload) => &mut payload.common,
        }
    }

    fn verify_commands(&self) -> &[String] {
        match self {
            Self::ActionableGaps {
                verify_commands, ..
            }
            | Self::GapDecisionLedger {
                verify_commands, ..
            } => verify_commands,
            Self::FirstUsefulAction(payload) => &payload.verify_commands,
            Self::EvidenceRecord(payload) => &payload.verify_commands,
            Self::AgentReceipt(_) => &[],
        }
    }

    fn receipt_commands(&self) -> &[String] {
        match self {
            Self::ActionableGaps {
                receipt_commands, ..
            }
            | Self::GapDecisionLedger {
                receipt_commands, ..
            } => receipt_commands,
            Self::FirstUsefulAction(payload) => &payload.receipt_commands,
            Self::EvidenceRecord(_) | Self::AgentReceipt(_) => &[],
        }
    }

    fn verify_command_specs(&self) -> &[CommandSpec] {
        match self {
            Self::ActionableGaps {
                verify_command_specs,
                ..
            }
            | Self::GapDecisionLedger {
                verify_command_specs,
                ..
            } => verify_command_specs,
            Self::FirstUsefulAction(payload) => &payload.verify_command_specs,
            Self::EvidenceRecord(payload) => &payload.verify_command_specs,
            Self::AgentReceipt(_) => &[],
        }
    }

    fn receipt_command_specs(&self) -> &[CommandSpec] {
        match self {
            Self::ActionableGaps {
                receipt_command_specs,
                ..
            }
            | Self::GapDecisionLedger {
                receipt_command_specs,
                ..
            } => receipt_command_specs,
            Self::FirstUsefulAction(payload) => &payload.receipt_command_specs,
            Self::EvidenceRecord(payload) => &payload.receipt_command_specs,
            Self::AgentReceipt(_) => &[],
        }
    }

    fn has_missing_identity(&self) -> bool {
        match self {
            Self::ActionableGaps {
                common, identities, ..
            } => {
                identities.is_empty()
                    && !matches!(
                        common.gap_state.as_deref(),
                        Some(
                            "already_improved"
                                | "baseline_only"
                                | "no_actionable_seam"
                                | "suppressed"
                                | "acknowledged"
                                | "waived"
                        )
                    )
            }
            Self::GapDecisionLedger { identities, .. } => identities.is_empty(),
            Self::FirstUsefulAction(_) | Self::EvidenceRecord(_) | Self::AgentReceipt(_) => false,
        }
    }

    fn into_validated(
        self,
        corpus_currentness: Option<GapArtifactCorpusCurrentness>,
    ) -> Result<ValidatedGapArtifact, GapArtifactRejection> {
        match self {
            Self::ActionableGaps {
                common,
                identities,
                verify_commands,
                receipt_commands,
                verify_command_specs,
                receipt_command_specs,
            } => Ok(ValidatedGapArtifact::ActionableGaps(
                ValidatedActionableGapsArtifact {
                    common,
                    corpus_currentness: corpus_currentness.ok_or(
                        GapArtifactRejection::UnverifiableSubject(
                            "source_subject_corpus_scope_missing",
                        ),
                    )?,
                    identities,
                    verify_commands,
                    receipt_commands,
                    verify_command_specs,
                    receipt_command_specs,
                },
            )),
            Self::GapDecisionLedger {
                common,
                identities,
                verify_commands,
                receipt_commands,
                verify_command_specs,
                receipt_command_specs,
            } => Ok(ValidatedGapArtifact::GapDecisionLedger(
                ValidatedGapDecisionLedgerArtifact {
                    common,
                    corpus_currentness: corpus_currentness.ok_or(
                        GapArtifactRejection::UnverifiableSubject(
                            "source_subject_corpus_scope_missing",
                        ),
                    )?,
                    identities,
                    verify_commands,
                    receipt_commands,
                    verify_command_specs,
                    receipt_command_specs,
                },
            )),
            Self::FirstUsefulAction(payload) => {
                Ok(ValidatedGapArtifact::FirstUsefulAction(payload))
            }
            Self::EvidenceRecord(payload) => Ok(ValidatedGapArtifact::EvidenceRecord(payload)),
            Self::AgentReceipt(payload) => Ok(ValidatedGapArtifact::AgentReceipt(payload)),
        }
    }
}

pub(super) fn validate_gap_artifact(
    artifact: &Value,
    context: &GapArtifactValidationContext<'_>,
) -> Result<ValidatedGapArtifact, GapArtifactRejection> {
    let object = artifact
        .as_object()
        .ok_or(GapArtifactRejection::MalformedArtifact(
            "gap artifact root must be a JSON object",
        ))?;
    validate_schema(object.get("schema_version").and_then(Value::as_str))?;
    let kind = artifact_kind(artifact)?;
    let report_root = object.get("root").and_then(Value::as_str);
    validate_report_root(context.root, report_root)?;
    validate_freshness(artifact)?;

    let mut validation = match kind {
        GapArtifactKind::ActionableGaps => {
            validate_actionable_gaps(artifact, report_root, context)?
        }
        GapArtifactKind::FirstUsefulAction => validate_first_useful_action(artifact, report_root)?,
        GapArtifactKind::GapDecisionLedger => validate_gap_decision_ledger(artifact, report_root)?,
        GapArtifactKind::EvidenceRecord => validate_evidence_record(artifact, report_root)?,
        GapArtifactKind::AgentReceipt => validate_agent_receipt(artifact, report_root)?,
    };

    validate_language(
        context,
        validation.common().language,
        validation.common().language_status,
    )?;
    validate_paths(context.root, &validation.common().related_paths)?;
    validate_commands(context.root, validation.verify_commands())?;
    validate_commands(context.root, validation.receipt_commands())?;
    validate_typed_command_specs(
        validation.verify_command_specs(),
        crate::domain::CommandRole::Verify,
    )?;
    validate_typed_command_specs(
        validation.receipt_command_specs(),
        crate::domain::CommandRole::Receipt,
    )?;
    validate_static_limits(artifact)?;
    normalize_static_limits(artifact, validation.common_mut());
    if validation.has_missing_identity() {
        return Err(GapArtifactRejection::MissingIdentity);
    }
    let corpus_currentness =
        validate_source_subject(artifact, kind, context.root, context.repo_config)?;
    validation.into_validated(corpus_currentness)
}

/// Extracts the files one record or packet makes claims about.
type SubjectPathsFn = fn(&Path, &Value) -> BTreeSet<String>;

/// #4544: an editor-consumed gap artifact names files and lines, so it is
/// only current while those files keep the content it was computed from.
/// Recompute the stamped digests from the workspace; a changed, deleted, or
/// newly created file is `stale_subject`, and a missing, malformed, or
/// incomplete stamp is `unverifiable_subject`. Either rejects the whole
/// artifact so no record from it is projected at its old lines.
pub(super) fn validate_source_subject(
    artifact: &Value,
    kind: GapArtifactKind,
    root: &Path,
    repo_config: &crate::config::RiprConfig,
) -> Result<Option<GapArtifactCorpusCurrentness>, GapArtifactRejection> {
    let (items, subject_paths): (&[Value], SubjectPathsFn) = match kind {
        GapArtifactKind::GapDecisionLedger => (
            artifact
                .get("records")
                .or_else(|| artifact.get("gap_records"))
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice),
            gap_source_subject::gap_record_subject_paths,
        ),
        GapArtifactKind::ActionableGaps => (
            artifact
                .get("packets")
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice),
            gap_source_subject::actionable_packet_subject_paths,
        ),
        GapArtifactKind::EvidenceRecord
        | GapArtifactKind::FirstUsefulAction
        | GapArtifactKind::AgentReceipt => return Ok(None),
    };
    let required = items
        .iter()
        .flat_map(|item| subject_paths(root, item))
        .collect::<BTreeSet<_>>();
    source_subject_result(gap_source_subject::check_source_subject(
        root,
        artifact.get("source_subject"),
        &required,
    ))?;

    if kind == GapArtifactKind::ActionableGaps && items.is_empty() {
        // The kind validator already requires the existing complete zero-count
        // queue contract. Preserve that no-action admission without claiming
        // that an empty language population proves a current Rust corpus.
        return Ok(Some(
            GapArtifactCorpusCurrentness::EmptyActionableQueueUnavailable,
        ));
    }

    // Inspect the complete raw population, including no-action records and
    // every packet finding. A missing language cannot select a weaker scope
    // merely because a sibling record is a known preview language.
    let mut known_language = false;
    let mut preview_or_mixed = false;
    let mut missing_language = false;
    let mut observe = |value: &Value| -> Result<(), GapArtifactRejection> {
        match language_from_value(value)? {
            Some(language) => {
                known_language = true;
                preview_or_mixed |= language != LanguageId::Rust;
            }
            None => missing_language = true,
        }
        Ok(())
    };
    for item in items {
        if kind == GapArtifactKind::ActionableGaps {
            let findings = item.get("raw_findings").and_then(Value::as_array);
            if item.get("language").is_some() || findings.is_none_or(Vec::is_empty) {
                observe(item)?;
            }
            if let Some(findings) = findings {
                for finding in findings {
                    observe(finding)?;
                }
            }
        } else {
            observe(item)?;
        }
    }
    if missing_language || !known_language {
        return Err(GapArtifactRejection::UnverifiableSubject(
            "source_subject_corpus_scope_missing",
        ));
    }
    if preview_or_mixed {
        // Preserve the existing named-file admission for these languages.
        // A Rust-only hash cannot establish their whole corpus currentness.
        return Ok(Some(
            GapArtifactCorpusCurrentness::PreviewOrMixedUnavailable,
        ));
    }
    match gap_source_subject::check_rust_corpus_subject(
        root,
        artifact.get("source_subject"),
        repo_config,
    ) {
        gap_source_subject::CorpusSubjectCheck::Current => {
            Ok(Some(GapArtifactCorpusCurrentness::CurrentRustWorkspace))
        }
        gap_source_subject::CorpusSubjectCheck::Stale => Err(GapArtifactRejection::StaleCorpus),
        gap_source_subject::CorpusSubjectCheck::Unverifiable(reason) => {
            Err(GapArtifactRejection::UnverifiableSubject(reason))
        }
    }
}

/// Map a stamp comparison onto the shared typed rejection vocabulary so the
/// command-time packet readers disclose the same reason codes.
pub(super) fn source_subject_result(check: SourceSubjectCheck) -> Result<(), GapArtifactRejection> {
    match check {
        SourceSubjectCheck::Current => Ok(()),
        SourceSubjectCheck::Stale(path) => Err(GapArtifactRejection::StaleSubject(path)),
        SourceSubjectCheck::Unverifiable(reason) => {
            Err(GapArtifactRejection::UnverifiableSubject(reason))
        }
    }
}

fn validate_first_useful_action(
    artifact: &Value,
    report_root: Option<&str>,
) -> Result<PendingGapArtifact, GapArtifactRejection> {
    let selected = artifact.get("selected");
    let target = artifact.get("target");
    let commands = artifact.get("commands");
    let identity = identity_from_sources(&[selected, Some(artifact)])
        .ok_or(GapArtifactRejection::MissingIdentity)?;
    let related_paths = string_values(&[
        path_value(target, &["file"]),
        path_value(target, &["related_test"]),
        path_value(selected, &["path"]),
    ]);
    let verify_commands = string_values(&[path_value(commands, &["verify"])]);
    let receipt_commands = string_values(&[path_value(commands, &["receipt"])]);
    let (verify_command_specs, receipt_command_specs) = command_specs_from_value(commands)?;
    Ok(PendingGapArtifact::FirstUsefulAction(
        ValidatedFirstUsefulActionArtifact {
            common: ValidatedGapArtifactCommon {
                repair_kind: None,
                root: report_root.map(ToOwned::to_owned),
                language: language_from_value(artifact)?,
                language_status: language_status_from_value(artifact)?,
                gap_state: artifact
                    .get("status")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                related_paths,
                static_limit_kinds: Vec::new(),
                has_text_static_limit: false,
                verify_cwd: verify_cwd_from_sources(&[selected, target, Some(artifact)]),
            },
            identity,
            verify_commands,
            receipt_commands,
            verify_command_specs,
            receipt_command_specs,
        },
    ))
}

/// The rows with the first one that offers a repair moved to the front. The
/// editor's status reads the first identity, repair kind, file and commands
/// of a report as one gap, but a row with nothing to repair carries no
/// receipt command, so in file order those firsts could name different gaps
/// (#20523). The other rows keep their order.
fn offered_first(rows: &[Value], offers: impl Fn(&Value) -> bool) -> impl Iterator<Item = &Value> {
    let lead = rows.iter().position(offers);
    lead.and_then(|lead| rows.get(lead)).into_iter().chain(
        rows.iter()
            .enumerate()
            .filter(move |(index, _)| Some(*index) != lead)
            .map(|(_, row)| row),
    )
}

fn validate_gap_decision_ledger(
    artifact: &Value,
    report_root: Option<&str>,
) -> Result<PendingGapArtifact, GapArtifactRejection> {
    let records = artifact
        .get("records")
        .or_else(|| artifact.get("gap_records"))
        .and_then(Value::as_array)
        .ok_or(GapArtifactRejection::MalformedArtifact(
            "gap decision ledger must contain records",
        ))?;
    let mut identities = Vec::new();
    let mut related_paths = Vec::new();
    let mut verify_commands = Vec::new();
    let mut receipt_commands = Vec::new();
    let mut verify_command_specs = Vec::new();
    let mut receipt_command_specs = Vec::new();
    let mut language = None;
    let mut language_status = None;
    let mut has_actionable_record = false;
    let mut no_action_records = 0usize;
    let mut verify_cwd = None;
    let mut repair_kind = None;
    for record in offered_first(records, |record| {
        record_is_actionable_for_editor(record)
            && record
                .get("receipt_command")
                .and_then(Value::as_str)
                .is_some()
            && record
                .get("verification_commands")
                .and_then(Value::as_array)
                .is_some_and(|commands| commands.iter().any(Value::is_string))
    }) {
        if identities.is_empty() {
            repair_kind = path_value(Some(record), &["repair_route", "route_kind"])
                .and_then(Value::as_str)
                .and_then(non_empty);
        }
        identities.push(
            identity_from_sources(&[Some(record)]).ok_or(GapArtifactRejection::MissingIdentity)?,
        );
        let record_language = language_from_value(record)?;
        let record_language_status = language_status_from_value(record)?;
        if record_language_status == Some(LanguageStatus::Preview) {
            language = record_language.or(language);
            language_status = Some(LanguageStatus::Preview);
        } else {
            language = language.or(record_language);
            language_status = language_status.or(record_language_status);
        }
        if record_is_actionable_for_editor(record) {
            has_actionable_record = true;
        }
        if record_is_no_action(record) {
            no_action_records += 1;
        }
        let route = record.get("repair_route");
        let anchor = record.get("anchor");
        let receipt = record.get("receipt");
        related_paths.extend(string_values(&[
            path_value(route, &["target_file"]),
            path_value(route, &["related_test"]),
            path_value(anchor, &["file"]),
            path_value(receipt, &["path"]),
        ]));
        if let Some(commands) = record
            .get("verification_commands")
            .and_then(Value::as_array)
        {
            // The top packet prints the first verify command, so it carries
            // the cwd of the first record that contributes one (#18020).
            if verify_cwd.is_none() && commands.iter().any(Value::is_string) {
                verify_cwd = verify_cwd_from_sources(&[Some(record)]);
            }
            verify_commands.extend(
                commands
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned),
            );
        }
        if let Some(command) = record.get("receipt_command").and_then(Value::as_str) {
            receipt_commands.push(command.to_string());
        }
        let (record_verify_specs, record_receipt_specs) = command_specs_from_value(Some(record))?;
        verify_command_specs.extend(record_verify_specs);
        receipt_command_specs.extend(record_receipt_specs);
    }
    let gap_state = if has_actionable_record {
        Some("actionable".to_string())
    } else if !records.is_empty() && no_action_records == records.len() {
        Some("no_actionable_seam".to_string())
    } else {
        records.iter().find_map(|record| {
            record
                .get("gap_state")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
    };
    Ok(PendingGapArtifact::GapDecisionLedger {
        common: ValidatedGapArtifactCommon {
            repair_kind,
            root: report_root.map(ToOwned::to_owned),
            language,
            language_status,
            gap_state,
            related_paths,
            static_limit_kinds: Vec::new(),
            has_text_static_limit: false,
            verify_cwd,
        },
        identities,
        verify_commands,
        receipt_commands,
        verify_command_specs,
        receipt_command_specs,
    })
}

fn validate_actionable_gaps(
    artifact: &Value,
    report_root: Option<&str>,
    context: &GapArtifactValidationContext<'_>,
) -> Result<PendingGapArtifact, GapArtifactRejection> {
    if report_has_run_limitations(artifact) {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable-gaps report must not carry run_limitations for editor projection",
        ));
    }
    if !actionable_gaps_runtime_status_is_editor_consumable(artifact) {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable-gaps report runtime_status must be full and downstream-consumable for editor projection",
        ));
    }
    let packets = artifact.get("packets").and_then(Value::as_array).ok_or(
        GapArtifactRejection::MalformedArtifact("actionable-gaps report must contain packets"),
    )?;
    let mut identities = Vec::new();
    let mut related_paths = Vec::new();
    let mut verify_commands = Vec::new();
    let mut receipt_commands = Vec::new();
    let mut verify_command_specs = Vec::new();
    let mut receipt_command_specs = Vec::new();
    let mut language = None;
    let mut language_status = None;
    let mut has_actionable_packet = false;
    let mut no_action_packets = 0usize;
    let mut verify_cwd = None;

    let mut repair_kind = None;

    for packet in offered_first(packets, |packet| {
        packet_is_actionable(packet)
            && packet
                .get("verify_command")
                .and_then(Value::as_str)
                .is_some()
            && packet
                .get("receipt_command_or_path")
                .and_then(Value::as_str)
                .is_some_and(looks_like_command_payload)
    }) {
        if identities.is_empty() {
            repair_kind = path_value(Some(packet), &["repair_kind"])
                .and_then(Value::as_str)
                .and_then(non_empty);
        }
        let packet_language = language_from_actionable_packet(packet)?;
        let packet_language_status = language_status_from_actionable_packet(packet)?;
        validate_actionable_packet_languages(context, packet)?;
        if packet_language_status == Some(LanguageStatus::Preview) {
            language = packet_language.or(language);
            language_status = Some(LanguageStatus::Preview);
        } else {
            language = language.or(packet_language);
            language_status = language_status.or(packet_language_status);
        }

        if packet_is_actionable(packet) {
            has_actionable_packet = true;
            // canonical_gap_id stays ahead of identity/projection checks so a
            // missing id reports its own message; the shared render-field
            // contract below re-covers it for the command-time consumer.
            require_actionable_packet_string(
                packet,
                &["canonical_gap_id"],
                "actionable packet must carry canonical_gap_id",
            )?;
            identities.push(
                identity_from_sources(&[Some(packet)])
                    .ok_or(GapArtifactRejection::MissingIdentity)?,
            );
            validate_actionable_packet_projection_fields(packet)?;
            require_actionable_packet_render_fields(packet)?;
            require_actionable_packet_repair_route(packet)?;
            require_actionable_packet_string(
                packet,
                &["target_test_type"],
                "actionable packet must carry target_test_type",
            )?;
            require_actionable_packet_string(
                packet,
                &["assertion_shape"],
                "actionable packet must carry assertion_shape",
            )?;
            require_actionable_packet_string(
                packet,
                &["target_test_shape"],
                "actionable packet must carry target_test_shape",
            )?;
            require_actionable_packet_string(
                packet,
                &["confidence_basis"],
                "actionable packet must carry confidence_basis",
            )?;
            require_actionable_packet_string(
                packet,
                &["receipt_command_or_path"],
                "actionable packet must carry receipt_command_or_path",
            )?;
            require_actionable_packet_typed_related_target(packet)?;
        } else {
            if packet_is_no_action(packet) {
                no_action_packets += 1;
            }
            if let Some(identity) = identity_from_sources(&[Some(packet)]) {
                identities.push(identity);
            }
        }

        related_paths.extend(actionable_packet_related_paths(packet));
        if let Some(command) = path_value(Some(packet), &["verify_command"]).and_then(Value::as_str)
        {
            if verify_cwd.is_none() {
                verify_cwd = verify_cwd_from_sources(&[Some(packet)]);
            }
            verify_commands.push(command.to_string());
        }
        if let Some(receipt) = path_value(Some(packet), &["receipt_command_or_path"])
            .and_then(Value::as_str)
            .and_then(non_empty)
        {
            if looks_like_command_payload(&receipt) {
                receipt_commands.push(receipt);
            } else {
                related_paths.push(receipt);
            }
        }
        let (packet_verify_specs, packet_receipt_specs) = command_specs_from_value(Some(packet))?;
        verify_command_specs.extend(packet_verify_specs);
        receipt_command_specs.extend(packet_receipt_specs);
    }

    let gap_state = if has_actionable_packet {
        Some("actionable".to_string())
    } else if packets.is_empty() {
        if !actionable_gaps_empty_queue_is_complete(artifact) {
            return Err(GapArtifactRejection::MalformedArtifact(
                "empty actionable-gaps report must carry completed zero-count summary",
            ));
        }
        Some("no_actionable_seam".to_string())
    } else if no_action_packets == packets.len() {
        Some("no_actionable_seam".to_string())
    } else {
        packets.iter().find_map(|packet| {
            packet
                .get("gap_state")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
    };

    Ok(PendingGapArtifact::ActionableGaps {
        common: ValidatedGapArtifactCommon {
            repair_kind,
            root: report_root.map(ToOwned::to_owned),
            language,
            language_status,
            gap_state,
            related_paths,
            static_limit_kinds: Vec::new(),
            has_text_static_limit: false,
            verify_cwd,
        },
        identities,
        verify_commands,
        receipt_commands,
        verify_command_specs,
        receipt_command_specs,
    })
}

fn report_has_run_limitations(artifact: &Value) -> bool {
    artifact
        .get("run_limitations")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}

fn actionable_gaps_runtime_status_is_editor_consumable(artifact: &Value) -> bool {
    if path_value(Some(artifact), &["run_status"])
        .and_then(Value::as_str)
        .and_then(non_empty)
        .is_some_and(|state| state != "full")
    {
        return false;
    }
    let runtime_status = artifact.get("runtime_status");
    if path_value(runtime_status, &["state"])
        .and_then(Value::as_str)
        .and_then(non_empty)
        .is_some_and(|state| state != "full")
    {
        return false;
    }
    !matches!(
        path_value(runtime_status, &["downstream_consumable"]).and_then(Value::as_bool),
        Some(false)
    )
}

fn actionable_gaps_empty_queue_is_complete(artifact: &Value) -> bool {
    let Some(summary) = artifact.get("summary") else {
        return false;
    };
    numeric_value(summary, &["actionable_gaps"]) == Some(0)
        && numeric_value(summary, &["packets_emitted"]) == Some(0)
}

fn numeric_value(value: &Value, path: &[&str]) -> Option<u64> {
    path_value(Some(value), path).and_then(Value::as_u64)
}

fn validate_actionable_packet_projection_fields(
    packet: &Value,
) -> Result<(), GapArtifactRejection> {
    require_actionable_packet_source(
        packet,
        &["repair_route_source"],
        "canonical_item.repair_route",
        "actionable packet must carry canonical repair_route_source",
    )?;
    if !path_value(Some(packet), &["verify_command_source"])
        .and_then(Value::as_str)
        .is_some_and(crate::domain::actionable_verify_source_is_supported)
    {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry supported verify_command_source",
        ));
    }
    if path_value(Some(packet), &["verify_command"])
        .and_then(Value::as_str)
        .is_some_and(crate::domain::verify_command_is_unbounded_repo_exposure_snapshot_compare)
    {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must not carry an unbounded verify_command",
        ));
    }
    if packet
        .get("public_projection_eligible")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must be public_projection_eligible",
        ));
    }
    if packet
        .get("projection_exclusion_reasons")
        .and_then(Value::as_array)
        .is_none_or(|reasons| !reasons.is_empty())
    {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must not carry projection_exclusion_reasons",
        ));
    }
    Ok(())
}

/// The actionable-packet render-field contract: the single ordered list of
/// fields a consumer needs to render a repair packet from an actionable-gaps
/// packet (RIPR-SPEC-0087 §8, issue #2028). The ingest boundary
/// (`validate_actionable_gaps`) and the command-time repair-packet renderer
/// (`lsp::backend`) both enforce exactly this set so the field list exists
/// once; neither may re-walk packet fields on its own.
pub(super) fn require_actionable_packet_render_fields(
    packet: &Value,
) -> Result<(), GapArtifactRejection> {
    require_actionable_packet_string(
        packet,
        &["canonical_gap_id"],
        "actionable packet must carry canonical_gap_id",
    )?;
    require_actionable_packet_string(
        packet,
        &["repair_kind"],
        "actionable packet must carry repair_kind",
    )?;
    require_actionable_packet_string(
        packet,
        &["verify_command"],
        "actionable packet must carry verify_command",
    )?;
    require_actionable_packet_string(
        packet,
        &["receipt_command"],
        "actionable packet must carry receipt_command",
    )?;
    require_actionable_packet_array(
        packet,
        &["must_not_change"],
        "actionable packet must carry must_not_change",
    )?;
    require_actionable_packet_array(
        packet,
        &["allowed_edit_surface"],
        "actionable packet must carry allowed_edit_surface",
    )?;
    require_actionable_packet_raw_evidence_refs(
        packet,
        &["raw_evidence_refs"],
        "actionable packet must carry raw_evidence_refs",
    )?;
    Ok(())
}

fn require_actionable_packet_repair_route(packet: &Value) -> Result<(), GapArtifactRejection> {
    let message = "actionable packet must carry structured repair_route";
    if !matches!(packet.get("repair_route"), Some(Value::Object(route)) if !route.is_empty()) {
        return Err(GapArtifactRejection::MalformedArtifact(message));
    }
    require_actionable_packet_string(packet, &["repair_route", "repair_kind"], message)?;
    require_actionable_packet_string(packet, &["repair_route", "target_test_type"], message)?;
    if require_actionable_packet_string(packet, &["repair_route", "assertion_shape"], message)
        .is_err()
        && require_actionable_packet_string(
            packet,
            &["repair_route", "suggested_assertion"],
            message,
        )
        .is_err()
    {
        return Err(GapArtifactRejection::MalformedArtifact(message));
    }
    Ok(())
}

fn require_actionable_packet_typed_related_target(
    packet: &Value,
) -> Result<(), GapArtifactRejection> {
    let Some(value) = path_value(Some(packet), &["related_test_or_observer"]) else {
        return Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry typed related_test_or_observer",
        ));
    };
    if actionable_packet_related_target_file(value).is_some() {
        Ok(())
    } else {
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry typed related_test_or_observer",
        ))
    }
}

fn require_actionable_packet_source(
    packet: &Value,
    path: &[&str],
    expected: &str,
    message: &'static str,
) -> Result<(), GapArtifactRejection> {
    if path_value(Some(packet), path).and_then(Value::as_str) == Some(expected) {
        Ok(())
    } else {
        Err(GapArtifactRejection::MalformedArtifact(message))
    }
}

fn validate_actionable_packet_languages(
    context: &GapArtifactValidationContext<'_>,
    packet: &Value,
) -> Result<(), GapArtifactRejection> {
    validate_language(
        context,
        language_from_value(packet)?,
        language_status_from_value(packet)?,
    )?;
    if let Some(findings) = packet.get("raw_findings").and_then(Value::as_array) {
        for finding in findings {
            validate_language(
                context,
                language_from_value(finding)?,
                language_status_from_value(finding)?,
            )?;
        }
    }
    Ok(())
}

fn record_is_actionable_for_editor(record: &Value) -> bool {
    record.get("gap_state").and_then(Value::as_str) == Some("actionable")
        && record.get("repairability").and_then(Value::as_str) == Some("repairable")
        && path_value(
            Some(record),
            &["projection_eligibility", "lsp_diagnostic", "eligible"],
        )
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn record_is_no_action(record: &Value) -> bool {
    record.get("repairability").and_then(Value::as_str) == Some("no_action")
        || matches!(
            record.get("gap_state").and_then(Value::as_str),
            Some(
                "already_improved"
                    | "already_observed"
                    | "baseline_only"
                    | "internal"
                    | "internal_only"
                    | "no_actionable_seam"
                    | "not_policy_targeted"
                    | "report_only"
                    | "resolved"
                    | "suppressed"
                    | "acknowledged"
                    | "waived"
            )
        )
}

fn packet_is_actionable(packet: &Value) -> bool {
    packet.get("gap_state").and_then(Value::as_str) == Some("actionable")
}

fn packet_is_no_action(packet: &Value) -> bool {
    matches!(
        packet.get("gap_state").and_then(Value::as_str),
        Some(
            "already_improved"
                | "already_observed"
                | "baseline_only"
                | "internal"
                | "internal_only"
                | "no_actionable_seam"
                | "not_policy_targeted"
                | "report_only"
                | "resolved"
                | "static_limit_only"
                | "suppressed"
                | "acknowledged"
                | "waived"
        )
    ) || matches!(
        packet.get("actionability").and_then(Value::as_str),
        Some("no_action" | "report_only" | "static_limit_only")
    )
}

fn require_actionable_packet_string(
    packet: &Value,
    path: &[&str],
    message: &'static str,
) -> Result<(), GapArtifactRejection> {
    let value = path_value(Some(packet), path)
        .and_then(Value::as_str)
        .and_then(non_empty)
        .filter(|value| !actionable_packet_guidance_is_missing(value))
        .ok_or(GapArtifactRejection::MalformedArtifact(message))?;
    if value.contains('\n') || value.contains('\r') {
        return Err(GapArtifactRejection::MalformedArtifact(message));
    }
    Ok(())
}

fn require_actionable_packet_array(
    packet: &Value,
    path: &[&str],
    message: &'static str,
) -> Result<(), GapArtifactRejection> {
    path_value(Some(packet), path)
        .and_then(Value::as_array)
        .filter(|values| !values.is_empty())
        .map(|_| ())
        .ok_or(GapArtifactRejection::MalformedArtifact(message))
}

fn require_actionable_packet_raw_evidence_refs(
    packet: &Value,
    path: &[&str],
    message: &'static str,
) -> Result<(), GapArtifactRejection> {
    let values = path_value(Some(packet), path)
        .and_then(Value::as_array)
        .filter(|values| !values.is_empty())
        .ok_or(GapArtifactRejection::MalformedArtifact(message))?;
    if values
        .iter()
        .all(actionable_packet_raw_evidence_ref_is_structured)
    {
        Ok(())
    } else {
        Err(GapArtifactRejection::MalformedArtifact(message))
    }
}

fn actionable_packet_raw_evidence_ref_is_structured(value: &Value) -> bool {
    let has_anchor = path_value(Some(value), &["file"])
        .or_else(|| path_value(Some(value), &["path"]))
        .or_else(|| path_value(Some(value), &["source_file"]))
        .and_then(Value::as_str)
        .and_then(non_empty)
        .is_some();
    let has_identity = path_value(Some(value), &["kind"])
        .or_else(|| path_value(Some(value), &["source_id"]))
        .or_else(|| path_value(Some(value), &["evidence_record_ref"]))
        .or_else(|| path_value(Some(value), &["canonical_gap_id"]))
        .and_then(Value::as_str)
        .and_then(non_empty)
        .is_some();
    has_anchor && has_identity
}

fn actionable_packet_guidance_is_missing(value: &str) -> bool {
    matches!(
        value.trim(),
        "" | "unknown"
            | "none"
            | "no_action"
            | "repair_route_unknown"
            | "repair_kind_unknown"
            | "receipt_command_unknown"
            | "receipt_path_unknown"
            | "confidence_basis_unknown"
            | "verify_command_unknown"
            | "target_test_type_unknown"
            | "target_test_shape_unknown"
            | "assertion_shape_unknown"
            | "recommended_repair_unknown"
    )
}

/// The files a packet names are defined once, in the shared source-subject
/// contract, so path safety, the stamp check, and the xtask stamp writer all
/// read the same shapes (#4544).
fn actionable_packet_related_paths(packet: &Value) -> Vec<String> {
    gap_source_subject::actionable_packet_named_paths(packet)
}

fn actionable_packet_related_target_file(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => actionable_packet_related_target_file_from_text(value),
        Value::Object(object) => object
            .get("file")
            .and_then(Value::as_str)
            .and_then(actionable_packet_workspace_relative_file_token),
        Value::Array(values) => values
            .iter()
            .find_map(actionable_packet_related_target_file),
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

fn actionable_packet_related_target_file_from_text(value: &str) -> Option<String> {
    if let Some((file, _)) = value.split_once("::") {
        return actionable_packet_workspace_relative_file_token(file);
    }
    actionable_packet_workspace_relative_file_token(value)
}

fn actionable_packet_workspace_relative_file_token(value: &str) -> Option<String> {
    let normalized = value.trim().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.chars().any(char::is_whitespace)
        || !normalized.contains('.')
    {
        return None;
    }
    if normalized
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return None;
    }
    Some(normalized)
}

fn validate_evidence_record(
    artifact: &Value,
    report_root: Option<&str>,
) -> Result<PendingGapArtifact, GapArtifactRejection> {
    let identity = identity_from_sources(&[
        Some(artifact),
        artifact.get("canonical_item"),
        artifact.get("identity"),
    ])
    .ok_or(GapArtifactRejection::MissingIdentity)?;
    let location = artifact.get("location");
    let canonical_item = artifact.get("canonical_item");
    let recommendation = artifact.get("recommendation");
    let related_paths = string_values(&[
        path_value(location, &["file"]),
        path_value(canonical_item, &["related_test", "file"]),
        path_value(recommendation, &["recommended_test", "file"]),
        path_value(recommendation, &["nearest_test_to_imitate", "file"]),
    ]);
    let verify_commands = string_values(&[
        path_value(canonical_item, &["verify_command"]),
        path_value(recommendation, &["verify_command"]),
    ]);
    let (verify_command_specs, receipt_command_specs) = command_specs_from_value(canonical_item)?;
    Ok(PendingGapArtifact::EvidenceRecord(
        ValidatedEvidenceRecordArtifact {
            common: ValidatedGapArtifactCommon {
                repair_kind: None,
                root: report_root.map(ToOwned::to_owned),
                language: language_from_value(artifact)?,
                language_status: language_status_from_value(artifact)?,
                gap_state: path_value(canonical_item, &["gap_state"])
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                related_paths,
                static_limit_kinds: Vec::new(),
                has_text_static_limit: false,
                verify_cwd: verify_cwd_from_sources(&[canonical_item, Some(artifact)]),
            },
            identity,
            verify_commands,
            verify_command_specs,
            receipt_command_specs,
        },
    ))
}

fn validate_agent_receipt(
    artifact: &Value,
    report_root: Option<&str>,
) -> Result<PendingGapArtifact, GapArtifactRejection> {
    let identity = identity_from_sources(&[Some(artifact), artifact.get("selected")])
        .ok_or(GapArtifactRejection::MissingIdentity)?;
    let inputs = artifact.get("inputs");
    let related_paths = string_values(&[
        path_value(inputs, &["receipt"]),
        path_value(inputs, &["verify"]),
        path_value(artifact.get("target"), &["file"]),
    ]);
    Ok(PendingGapArtifact::AgentReceipt(
        ValidatedAgentReceiptArtifact {
            common: ValidatedGapArtifactCommon {
                repair_kind: None,
                root: report_root.map(ToOwned::to_owned),
                language: language_from_value(artifact)?,
                language_status: language_status_from_value(artifact)?,
                gap_state: artifact
                    .get("movement")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                related_paths,
                static_limit_kinds: Vec::new(),
                has_text_static_limit: false,
                verify_cwd: None,
            },
            identity,
        },
    ))
}

fn command_specs_from_value(
    value: Option<&Value>,
) -> Result<(Vec<CommandSpec>, Vec<CommandSpec>), GapArtifactRejection> {
    let Some(command_specs) = value.and_then(|value| value.get("command_specs")) else {
        return Ok((Vec::new(), Vec::new()));
    };
    if !command_specs.is_object() {
        return Err(GapArtifactRejection::MalformedCommandPayload(
            "command_specs must be an object".to_string(),
        ));
    }
    let verify = parse_command_spec_collection(command_specs.get("verify"), "verify")?;
    let receipt = parse_command_spec_collection(command_specs.get("receipt"), "receipt")?;
    Ok((verify, receipt))
}

/// Return only the typed routes already validated from the matched snapshot
/// artifact, with their displays bound to `root` (#4001). Request-side
/// diagnostic data is never authoritative here.
pub(super) fn command_specs_for_projection(
    root: &Path,
    artifact: &ValidatedGapArtifact,
) -> Option<Value> {
    let verify = artifact.verify_command_specs();
    let receipt = artifact.receipt_command_specs();
    validate_typed_command_specs(verify, crate::domain::CommandRole::Verify).ok()?;
    validate_typed_command_specs(receipt, crate::domain::CommandRole::Receipt).ok()?;
    if verify.is_empty() || receipt.is_empty() {
        return None;
    }
    let verify = bound_command_specs(root, verify)?;
    let receipt = bound_command_specs(root, receipt)?;
    Some(serde_json::json!({
        "verify": command_spec_collection_value(&verify),
        "receipt": command_spec_collection_value(&receipt),
    }))
}

/// Bind one recorded command to the selected root (#4001), or `None` when it
/// is unsafe or names another root. The binder returns an unsafe payload
/// unchanged, so safety is checked first.
pub(super) fn bound_editor_command(root: &Path, command: &str) -> Option<String> {
    editor_command_is_safe(root, command)
        .then(|| bind_portable_command(root, command))
        .flatten()
}

/// One typed route with its display bound to `root` (#4001). Only the display
/// changes: the argv, working directory and expected writes stay portable, so
/// relocated checkouts keep one route identity. `None` when the display cannot
/// be bound, or the spec no longer validates once bound.
pub(super) fn bound_command_spec(root: &Path, spec: &CommandSpec) -> Option<CommandSpec> {
    let mut bound = spec.clone();
    bound.display = bound_editor_command(root, &spec.display)?;
    bound.validate().is_ok().then_some(bound)
}

/// Every route bound to `root`, or `None` when one of them cannot be: a
/// partial set would read as the whole recorded route.
pub(super) fn bound_command_specs(root: &Path, specs: &[CommandSpec]) -> Option<Vec<CommandSpec>> {
    specs
        .iter()
        .map(|spec| bound_command_spec(root, spec))
        .collect()
}

fn command_spec_collection_value(specs: &[CommandSpec]) -> Value {
    if specs.len() == 1 {
        serde_json::json!(specs[0])
    } else {
        serde_json::json!(specs)
    }
}

fn parse_command_spec_collection(
    value: Option<&Value>,
    field: &'static str,
) -> Result<Vec<CommandSpec>, GapArtifactRejection> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let values = match value {
        Value::Array(values) => values.iter().collect::<Vec<_>>(),
        Value::Object(_) => vec![value],
        Value::Null => Vec::new(),
        _ => {
            return Err(GapArtifactRejection::MalformedCommandPayload(format!(
                "command_specs.{field} must be an object or array"
            )));
        }
    };
    values
        .into_iter()
        .map(|value| {
            serde_json::from_value(value.clone()).map_err(|err| {
                GapArtifactRejection::MalformedCommandPayload(format!(
                    "command_specs.{field} must contain CommandSpec values: {err}"
                ))
            })
        })
        .collect()
}

fn validate_typed_command_specs(
    specs: &[CommandSpec],
    expected_role: crate::domain::CommandRole,
) -> Result<(), GapArtifactRejection> {
    for spec in specs {
        if spec.role != expected_role {
            return Err(GapArtifactRejection::MalformedCommandPayload(
                "typed command role does not match its route".to_string(),
            ));
        }
        spec.validate().map_err(|err| {
            GapArtifactRejection::MalformedCommandPayload(format!(
                "typed command spec failed validation: {err}"
            ))
        })?;
    }
    Ok(())
}

fn validate_schema(schema_version: Option<&str>) -> Result<(), GapArtifactRejection> {
    match schema_version {
        Some("0.1") => Ok(()),
        Some(version) => Err(GapArtifactRejection::UnsupportedSchema(version.to_string())),
        None => Err(GapArtifactRejection::UnsupportedSchema(
            "missing".to_string(),
        )),
    }
}

fn artifact_kind(artifact: &Value) -> Result<GapArtifactKind, GapArtifactRejection> {
    let kind = artifact.get("kind").and_then(Value::as_str);
    match kind {
        Some("first_useful_action") => Ok(GapArtifactKind::FirstUsefulAction),
        Some("gap_decision_ledger") => Ok(GapArtifactKind::GapDecisionLedger),
        Some("agent_receipt") => Ok(GapArtifactKind::AgentReceipt),
        Some(other) => Err(GapArtifactRejection::UnsupportedKind(other.to_string())),
        None if artifact.get("report").and_then(Value::as_str) == Some("actionable-gaps") => {
            Ok(GapArtifactKind::ActionableGaps)
        }
        None if artifact.get("evidence_path").is_some() && artifact.get("seam_id").is_some() => {
            Ok(GapArtifactKind::EvidenceRecord)
        }
        None => Err(GapArtifactRejection::UnsupportedKind("missing".to_string())),
    }
}

fn validate_report_root(
    root: &Path,
    report_root: Option<&str>,
) -> Result<(), GapArtifactRejection> {
    let Some(report_root) = report_root else {
        return Ok(());
    };
    if report_root == "." || normalize_path(root) == normalize_path(&root.join(report_root)) {
        return Ok(());
    }
    let candidate = Path::new(report_root);
    if candidate.is_absolute()
        && (normalize_path(candidate) == normalize_path(root)
            || gap_source_subject::same_root(root, candidate))
    {
        return Ok(());
    }
    Err(GapArtifactRejection::WrongRoot(report_root.to_string()))
}

fn validate_freshness(artifact: &Value) -> Result<(), GapArtifactRejection> {
    for path in [
        &["status"][..],
        &["freshness"][..],
        &["editor_context", "freshness"][..],
    ] {
        if path_value(Some(artifact), path).and_then(Value::as_str) == Some("stale") {
            return Err(GapArtifactRejection::StaleArtifact);
        }
    }
    Ok(())
}

fn validate_language(
    context: &GapArtifactValidationContext<'_>,
    language: Option<LanguageId>,
    language_status: Option<LanguageStatus>,
) -> Result<(), GapArtifactRejection> {
    let Some(language) = language else {
        return Ok(());
    };
    if !language.is_available() {
        return Err(GapArtifactRejection::UnavailableLanguage(
            language.as_str().to_string(),
        ));
    }
    if !language_enabled(context.enabled_languages, language) {
        return Err(GapArtifactRejection::DisabledLanguage(
            language.as_str().to_string(),
        ));
    }
    if language_status == Some(LanguageStatus::Preview) && language == LanguageId::Rust {
        return Err(GapArtifactRejection::MalformedArtifact(
            "rust gap artifacts must not be labeled preview",
        ));
    }
    Ok(())
}

fn language_enabled(enabled_languages: &[LanguageId], language: LanguageId) -> bool {
    enabled_languages.contains(&language)
        || (language == LanguageId::JavaScript
            && enabled_languages.contains(&LanguageId::TypeScript))
}

fn validate_paths(root: &Path, paths: &[String]) -> Result<(), GapArtifactRejection> {
    for path in paths {
        if !workspace_path_is_safe(root, path) {
            return Err(GapArtifactRejection::OutOfWorkspacePath(path.clone()));
        }
    }
    Ok(())
}

fn validate_commands(root: &Path, commands: &[String]) -> Result<(), GapArtifactRejection> {
    for command in commands {
        if !command_payload_is_safe(root, command) {
            return Err(GapArtifactRejection::MalformedCommandPayload(
                command.clone(),
            ));
        }
    }
    Ok(())
}

fn validate_static_limits(artifact: &Value) -> Result<(), GapArtifactRejection> {
    for kind in static_limit_kind_values(artifact) {
        if !known_static_limit_kind(&kind) {
            return Err(GapArtifactRejection::UnsupportedStaticLimitKind(kind));
        }
    }
    Ok(())
}

fn normalize_static_limits(artifact: &Value, common: &mut ValidatedGapArtifactCommon) {
    let mut seen = BTreeSet::new();
    for kind in static_limit_kind_values(artifact) {
        if seen.insert(kind.clone()) {
            common.static_limit_kinds.push(kind);
        }
    }
    common.has_text_static_limit = contains_text_static_limit(artifact);
}

fn identity_from_sources(sources: &[Option<&Value>]) -> Option<GapArtifactIdentity> {
    let canonical_gap_id = string_from_sources(sources, &["canonical_gap_id"])
        .or_else(|| string_from_sources(sources, &["identity", "canonical_gap_id"]))
        .or_else(|| string_from_sources(sources, &["evidence_record", "canonical_gap_id"]));
    let seam_id = string_from_sources(sources, &["seam_id"]);
    let finding_id = string_from_sources(sources, &["finding_id"]);
    if canonical_gap_id.is_none() && seam_id.is_none() && finding_id.is_none() {
        return None;
    }
    Some(GapArtifactIdentity {
        canonical_gap_id,
        seam_id,
        finding_id,
    })
}

fn language_from_value(value: &Value) -> Result<Option<LanguageId>, GapArtifactRejection> {
    let language = value.get("language").and_then(Value::as_str);
    match language {
        None => Ok(None),
        Some("rust") => Ok(Some(LanguageId::Rust)),
        Some("typescript") => Ok(Some(LanguageId::TypeScript)),
        Some("javascript") => Ok(Some(LanguageId::JavaScript)),
        Some("python") => Ok(Some(LanguageId::Python)),
        Some(other) => Err(GapArtifactRejection::MalformedArtifact(match other {
            "" => "language must not be empty",
            _ => "unsupported language",
        })),
    }
}

fn language_from_actionable_packet(
    packet: &Value,
) -> Result<Option<LanguageId>, GapArtifactRejection> {
    if let Some(language) = language_from_value(packet)? {
        return Ok(Some(language));
    }
    packet
        .get("raw_findings")
        .and_then(Value::as_array)
        .and_then(|findings| {
            findings
                .iter()
                .find_map(|finding| language_from_value(finding).transpose())
        })
        .transpose()
}

fn language_status_from_value(
    value: &Value,
) -> Result<Option<LanguageStatus>, GapArtifactRejection> {
    match value.get("language_status").and_then(Value::as_str) {
        None => Ok(None),
        Some("stable") => Ok(Some(LanguageStatus::Stable)),
        Some("preview") => Ok(Some(LanguageStatus::Preview)),
        Some(_) => Err(GapArtifactRejection::MalformedArtifact(
            "unsupported language_status",
        )),
    }
}

fn language_status_from_actionable_packet(
    packet: &Value,
) -> Result<Option<LanguageStatus>, GapArtifactRejection> {
    if let Some(status) = language_status_from_value(packet)? {
        return Ok(Some(status));
    }
    packet
        .get("raw_findings")
        .and_then(Value::as_array)
        .and_then(|findings| {
            findings
                .iter()
                .find_map(|finding| language_status_from_value(finding).transpose())
        })
        .transpose()
}

fn string_values(values: &[Option<&Value>]) -> Vec<String> {
    values
        .iter()
        .filter_map(|value| value.and_then(Value::as_str))
        .filter_map(non_empty)
        .collect()
}

/// The nested-project directory a record's verify command runs from, in the
/// spellings producers use: a top-level `verify_cwd` (gap ledger, seam
/// packets), a repair card's `verify_cwd`, or a card's `verify.cwd` (#18020).
fn verify_cwd_from_sources(sources: &[Option<&Value>]) -> Option<String> {
    [
        &["verify_cwd"][..],
        &["repair_card", "verify_cwd"][..],
        &["verify", "cwd"][..],
    ]
    .iter()
    .find_map(|path| string_from_sources(sources, path))
}

fn string_from_sources(sources: &[Option<&Value>], path: &[&str]) -> Option<String> {
    sources
        .iter()
        .find_map(|source| path_value(*source, path).and_then(Value::as_str))
        .and_then(non_empty)
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn path_value<'a>(value: Option<&'a Value>, path: &[&str]) -> Option<&'a Value> {
    let mut current = value?;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

pub(super) fn workspace_path_is_safe(root: &Path, raw: &str) -> bool {
    let path_text = path_part(raw).trim();
    if path_text.is_empty() || path_text.contains('\n') || path_text.contains('\r') {
        return false;
    }
    let path = Path::new(path_text);
    if path.is_absolute() {
        return is_inside_workspace(root, path);
    }
    !path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    })
}

fn path_part(raw: &str) -> &str {
    raw.split_once("::").map_or(raw, |(path, _)| path)
}

pub(super) fn command_payload_is_safe(root: &Path, command: &str) -> bool {
    command_payload_is_safe_for(root, command, cfg!(windows))
}

/// Pure host-parameterised core of [`command_payload_is_safe`]. `windows`
/// selects the console quoting form the #7729 renderer emits; bash (`false`)
/// keeps the existing single-quote tokenizer so Linux tests stay byte-stable
/// (#8153).
fn command_payload_is_safe_for(root: &Path, command: &str, windows: bool) -> bool {
    let trimmed = command.trim();
    // Control and invisible formatting characters act on the terminal the
    // command is pasted into, or hide part of it from the reader; no producer
    // writes one.
    if trimmed.is_empty()
        || trimmed.chars().any(|character| {
            character == '\n' || crate::agent::loop_commands::needs_terminal_escape(character)
        })
    {
        return false;
    }
    let Some(trimmed) = strip_workspace_redirect_for(root, trimmed, windows) else {
        return false;
    };
    if trimmed
        .chars()
        .any(|character| matches!(character, ';' | '&' | '|' | '`' | '\0'))
    {
        return false;
    }
    if !literal_metacharacters_are_quoted_for(trimmed, &['$', '(', ')', '<', '>'], windows) {
        return false;
    }
    if trimmed.contains("../") || trimmed.contains("..\\") {
        return false;
    }
    let tokens = command_tokens_for(trimmed, windows);
    if !command_program_is_allowed(root, &tokens) {
        return false;
    }
    for index in 0..tokens.len() {
        if tokens[index] == "--root" {
            let Some(root_arg) = tokens.get(index + 1) else {
                return false;
            };
            if root_arg != "."
                && normalize_path(Path::new(root_arg)) != normalize_path(root)
                && !workspace_path_is_safe(root, root_arg)
            {
                return false;
            }
        }
    }
    true
}

/// Bind a portable artifact command to the selected workspace root (#4001).
///
/// Gap artifacts record `--root .` routes (their typed `CommandSpec` runs
/// with the working directory at the repository root). A command copied from
/// the editor runs from whatever directory the user pastes it into, so the
/// display names the selected workspace instead: `--root .` becomes the bound
/// root and a relative redirect target is anchored under it, like every other
/// editor command (#3948). A command that is not a safe payload, or carries
/// no `--root` at all, is returned unchanged so the validator still sees it
/// as written (producer commands without `--root` are workspace-relative test
/// runners or `ripr outcome`). `--root ./` binds like `--root .`; any other
/// root (`./sub`, `sub`, a foreign absolute path) and any `--root=<path>`
/// spelling is withheld (#17999). A `--root .` route that cannot be bound,
/// including a mixed-quote spelling `command_tokens` still reads as
/// `--root .`, is withheld (`None`) rather than shown portable, since a pasted portable
/// route analyzes whatever directory the terminal is in.
pub(super) fn bind_portable_command(root: &Path, command: &str) -> Option<String> {
    bind_portable_command_for(root, command, cfg!(windows))
}

/// The workspace root as a command may name it, or `None` when the editor
/// could not copy it. These are the characters the VS Code client refuses in a
/// selected root (`selectedCommandRoots`): `'` and `\` need escapes that read
/// differently across shells, and the rest end or alter a quoted span.
fn copyable_bound_root(root: &Path) -> Option<String> {
    let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    let refused = bound.chars().any(|ch| {
        crate::agent::loop_commands::needs_terminal_escape(ch)
            || matches!(
                ch,
                '\'' | '"' | '\\' | '`' | '\n' | '\r' | '\0' | '\u{2018}'..='\u{201f}'
            )
    });
    (!refused).then_some(bound)
}

/// `--root <workspace>` for a next-step command the server prints itself
/// (#18179), shell-quoted for `windows`. `None` withholds the flag when the
/// root is one the editor could not copy; the caller then names the workspace
/// root in words instead of printing a portable `--root .` that an editor
/// terminal opened elsewhere would resolve against the wrong directory.
pub(super) fn workspace_root_flag_for(root: &Path, windows: bool) -> Option<String> {
    let bound = copyable_bound_root(root)?;
    Some(format!(
        "--root {}",
        crate::agent::loop_commands::shell_arg_for(&bound, windows)
    ))
}

/// Pure host-parameterised core of [`bind_portable_command`]. `windows`
/// selects the #7729 console quoting form (`shell_arg_for`); bash stays on
/// the existing tokenizer so a Linux run can prove both hosts (#8153).
fn bind_portable_command_for(root: &Path, command: &str, windows: bool) -> Option<String> {
    let trimmed = command.trim();
    // The `'\''` apostrophe escape is a bash quoting construct no Windows
    // console reads either, and the token scan cannot follow it on any
    // host, so a command carrying it is withheld rather than guessed at
    // (#8509). Detect it on the raw spelling, ahead of the safety check:
    // under Windows literal-`\` tokenization the idiom unbalances the quote
    // walk (its closer reads as an opener), so the token scan cannot be
    // the detector there.
    if trimmed.contains("'\\''") {
        return None;
    }
    if !command_payload_is_safe_for(root, trimmed, windows) {
        return Some(command.to_string());
    }
    let (body, redirect) = split_producer_stdout_redirect(trimmed)?;
    // Any root other than the portable `.` / `./` or the selected workspace
    // root itself (a re-read bound command) would run a pasted command against
    // a different directory, so the route is withheld (#17999).
    if command_names_foreign_root(root, body, windows) {
        return None;
    }
    // Only a top-level `--root .` pair is the route's root; the same text
    // inside a quoted argument (a recorded `--verify-command '...'`) is data.
    // A whole token written `'.'` is the same root once the shell unquotes it.
    // The bash token scan does not decode `\` escapes (a producer's `'\''` for
    // an apostrophe reopens a quote), so a bash body carrying one is not
    // split here: its `--root .` route, if any, is withheld rather than
    // guessed at. Windows bodies skip this branch and read the same
    // literal-`\` tokens in the dot scan below (#8153); the `'\''`
    // apostrophe escape is a bash quoting construct no Windows console
    // reads either, and it is withheld up front on the raw spelling (#8509),
    // so this branch needs no idiom clause.
    if body.contains('\\') && !windows {
        // Literal forms catch producer `--root .` / simply quoted `.`. Mixed-quote
        // spellings such as `"--root"'' .` are not those substrings, so also
        // consult the same unquoted tokens `command_payload_is_safe` uses.
        let portable = ["--root .", "--root '.'", "--root \".\""]
            .iter()
            .any(|form| body.contains(form))
            || command_tokens_for(body, windows)
                .windows(2)
                .any(|pair| pair[0] == "--root" && is_portable_root_value(&pair[1]));
        return (!portable).then(|| command.to_string());
    }
    let spans = top_level_token_spans(body);
    // Decide on the same unquoted tokens `command_payload_is_safe` uses. A
    // mixed-quote spelling such as `.''` or `"--root"''` still unquotes to a
    // portable `--root .` pair, but `literal_token` cannot read it to rewrite,
    // so the route is withheld rather than shown unbound (#7054).
    let mut dots = Vec::new();
    let mut unreadable_portable_root = false;
    for pair in spans.windows(2) {
        let flag = &body[pair[0].clone()];
        let value = &body[pair[1].clone()];
        if !token_unquotes_to_for(flag, "--root", windows)
            || !(token_unquotes_to_for(value, ".", windows)
                || token_unquotes_to_for(value, "./", windows))
        {
            continue;
        }
        if literal_token(flag) == Some("--root")
            && literal_token(value).is_some_and(is_portable_root_value)
        {
            dots.push(pair[1].clone());
        } else {
            unreadable_portable_root = true;
        }
    }
    if unreadable_portable_root {
        return None;
    }
    // Producers write `--root .`; a `--root=.` spelling is still portable but
    // is not rewritten, so its route is withheld rather than passed through.
    if spans
        .iter()
        .any(|span| token_unquotes_to_for(&body[span.clone()], "--root=.", windows))
    {
        return None;
    }
    let [dot] = dots.as_slice() else {
        // No portable root passes through; two are ambiguous and withheld.
        return dots.is_empty().then(|| command.to_string());
    };
    // Any other top-level root would compete with the bound one.
    let roots = spans
        .iter()
        .map(|span| body[span.clone()].replace(['\'', '"'], ""))
        .filter(|token| token == "--root" || token.starts_with("--root="))
        .count();
    if roots > 1 {
        return None;
    }
    // A word starting with `#` begins a shell comment, which could hide the
    // bound root and run the command in the paste directory instead.
    if spans.iter().any(|span| body[span.clone()].starts_with('#')) {
        return None;
    }
    let dot = dot.clone();
    let bound = copyable_bound_root(root)?;
    let bound_arg = crate::agent::loop_commands::shell_arg_for(&bound, windows);
    let (before, after) = (&body[..dot.start], &body[dot.end..]);
    let mut display = format!("{before}{bound_arg}{after}");
    // The bound root is renderer-owned and `shell_arg`-quoted, so a workspace
    // path's `&` or `;` is inert; re-check everything else with the portable
    // root in its place. The anchored redirect is checked as rendered.
    let mut probe = format!("{before}.{after}");
    if let Some(tail) = redirect {
        let target = shell_arg_token_for(tail, windows)?;
        let anchored = crate::agent::loop_commands::shell_arg_for(
            &crate::agent::loop_commands::anchored_redirect_target(&bound, target),
            windows,
        );
        display.push_str(" > ");
        display.push_str(&anchored);
        probe.push_str(" > ");
        probe.push_str(&anchored);
    }
    command_payload_is_safe_for(root, &probe, windows).then_some(display)
}

/// The two spellings of the portable root a producer's command may carry.
fn is_portable_root_value(value: &str) -> bool {
    matches!(value, "." | "./")
}

/// Whether the command's top-level tokens name a root the binder must not
/// pass through: a `--root=<path>` spelling (never rewritten; the CLI takes
/// `--root <path>`), or a `--root <path>` value that is neither the portable
/// `.` / `./` nor the selected workspace root (`./sub`, `sub`, another
/// absolute path). A pasted command would analyze that other directory while
/// the editor display claims the selected workspace (#17999). A command with
/// no `--root` is workspace-relative by producer contract (test runners,
/// `ripr outcome`) and is not a foreign root.
fn command_names_foreign_root(root: &Path, body: &str, windows: bool) -> bool {
    let tokens = command_tokens_for(body, windows);
    tokens.iter().enumerate().any(|(index, token)| {
        if token.starts_with("--root=") {
            return true;
        }
        token == "--root"
            && tokens.get(index + 1).is_some_and(|value| {
                !is_portable_root_value(value)
                    && normalize_path(Path::new(value)) != normalize_path(root)
            })
    })
}

/// Whether a command read back from editor data is safe to offer: either a
/// safe artifact payload, or exactly what `bind_portable_command` renders
/// from one. Diagnostics data carries bound commands, and a workspace path's
/// quoted `&` or `;` would fail the payload check on its own (#4001).
pub(super) fn editor_command_is_safe(root: &Path, command: &str) -> bool {
    editor_command_is_safe_for(root, command, cfg!(windows))
}

fn editor_command_is_safe_for(root: &Path, command: &str, windows: bool) -> bool {
    if command_payload_is_safe_for(root, command, windows) {
        return true;
    }
    let trimmed = command.trim();
    let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    let needle = format!(
        " --root {}",
        crate::agent::loop_commands::shell_arg_for(&bound, windows)
    );
    let Some(at) = trimmed.find(&needle) else {
        return false;
    };
    let portable = format!(
        "{} --root .{}",
        &trimmed[..at],
        &trimmed[at + needle.len()..]
    );
    command_payload_is_safe_for(root, &portable, windows)
        && bind_portable_command_for(root, &portable, windows).as_deref() == Some(trimmed)
}

/// Byte spans of the whitespace-separated shell tokens of `command`. A quoted
/// span, including its whitespace, stays inside one token.
fn top_level_token_spans(command: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut quote = None;
    let mut start = None;
    for (index, character) in command.char_indices() {
        match (quote, character) {
            (Some(active), value) if value == active => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => {
                quote = Some(character);
                start.get_or_insert(index);
            }
            (None, value) if value.is_whitespace() => {
                if let Some(begin) = start.take() {
                    spans.push(begin..index);
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    if let Some(begin) = start {
        spans.push(begin..command.len());
    }
    spans
}

/// The literal text of one shell token: bare text, or one whole quoted span
/// with no other quote. Any other mix of quotes is not read.
fn literal_token(token: &str) -> Option<&str> {
    if !token.contains(['\'', '"']) {
        return Some(token);
    }
    ['\'', '"'].into_iter().find_map(|quote| {
        let inner = token.strip_prefix(quote)?.strip_suffix(quote)?;
        (!inner.contains(['\'', '"'])).then_some(inner)
    })
}

/// Whether one top-level token unquotes to `expected` under the same quote
/// pairing `command_tokens` / `command_payload_is_safe` use. Mixed quotes that
/// collapse to a single word are visible here even when `literal_token` is not.
fn token_unquotes_to_for(token: &str, expected: &str, windows: bool) -> bool {
    matches!(command_tokens_for(token, windows).as_slice(), [word] if word == expected)
}

/// Split off the one stdout redirect the producers append (#4306 persists
/// `agent verify` output where the receipt reads it; #3938 anchors that
/// target at the resolved `--root`). Returns the command body, which the
/// caller still validates in full, or `None` when a redirect is present but
/// is not exactly one trailing `> <target>` whose target is a single
/// `shell_arg`-rendered token naming a file under `<root>/target/ripr/`.
/// A command without `>` passes through unchanged.
#[cfg(test)]
fn strip_workspace_redirect<'a>(root: &Path, command: &'a str) -> Option<&'a str> {
    strip_workspace_redirect_for(root, command, cfg!(windows))
}

fn strip_workspace_redirect_for<'a>(
    root: &Path,
    command: &'a str,
    windows: bool,
) -> Option<&'a str> {
    let (body, redirect) = split_producer_stdout_redirect(command)?;
    if !literal_metacharacters_are_quoted_for(body, &['>'], windows) {
        return None;
    }
    let Some(tail) = redirect else {
        return Some(body);
    };
    let target = shell_arg_token_for(tail, windows)?;
    redirect_target_is_ripr_artifact(root, target).then_some(body)
}

/// Locate the producer's one space-delimited stdout operator using the same
/// top-level token spans as portable-root binding. A quoted `>` is argument
/// data; this split grants no allowance for active operators in the body or
/// unsafe redirect targets. Those remain the existing validators' decision.
fn split_producer_stdout_redirect(command: &str) -> Option<(&str, Option<&str>)> {
    let spans = top_level_token_spans(command);
    let redirects = spans
        .iter()
        .filter(|span| &command[(*span).clone()] == ">")
        .collect::<Vec<_>>();
    let redirect = match redirects.as_slice() {
        [] => return Some((command, None)),
        [redirect] => *redirect,
        _ => return None,
    };
    // Preserve the existing literal ` > ` producer form. Joined, append and
    // stderr operators are not stdout redirects under this display contract.
    if redirect.start == 0
        || command.as_bytes().get(redirect.start - 1) != Some(&b' ')
        || command.as_bytes().get(redirect.end) != Some(&b' ')
    {
        return None;
    }
    Some((
        &command[..redirect.start - 1],
        Some(&command[redirect.end + 1..]),
    ))
}

/// Undo `loop_commands::shell_arg` for one token: bare when every character is
/// in `[A-Za-z0-9._/:-]`, otherwise one host-quoted span. Bash keeps the
/// single-quoted form with no embedded quote (the `'\''` escape is refused
/// rather than decoded). The Windows console form is one double-quoted span
/// whose interior is a substring of the token: `""` doubling and a doubled
/// trailing separator run need an owned decode, so those stay withheld
/// here rather than growing a fourth parser (#8153).
pub(super) fn shell_arg_token(token: &str) -> Option<&str> {
    shell_arg_token_for(token, cfg!(windows))
}

fn shell_arg_token_for(token: &str, windows: bool) -> Option<&str> {
    let bare = |value: &str| {
        !value.is_empty()
            && value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
    };
    if bare(token) {
        return Some(token);
    }
    if windows && let Some(inner) = windows_console_arg_token(token) {
        return Some(inner);
    }
    // `$` / backtick values keep the single-quote form on Windows.
    let inner = token.strip_prefix('\'')?.strip_suffix('\'')?;
    // PowerShell also closes a `'` span on a typographic quote (U+2018-U+201F),
    // which would expose the rest of the target as commands; mirrors
    // `literal_metacharacters_are_single_quoted` and the VS Code client's `redirectTailPath`.
    if inner.is_empty()
        || inner.contains(['\'', '\0', '\n', '\r'])
        || inner.contains(|ch: char| ('\u{2018}'..='\u{201f}').contains(&ch))
    {
        return None;
    }
    Some(inner)
}

/// Substring decode of a Windows console token that does not need owned
/// recovery (`""` doubling or a doubled trailing `\` run). The recovery
/// parser remains the authority for those shapes.
fn windows_console_arg_token(token: &str) -> Option<&str> {
    let inner = token.strip_prefix('"')?.strip_suffix('"')?;
    if inner.is_empty()
        || inner.contains(['"', '\0', '\n', '\r'])
        || inner.ends_with('\\')
        || inner.contains(|ch: char| ('\u{2018}'..='\u{201f}').contains(&ch))
    {
        return None;
    }
    Some(inner)
}

fn redirect_target_is_ripr_artifact(root: &Path, target: &str) -> bool {
    let path = Path::new(target);
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
        || !is_inside_workspace(root, path)
    {
        return false;
    }
    let relative = if path.is_absolute() {
        let canonical_root = std::fs::canonicalize(root).ok();
        match path.strip_prefix(root).ok().or_else(|| {
            canonical_root
                .as_deref()
                .and_then(|canonical| path.strip_prefix(canonical).ok())
        }) {
            Some(relative) => relative.to_path_buf(),
            None => return false,
        }
    } else {
        path.to_path_buf()
    };
    let mut components = relative.components();
    matches!(components.next(), Some(Component::Normal(first)) if first == "target")
        && matches!(components.next(), Some(Component::Normal(second)) if second == "ripr")
        && components.next().is_some()
}

/// Substitution punctuation and literal comparison operators in producer
/// identities may appear only inside a quoted span, where `shell_arg` puts
/// them (a gap id such as `'...:len(x)'` or `'...:amount>=threshold'`).
///
/// Bash: that span is inert in bash, zsh, fish and PowerShell only when the
/// command has no `"`, `\` or typographic quote, so those refuse the
/// allowance, as does an unterminated span. Mirrors the VS Code client's
/// `hasUnsafeShellMetacharacter` (#4225, #4239).
///
/// Windows console form (#8153): `"` and `\` are the quoting/separator
/// machinery, not automatic refuse. Quote tracking reuses the recovery
/// parser's rules (literal backslashes, `""` doubling, even trailing
/// separator runs). `$` inside double quotes is expansion, so it stays
/// refused; `$` inside single quotes remains data (the renderer keeps that
/// form for `$` / backtick values).
fn literal_metacharacters_are_quoted_for(
    command: &str,
    characters: &[char],
    windows: bool,
) -> bool {
    if !windows {
        return literal_metacharacters_are_single_quoted(command, characters);
    }
    literal_metacharacters_are_windows_console_quoted(command, characters)
}

fn literal_metacharacters_are_single_quoted(command: &str, characters: &[char]) -> bool {
    let is_metacharacter = |character: char| characters.contains(&character);
    if !command.contains(is_metacharacter) {
        return true;
    }
    if command.contains(|character| matches!(character, '"' | '\\' | '\u{2018}'..='\u{201f}')) {
        return false;
    }
    let spans: Vec<&str> = command.split('\'').collect();
    spans.len() % 2 == 1
        && spans
            .iter()
            .step_by(2)
            .all(|span| !span.contains(is_metacharacter))
}

/// Windows console quote walk for [`literal_metacharacters_are_quoted_for`].
/// Tracks regions with the same three recovery-parser rules as
/// `command_specs::shell_words_for(..., true)`.
fn literal_metacharacters_are_windows_console_quoted(command: &str, characters: &[char]) -> bool {
    let is_metacharacter = |character: char| characters.contains(&character);
    if !command.contains(is_metacharacter) {
        return true;
    }
    if command.contains(|character: char| ('\u{2018}'..='\u{201f}').contains(&character)) {
        return false;
    }
    let mut chars = command.chars().peekable();
    let mut quote = None;
    while let Some(character) = chars.next() {
        match (quote, character) {
            (Some('\''), '\'') => quote = None,
            (Some('"'), '"') if chars.peek() == Some(&'"') => {
                let _ = chars.next();
            }
            (Some('"'), '\\') => {
                let mut run = 1;
                while chars.peek() == Some(&'\\') {
                    let _ = chars.next();
                    run += 1;
                }
                if chars.peek() == Some(&'"') && run % 2 == 0 {
                    quote = None;
                    let _ = chars.next();
                }
            }
            (Some(active), value) if value == active => quote = None,
            (Some('"'), '$') if is_metacharacter('$') => return false,
            (Some(_), value) if is_metacharacter(value) => {}
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, value) if is_metacharacter(value) => return false,
            (None, _) => {}
        }
    }
    quote.is_none()
}

/// Host-parameterised command words for the binder. Bash keeps
/// [`command_tokens`] so existing tests stay byte-stable. Windows prefers
/// the shared recovery parser and only falls back when that parser withholds
/// quoted comparison operators that the binder treats as data (#8153).
fn command_tokens_for(command: &str, windows: bool) -> Vec<String> {
    if !windows {
        return command_tokens(command);
    }
    crate::agent::command_specs::shell_words_for(command, true)
        .unwrap_or_else(|| windows_console_words_allowing_quoted_operators(command))
}

/// Recovery-parser Windows console walk (`literal \\`, `""` doubling, even
/// trailing-separator runs) without the quoted-operator abort.
/// `shell_words_for(..., true)` returns `None` for quoted `>` / `$` / `()`;
/// gap identities keep those as data. This is that parser's quote rules, not a
/// fourth dialect.
fn windows_console_words_allowing_quoted_operators(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut chars = command.chars().peekable();
    while let Some(character) = chars.next() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match (quote, character) {
            (Some('\''), '\\') => current.push(character),
            (Some('"'), '\\') => {
                let mut run = 1;
                while chars.peek() == Some(&'\\') {
                    let _ = chars.next();
                    run += 1;
                }
                if chars.peek() == Some(&'"') && run % 2 == 0 {
                    current.push_str(&"\\".repeat(run / 2));
                    quote = None;
                    let _ = chars.next();
                } else {
                    current.push_str(&"\\".repeat(run));
                }
            }
            (Some('"'), '"') if chars.peek() == Some(&'"') => {
                current.push('"');
                let _ = chars.next();
            }
            // This walk is Windows-only (see `command_tokens_for`): the
            // console keeps an unquoted backslash literal, matching
            // `shell_words_for(..., true)`, so a pasted native path stays
            // one token. The `escaped` state survives only for parity with
            // that parser's shape; no arm sets it on this host.
            (None, '\\') => current.push(character),
            (_, '\\') => escaped = true,
            (Some(active), value) if value == active => quote = None,
            (Some(_), value) => current.push(value),
            (None, '\'' | '"') => quote = Some(character),
            (None, value) if value.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            (None, '>') => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                words.push(">".to_string());
            }
            (None, value) => current.push(value),
        }
    }
    if escaped || quote.is_some() {
        return Vec::new();
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn command_program_is_allowed(root: &Path, tokens: &[String]) -> bool {
    let words = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    match words.as_slice() {
        // The Cargo commands a producer writes run this workspace's tests or
        // its `xtask`. Others install, fetch or publish packages, and an
        // option such as `--config` can name another program to run (#17514).
        ["cargo", "test" | "xtask", arguments @ ..]
        | ["cargo", "nextest", "run", arguments @ ..] => {
            return arguments
                .iter()
                .take_while(|word| **word != "--")
                .all(|word| cargo_option_is_allowed(word) && names_no_outside_path(root, word));
        }
        ["cargo", ..] => return false,
        // A report command must not write or read outside the workspace.
        ["ripr", arguments @ ..] => {
            return arguments
                .iter()
                .all(|word| names_no_outside_path(root, word));
        }
        _ => {}
    }
    // A producer's test-runner command names package-relative test paths and
    // node ids only, plus the package-local config its own script names; any
    // other option token could load a config, plugin or module,
    // and an absolute or parent path could run tests outside the package.
    test_runner_arguments(&without_script_config(&words)).is_some_and(|arguments| {
        arguments
            .iter()
            .all(|word| test_argument_is_package_local(word))
    })
}

/// Not an option that changes which program or build directory Cargo uses.
fn cargo_option_is_allowed(word: &str) -> bool {
    !["--config", "--target-dir", "-Z", "-C"]
        .iter()
        .any(|option| word.starts_with(option))
}

/// Whether `word`, or the value of an `--option=value` word, is anything but
/// an absolute or home path outside the workspace.
fn names_no_outside_path(root: &Path, word: &str) -> bool {
    let value = match word.split_once('=') {
        Some((option, value)) if option.starts_with('-') => value,
        _ => word,
    };
    let drive_path = matches!(value.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
    if value.starts_with('~') {
        return false;
    }
    !(value.starts_with(['/', '\\']) || drive_path) || is_inside_workspace(root, Path::new(value))
}

fn test_argument_is_package_local(word: &str) -> bool {
    let drive_path = matches!(word.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    // `../` inside an argument is already refused for the whole command.
    !(word.starts_with(['-', '/', '\\', '~']) || drive_path || word == "..")
}

/// The arguments after a test-runner verify command's program, or `None` when
/// the command is not one of the runners the preview-language producers emit.
fn test_runner_arguments<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    match words {
        ["pytest", arguments @ ..] | ["python", "-m", "unittest" | "pytest", arguments @ ..] => {
            Some(arguments)
        }
        // Django's own runner for a Django unittest route (#18098): the
        // project's `manage.py`, relative to the command's directory, takes
        // the same dotted unittest labels.
        ["python", "manage.py", "test", arguments @ ..] => Some(arguments),
        // The project venv interpreter the Python producer selected
        // statically at the root (#13801); root-relative by construction.
        [
            ".venv/bin/python" | "venv/bin/python",
            "-m",
            "pytest" | "unittest",
            arguments @ ..,
        ] => Some(arguments),
        // TypeScript verify commands (RIPR-SPEC-0085). Package scripts first,
        // so `yarn test` is not read as a `yarn <bin>` launch.
        ["bun" | "yarn", "test", arguments @ ..]
        | ["npm" | "pnpm", "test", "--", arguments @ ..]
        | ["node", "--test", arguments @ ..] => Some(arguments),
        // Only launchers that run the package's installed binary: `npx`
        // without `--no-install` and `bunx` fetch a missing package.
        ["npx", "--no-install", binary @ ..]
        | ["pnpm", "exec", binary @ ..]
        | ["bun", "run", binary @ ..]
        | ["yarn", binary @ ..] => match binary {
            // The two options a producer emits: a single-file Jest run turns
            // coverage off so a global threshold cannot fail it (#17346), and
            // names a path Jest would misread as a pattern literally (#20657).
            [
                "jest",
                "--coverage=false",
                "--runTestsByPath",
                arguments @ ..,
            ]
            | ["jest", "--coverage=false", arguments @ ..]
            | ["jest" | "ava" | "mocha", arguments @ ..]
            | ["vitest", "run", arguments @ ..]
            | ["vp", "test", "run", arguments @ ..] => Some(arguments),
            _ => None,
        },
        _ => None,
    }
}

/// The words without the one `--config <path>` the TypeScript producer puts
/// directly after `jest` or `vitest run` when `scripts.test` names a config
/// (#17346). A path outside the package stays, and is refused as an option.
/// For Jest the producer's `--coverage=false` must follow.
fn without_script_config<'a>(words: &[&'a str]) -> Vec<&'a str> {
    use crate::domain::verify_config_path_is_package_local as is_local;

    let flag_at = match words {
        ["npx", "--no-install", binary @ ..]
        | ["pnpm", "exec", binary @ ..]
        | ["bun", "run", binary @ ..]
        | ["yarn", binary @ ..] => {
            let launcher = words.len() - binary.len();
            match binary {
                ["jest", "--config", config, "--coverage=false", ..] if is_local(config) => {
                    Some(launcher + 1)
                }
                ["vitest", "run", "--config", config, ..] if is_local(config) => Some(launcher + 2),
                _ => None,
            }
        }
        _ => None,
    };
    let mut words = words.to_vec();
    if let Some(at) = flag_at {
        words.drain(at..at + 2);
    }
    words
}

fn looks_like_command_payload(value: &str) -> bool {
    let trimmed = value.trim_start();
    trimmed.starts_with("cargo ")
        || trimmed.starts_with("ripr ")
        || trimmed.starts_with("pytest ")
        || crate::domain::is_python_unittest_style_verify_command(trimmed)
        || crate::domain::is_pytest_verify_command(trimmed)
}

fn is_inside_workspace(root: &Path, path: &Path) -> bool {
    super::uri::path_is_within_root(root, path)
}

fn normalize_path(path: &Path) -> String {
    crate::output::path::path_identity_key(path)
}

fn static_limit_kind_values(value: &Value) -> Vec<String> {
    let mut values = Vec::new();
    collect_static_limit_kind_values(value, &mut values);
    values
}

fn collect_static_limit_kind_values(value: &Value, values: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            if let Some(kind) = object.get("static_limit_kind").and_then(Value::as_str) {
                values.push(kind.to_string());
            }
            for child in object.values() {
                collect_static_limit_kind_values(child, values);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_static_limit_kind_values(item, values);
            }
        }
        _ => {}
    }
}

fn contains_text_static_limit(value: &Value) -> bool {
    match value {
        Value::Object(object) => {
            object.iter().any(|(key, child)| {
                key.starts_with("static_limit")
                    && key != "static_limit_kind"
                    && child.as_str().is_some_and(|text| !text.trim().is_empty())
            }) || object.values().any(contains_text_static_limit)
        }
        Value::Array(items) => items.iter().any(contains_text_static_limit),
        _ => false,
    }
}

fn known_static_limit_kind(kind: &str) -> bool {
    // These are closed producer-owned ledger markers, not analyzer taxonomy
    // or permission to project an ineligible record as an action.
    if matches!(
        kind,
        crate::output::gap_decision_ledger::PYTHON_PREVIEW_STATIC_LIMIT_KIND
            | crate::output::gap_decision_ledger::PYTHON_REPAIR_CARD_UNAVAILABLE_STATIC_LIMIT_KIND
            | crate::output::gap_decision_ledger::TYPESCRIPT_PREVIEW_STATIC_LIMIT_KIND
            | crate::output::gap_decision_ledger::TYPESCRIPT_PACKET_NOT_DELEGATABLE_STATIC_LIMIT_KIND
    ) {
        return true;
    }
    [
        StaticLimitKind::DynamicDispatch,
        StaticLimitKind::Metaprogramming,
        StaticLimitKind::MissingImportGraph,
        StaticLimitKind::DecoratorIndirection,
        StaticLimitKind::MockedModule,
        StaticLimitKind::OpaqueCustomAssertionHelper,
        StaticLimitKind::PropertyBasedTest,
        StaticLimitKind::UnresolvedPytestFixture,
        StaticLimitKind::UnsupportedSyntax,
        StaticLimitKind::CrossLanguageOracleVisibilityUnresolved,
        StaticLimitKind::RustTransitiveReachUnresolved,
        StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
        StaticLimitKind::RustTraitDispatchUnresolved,
        StaticLimitKind::RustMacroReachUnresolved,
        StaticLimitKind::RustMacroWrappedTestCallUnresolved,
        StaticLimitKind::RustMacroWrappedAssertionUnresolved,
        StaticLimitKind::RustValuePropagationUnresolved,
        StaticLimitKind::RustSubprocessBinaryReachUnresolved,
        StaticLimitKind::WrapperErrorBindingUnresolved,
        StaticLimitKind::PythonTransitiveReachUnresolved,
        StaticLimitKind::RustAssertionContextUnresolved,
        StaticLimitKind::RustLogCaptureUnresolved,
        StaticLimitKind::RustReceiverStateUnresolved,
        StaticLimitKind::RustPanicOutcomeUnresolved,
        StaticLimitKind::RustDebugAssertionProfileUnresolved,
        StaticLimitKind::RustCallFactBudget,
        StaticLimitKind::RustFrameworkOracleUnresolved,
        StaticLimitKind::RustPinnedShapeUnresolved,
        StaticLimitKind::RustImplicitCallUnresolved,
        StaticLimitKind::RustIndirectOwnerCallUnresolved,
        StaticLimitKind::RustCallerLoopSelectorUnresolved,
        StaticLimitKind::ProofHarnessNotEvaluated,
        StaticLimitKind::RustInherentReceiverUnestablished,
        StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated,
        StaticLimitKind::TypescriptWorkspaceReadLimited,
        StaticLimitKind::RustFutureNeverPolled,
        StaticLimitKind::ActivationBoundaryInputUnresolved,
        StaticLimitKind::RustGatedDoctestUnread,
        StaticLimitKind::RustUnownedLiteralReaderUnresolved,
        StaticLimitKind::TestActivationUnresolved,
        StaticLimitKind::GoBuildContextUnresolved,
        StaticLimitKind::GoModuleGraphUnresolved,
        StaticLimitKind::GoInterfaceDispatch,
        StaticLimitKind::GoFunctionValue,
        StaticLimitKind::GoCgoBoundary,
        StaticLimitKind::GoAssemblyOrLinkname,
        StaticLimitKind::GoConcurrencyObserver,
        StaticLimitKind::GoDynamicTableOrSubtest,
        StaticLimitKind::GoTestmainGate,
        StaticLimitKind::GoExcludedByContext,
        StaticLimitKind::GoTransitiveHelperUnresolved,
        StaticLimitKind::GoCustomCmpOptions,
        StaticLimitKind::GoTestVariantAmbiguous,
        StaticLimitKind::GoTestRunnerUnavailable,
    ]
    .iter()
    .any(|known| known.as_str() == kind)
}

#[cfg(test)]
impl ValidatedGapArtifact {
    pub(super) fn common_mut(&mut self) -> &mut ValidatedGapArtifactCommon {
        match self {
            Self::ActionableGaps(payload) => &mut payload.common,
            Self::EvidenceRecord(payload) => &mut payload.common,
            Self::FirstUsefulAction(payload) => &mut payload.common,
            Self::GapDecisionLedger(payload) => &mut payload.common,
            Self::AgentReceipt(payload) => &mut payload.common,
        }
    }

    pub(super) fn corpus_currentness(&self) -> Option<GapArtifactCorpusCurrentness> {
        match self {
            Self::ActionableGaps(payload) => Some(payload.corpus_currentness),
            Self::GapDecisionLedger(payload) => Some(payload.corpus_currentness),
            Self::EvidenceRecord(_) | Self::FirstUsefulAction(_) | Self::AgentReceipt(_) => None,
        }
    }

    pub(super) fn root(&self) -> Option<&str> {
        self.common().root.as_deref()
    }

    pub(super) fn language(&self) -> Option<LanguageId> {
        self.common().language
    }

    pub(super) fn verify_command_specs_mut(&mut self) -> Option<&mut Vec<CommandSpec>> {
        match self {
            Self::ActionableGaps(payload) => Some(&mut payload.verify_command_specs),
            Self::GapDecisionLedger(payload) => Some(&mut payload.verify_command_specs),
            Self::FirstUsefulAction(payload) => Some(&mut payload.verify_command_specs),
            Self::EvidenceRecord(payload) => Some(&mut payload.verify_command_specs),
            Self::AgentReceipt(_) => None,
        }
    }

    pub(super) fn receipt_command_specs_mut(&mut self) -> Option<&mut Vec<CommandSpec>> {
        match self {
            Self::ActionableGaps(payload) => Some(&mut payload.receipt_command_specs),
            Self::GapDecisionLedger(payload) => Some(&mut payload.receipt_command_specs),
            Self::FirstUsefulAction(payload) => Some(&mut payload.receipt_command_specs),
            Self::EvidenceRecord(payload) => Some(&mut payload.receipt_command_specs),
            Self::AgentReceipt(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
