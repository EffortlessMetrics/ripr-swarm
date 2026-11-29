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

    pub(super) fn related_paths(&self) -> &[String] {
        &self.common().related_paths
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
            },
            identity,
            verify_commands,
            receipt_commands,
            verify_command_specs,
            receipt_command_specs,
        },
    ))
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
    let gap_state;
    let mut has_actionable_record = false;
    let mut no_action_records = 0usize;
    for record in records {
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
    if has_actionable_record {
        gap_state = Some("actionable".to_string());
    } else if !records.is_empty() && no_action_records == records.len() {
        gap_state = Some("no_actionable_seam".to_string());
    } else {
        gap_state = records.iter().find_map(|record| {
            record
                .get("gap_state")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        });
    }
    Ok(PendingGapArtifact::GapDecisionLedger {
        common: ValidatedGapArtifactCommon {
            root: report_root.map(ToOwned::to_owned),
            language,
            language_status,
            gap_state,
            related_paths,
            static_limit_kinds: Vec::new(),
            has_text_static_limit: false,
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

    for packet in packets {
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
            root: report_root.map(ToOwned::to_owned),
            language,
            language_status,
            gap_state,
            related_paths,
            static_limit_kinds: Vec::new(),
            has_text_static_limit: false,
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
                root: report_root.map(ToOwned::to_owned),
                language: language_from_value(artifact)?,
                language_status: language_status_from_value(artifact)?,
                gap_state: path_value(canonical_item, &["gap_state"])
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                related_paths,
                static_limit_kinds: Vec::new(),
                has_text_static_limit: false,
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
/// artifact. Request-side diagnostic data is never authoritative here.
pub(super) fn command_specs_for_projection(artifact: &ValidatedGapArtifact) -> Option<Value> {
    let verify = artifact.verify_command_specs();
    let receipt = artifact.receipt_command_specs();
    validate_typed_command_specs(verify, crate::domain::CommandRole::Verify).ok()?;
    validate_typed_command_specs(receipt, crate::domain::CommandRole::Receipt).ok()?;
    if verify.is_empty() || receipt.is_empty() {
        return None;
    }
    Some(serde_json::json!({
        "verify": command_spec_collection_value(verify),
        "receipt": command_spec_collection_value(receipt),
    }))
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
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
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
    if !command_program_is_allowed(&tokens) {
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
/// no top-level `--root .`, is returned unchanged so the validator still sees
/// it as written. A `--root .` route that cannot be bound, including a
/// mixed-quote spelling `command_tokens` still reads as `--root .`, is
/// withheld (`None`) rather than shown portable, since a pasted portable
/// route analyzes whatever directory the terminal is in.
pub(super) fn bind_portable_command(root: &Path, command: &str) -> Option<String> {
    bind_portable_command_for(root, command, cfg!(windows))
}

/// Pure host-parameterised core of [`bind_portable_command`]. `windows`
/// selects the #7729 console quoting form (`shell_arg_for`); bash stays on
/// the existing tokenizer so a Linux run can prove both hosts (#8153).
fn bind_portable_command_for(root: &Path, command: &str, windows: bool) -> Option<String> {
    let trimmed = command.trim();
    if !command_payload_is_safe_for(root, trimmed, windows) {
        return Some(command.to_string());
    }
    let (body, redirect) = split_producer_stdout_redirect(trimmed)?;
    // Only a top-level `--root .` pair is the route's root; the same text
    // inside a quoted argument (a recorded `--verify-command '...'`) is data.
    // A whole token written `'.'` is the same root once the shell unquotes it.
    // The bash token scan does not decode `\` escapes (a producer's `'\''` for
    // an apostrophe reopens a quote), so a body carrying one is not split: its
    // `--root .` route, if any, is withheld rather than guessed at. The
    // Windows console form treats `\` as a literal separator, so a plain
    // separator backslash does not trigger this withhold there (#8153). The
    // `'\''` apostrophe escape is a bash quoting construct no Windows console
    // reads either, and the scan cannot follow it on any host, so a body
    // carrying it is withheld on both (#8509).
    if body.contains('\\') && (!windows || body.contains("'\\''")) {
        // Literal forms catch producer `--root .` / simply quoted `.`. Mixed-quote
        // spellings such as `"--root"'' .` are not those substrings, so also
        // consult the same unquoted tokens `command_payload_is_safe` uses.
        let portable = ["--root .", "--root '.'", "--root \".\""]
            .iter()
            .any(|form| body.contains(form))
            || command_tokens_for(body, windows)
                .windows(2)
                .any(|pair| pair[0] == "--root" && pair[1] == ".");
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
            || !token_unquotes_to_for(value, ".", windows)
        {
            continue;
        }
        if literal_token(flag) == Some("--root") && literal_token(value) == Some(".") {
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
    // A root the editor cannot copy is withheld. These are the characters the
    // VS Code client refuses in a selected root (`selectedCommandRoots`): `'`
    // and `\` need escapes that read differently across shells, and the rest
    // end or alter a quoted span.
    let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    if bound.chars().any(|ch| {
        crate::agent::loop_commands::needs_terminal_escape(ch)
            || matches!(
                ch,
                '\'' | '"' | '\\' | '`' | '\n' | '\r' | '\0' | '\u{2018}'..='\u{201f}'
            )
    }) {
        return None;
    }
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

fn command_program_is_allowed(tokens: &[String]) -> bool {
    let words = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    if matches!(words.as_slice(), ["cargo" | "ripr", ..]) {
        return true;
    }
    // A producer's test-runner command names package-relative test paths and
    // node ids only; an option token could load a config, plugin or module,
    // and an absolute or parent path could run tests outside the package.
    test_runner_arguments(&words).is_some_and(|arguments| {
        arguments
            .iter()
            .all(|word| test_argument_is_package_local(word))
    })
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
        // The project venv interpreter the Python producer selected
        // statically at the root (#13801); root-relative by construction.
        [
            ".venv/bin/python" | "venv/bin/python",
            "-m",
            "pytest",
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
            ["jest" | "ava" | "mocha", arguments @ ..] | ["vitest", "run", arguments @ ..] => {
                Some(arguments)
            }
            _ => None,
        },
        _ => None,
    }
}

fn looks_like_command_payload(value: &str) -> bool {
    let trimmed = value.trim_start();
    trimmed.starts_with("cargo ")
        || trimmed.starts_with("ripr ")
        || trimmed.starts_with("pytest ")
        || trimmed.starts_with("python -m unittest ")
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
        StaticLimitKind::RustPanicOutcomeUnresolved,
        StaticLimitKind::RustDebugAssertionProfileUnresolved,
        StaticLimitKind::RustCallFactBudget,
        StaticLimitKind::RustFrameworkOracleUnresolved,
        StaticLimitKind::RustPinnedShapeUnresolved,
        StaticLimitKind::RustImplicitCallUnresolved,
        StaticLimitKind::RustIndirectOwnerCallUnresolved,
        StaticLimitKind::RustObserverDispatchUnresolved,
        StaticLimitKind::RustCallerLoopSelectorUnresolved,
        StaticLimitKind::ProofHarnessNotEvaluated,
        StaticLimitKind::RustInherentReceiverUnestablished,
        StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated,
        StaticLimitKind::TypescriptWorkspaceReadLimited,
        StaticLimitKind::RustFutureNeverPolled,
        StaticLimitKind::ActivationBoundaryInputUnresolved,
        StaticLimitKind::RustGatedDoctestUnread,
        StaticLimitKind::RustUnownedLiteralReaderUnresolved,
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
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A checkout can commit `target/ripr/reports/*.json` itself, including as
    /// a symlink to `/dev/zero` or (from an archive) a FIFO. Validation must
    /// refuse both promptly instead of reading forever or blocking (#15275).
    #[cfg(unix)]
    #[test]
    fn non_regular_workspace_gap_artifacts_are_refused_without_reading() -> Result<(), String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-gap-artifact-nonregular-{}-{nanos}",
            std::process::id()
        ));
        let reports = root.join("target/ripr/reports");
        fs::create_dir_all(&reports).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink("/dev/zero", root.join(DEFAULT_ACTIONABLE_GAPS_OUT))
            .map_err(|e| e.to_string())?;
        let fifo = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .map_err(|e| format!("mkfifo: {e}"))?;
        assert!(made.success(), "mkfifo failed");
        // Run on a thread so a regression fails instead of hanging the suite.
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = root.clone();
        std::thread::spawn(move || {
            let report = validate_workspace_gap_artifact_report(
                &probe,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            let _ = tx.send(report.rejections);
        });
        let rejections = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .map_err(|e| format!("non-regular gap artifacts were read or blocked: {e}"))?;
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            rejections,
            vec![
                GapArtifactRejection::MalformedArtifact("gap artifact file must be readable"),
                GapArtifactRejection::MalformedArtifact("gap artifact file must be readable"),
            ]
        );
        Ok(())
    }

    /// Windows consumer regression for the URI/identity owner, kept in this
    /// module because the Windows advisory subset runs `lsp::gap_artifacts`
    /// (#9504): `\` separates only here, and the owner folds case.
    #[cfg(windows)]
    #[test]
    fn windows_uri_identity_uses_backslash_separator_and_case_fold() -> Result<(), String> {
        let native = ["C:", "Work", "Proj", "a.rs"].join("\\");
        let slash_lower = ["c:", "work", "proj", "a.rs"].join("/");
        let native_uri = super::super::uri::file_uri_for_path(Path::new(&native))?;
        let slash_uri = super::super::uri::file_uri_for_path(Path::new(&slash_lower))?;
        assert!(super::super::uri::file_uris_match(&native_uri, &slash_uri));
        assert_eq!(
            crate::output::path::path_identity_key(Path::new(&native)),
            crate::output::path::path_identity_key(Path::new(&slash_lower))
        );
        Ok(())
    }

    /// A Windows-produced report root spelled with `\` is not this Unix
    /// workspace: it fails closed instead of aliasing `<root>/sub/proj`.
    #[cfg(not(windows))]
    #[test]
    fn backslash_report_root_does_not_alias_slash_root_on_unix() {
        let root = Path::new("/w/sub/proj");
        assert!(matches!(
            validate_report_root(root, Some("/w/sub/proj")),
            Ok(())
        ));
        assert!(matches!(
            validate_report_root(root, Some("/w\\sub\\proj")),
            Err(GapArtifactRejection::WrongRoot(_))
        ));
    }

    /// #4001 review: only a top-level `--root .` is the route's root. Text
    /// inside a quoted argument is data and stays as recorded, a root with a
    /// space is quoted once, and binding twice changes nothing.
    #[test]
    fn bind_portable_command_binds_only_the_top_level_root() -> Result<(), String> {
        let root = std::env::temp_dir().join("ripr bind root");
        let bound = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
        );
        let cases = [
            (
                "ripr agent verify --root . --json".to_string(),
                format!("ripr agent verify --root {bound} --json"),
            ),
            // A recorded verify command inside a quoted argument is data.
            (
                "ripr receipt write --gap G --verify-command 'ripr check --root . --json' --status not_run".to_string(),
                "ripr receipt write --gap G --verify-command 'ripr check --root . --json' --status not_run".to_string(),
            ),
            (
                "ripr agent verify --note 'a --root . b' --root . --json".to_string(),
                format!("ripr agent verify --note 'a --root . b' --root {bound} --json"),
            ),
            // No portable root: unchanged.
            (
                "ripr agent verify --root ./sub --json".to_string(),
                "ripr agent verify --root ./sub --json".to_string(),
            ),
            // A whole quoted `'.'` is the same root once the shell unquotes it.
            (
                "ripr agent verify --root '.' --json".to_string(),
                format!("ripr agent verify --root {bound} --json"),
            ),
        ];
        for (command, expected) in cases {
            assert_binds(&root, &command, &expected)?;
        }

        // A workspace path's `&` is inert inside the bound root's quotes, so
        // the route is bound rather than left portable (Devin review).
        let amp_root = std::env::temp_dir().join("ripr a & b");
        let amp_bound = crate::agent::loop_commands::bound_root(&amp_root.to_string_lossy());
        let amp_arg = crate::agent::loop_commands::shell_arg(&amp_bound);
        assert_binds(
            &amp_root,
            "ripr agent verify --root . --json",
            &format!("ripr agent verify --root {amp_arg} --json"),
        )?;

        // A relative redirect target is anchored under the bound root.
        let target = "target/ripr/agent/agent-verify.json";
        let anchored = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::anchored_redirect_target(&amp_bound, target),
        );
        assert_binds(
            &amp_root,
            &format!("ripr agent verify --root . --json > {target}"),
            &format!("ripr agent verify --root {amp_arg} --json > {anchored}"),
        )?;
        Ok(())
    }

    /// #4001 re-review: a bound command read back from diagnostics data is
    /// offered again when it is exactly the binder's rendering, even with a
    /// workspace path's `&`; anything appended to it is not.
    #[test]
    fn editor_command_is_safe_accepts_only_the_binders_rendering() -> Result<(), String> {
        let root = std::env::temp_dir().join("ripr a & b");
        let portable = "ripr agent verify --root . --json";
        let bound = bind_portable_command(&root, portable)
            .ok_or_else(|| "an `&` root must bind".to_string())?;
        assert!(editor_command_is_safe(&root, portable));
        assert!(editor_command_is_safe(&root, &bound));
        assert!(!editor_command_is_safe(
            &root,
            &format!("{bound}; touch pwned")
        ));
        assert!(!editor_command_is_safe(
            &root,
            &format!("{bound} & touch pwned")
        ));
        let other = std::env::temp_dir().join("ripr c & d");
        assert!(!editor_command_is_safe(&other, &bound));
        // The bound spelling placed inside quoted data puts its `&` at top
        // level, while the swapped text is a safe payload. Only the equality
        // with the binder's own rendering refuses it.
        let bound_arg = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
        );
        let smuggled = format!("ripr agent verify --note 'x --root {bound_arg} y' --root . --json");
        assert!(!editor_command_is_safe(&root, &smuggled));
        Ok(())
    }

    /// #4001 review: a `--root .` route the binder cannot bind is withheld,
    /// never shown portable.
    #[test]
    fn bind_portable_command_withholds_a_route_it_cannot_bind() {
        let control_root = std::env::temp_dir().join("ripr\u{202e}root");
        assert_eq!(
            bind_portable_command(&control_root, "ripr agent verify --root . --json"),
            None
        );
        // A `'\''` escape reopens a quote the token scan cannot follow, so a
        // route next to one is withheld rather than bound in the wrong place.
        let root = std::env::temp_dir().join("ripr-escape-root");
        assert_eq!(
            bind_portable_command(
                &root,
                "ripr receipt write --verify-command 'ripr check --note it'\\''s --root . --json' --root . --json",
            ),
            None
        );
        // A root the editor client refuses to copy (an apostrophe needs the
        // `'\''` escape) is withheld rather than shown uncopyable.
        let mut uncopyable = vec!["o'connor", "say \"hi\"", "tick`root", "smart\u{2019}quote"];
        // On Windows `\` is a separator and renders as `/`.
        if cfg!(unix) {
            uncopyable.push("back\\slash");
        }
        for name in uncopyable {
            let uncopyable_root = std::env::temp_dir().join(name);
            assert_eq!(
                bind_portable_command(&uncopyable_root, "ripr agent verify --root . --json"),
                None,
                "{name:?}"
            );
        }
        // A shell comment could hide the bound root, and two portable roots
        // are ambiguous; neither is bound.
        for command in [
            "ripr agent verify # --root . --json",
            "ripr agent verify --root . --json #note",
            "ripr agent verify --root . --root . --json",
            "ripr agent verify --root . --root ./sub --json",
            "ripr agent verify --root=./sub --root . --json",
            "ripr agent verify --root . '--root=./sub' --json",
            "ripr agent verify --root=. --json",
            "ripr agent verify '--root=.' --json",
            "ripr agent verify --root='.' --json",
        ] {
            assert_eq!(bind_portable_command(&root, command), None, "{command:?}");
        }
        // A quoted `#` is data, not a comment.
        assert!(
            bind_portable_command(&root, "ripr agent verify --root . --note '#1' --json")
                .is_some_and(|bound| !bound.contains("--root . "))
        );
        // Without a portable root there is nothing to withhold.
        assert_eq!(
            bind_portable_command(&control_root, "ripr agent verify --root ./sub --json"),
            Some("ripr agent verify --root ./sub --json".to_string())
        );
    }

    /// #7054: mixed-quote `--root .` spellings unquote to a portable root in
    /// `command_tokens` (so they pass `command_payload_is_safe`) but
    /// `literal_token` cannot read them. Withhold rather than pass the unbound
    /// route through. A plain `--root .` still binds.
    #[test]
    fn bind_portable_command_withholds_mixed_quote_root_spellings() -> Result<(), String> {
        let root = std::env::temp_dir().join("ripr-mixed-quote-root");
        let bound = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
        );
        assert_binds(
            &root,
            "ripr agent verify --root . --json",
            &format!("ripr agent verify --root {bound} --json"),
        )?;
        for command in [
            "ripr agent verify --root .'' --json",
            "ripr agent verify --root \".\"'' --json",
            "ripr agent verify \"--root\"'' . --json",
            // An unrelated `\` takes the early return that used to miss this
            // mixed-quote root and pass the unbound command through.
            "ripr agent verify --note 'path\\file' \"--root\"'' . --json",
        ] {
            assert!(
                command_payload_is_safe(&root, command),
                "{command:?} must be payload-safe so withhold is the binder, not the safety check"
            );
            assert_eq!(bind_portable_command(&root, command), None, "{command:?}");
        }
        // `--root ./sub` contains the substring `--root .`, so use a relative
        // root that is not `.` to show the backslash path still passes through
        // when unquoted tokens are not a portable pair.
        assert_eq!(
            bind_portable_command(
                &root,
                "ripr agent verify --note 'path\\file' --root sub --json",
            ),
            Some("ripr agent verify --note 'path\\file' --root sub --json".to_string()),
        );
        Ok(())
    }

    fn assert_binds(root: &Path, command: &str, expected: &str) -> Result<(), String> {
        let once = bind_portable_command(root, command);
        if once.as_deref() != Some(expected) {
            return Err(format!(
                "{command:?} bound to {once:?}, expected {expected:?}"
            ));
        }
        let twice = bind_portable_command(root, expected);
        if twice.as_deref() != Some(expected) {
            return Err(format!(
                "binding is not idempotent: {expected:?} -> {twice:?}"
            ));
        }
        Ok(())
    }

    fn root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "ripr-lsp-gap-validation-unit-{}",
            std::process::id()
        ))
    }

    static TEST_REPO_CONFIG: std::sync::LazyLock<crate::config::RiprConfig> =
        std::sync::LazyLock::new(crate::config::RiprConfig::default);
    static TEST_ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let path = root();
        assert!(
            std::fs::create_dir_all(&path).is_ok(),
            "create owned unit workspace"
        );
        path
    });

    fn context(enabled_languages: &[LanguageId]) -> GapArtifactValidationContext<'_> {
        GapArtifactValidationContext {
            root: &TEST_ROOT,
            enabled_languages,
            repo_config: &TEST_REPO_CONFIG,
        }
    }

    fn canonical_command_specs() -> Value {
        json!({
            "verify": {
                "schema_version": "1",
                "command_id": "ripr:agent:verify",
                "role": "verify",
                "execution_mode": "direct",
                "program": "ripr",
                "args": ["agent", "verify", "--root", ".", "--json"],
                "working_directory": ".",
                "env_set": [],
                "env_passthrough": [],
                "environment": "clean",
                "stdin": "null",
                "timeout_ms": 120000,
                "cancellation": "allowed",
                "network": "forbidden",
                "expected_result_parser": "declared_json",
                "expected_exit_codes": [0],
                "expected_writes": [],
                "cost_class": "unknown",
                "platforms": ["linux", "macos", "windows"],
                "human_display": "ripr agent verify --root . --json",
                "authority_boundary": "verification_route_only"
            },
            "receipt": {
                "schema_version": "1",
                "command_id": "ripr:agent:receipt",
                "role": "receipt",
                "execution_mode": "direct",
                "program": "ripr",
                "args": ["agent", "receipt", "--root", ".", "--json"],
                "working_directory": ".",
                "env_set": [],
                "env_passthrough": [],
                "environment": "clean",
                "stdin": "null",
                "timeout_ms": 120000,
                "cancellation": "allowed",
                "network": "forbidden",
                "expected_result_parser": "declared_json",
                "expected_exit_codes": [0],
                "expected_writes": [],
                "cost_class": "unknown",
                "platforms": ["linux", "macos", "windows"],
                "human_display": "ripr agent receipt --root . --json",
                "authority_boundary": "receipt_route_only"
            }
        })
    }

    fn first_action() -> Value {
        json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "first_useful_action",
            "root": ".",
            "status": "actionable",
            "selected": {
                "seam_id": "seam-1",
                "path": "src/pricing.rs",
                "line": 88
            },
            "target": {
                "file": "tests/pricing.rs",
                "related_test": "tests/pricing.rs::below_threshold"
            },
            "commands": {
                "verify": "ripr agent verify --root . --json",
                "receipt": "ripr agent receipt --root . --json",
                "command_specs": canonical_command_specs()
            }
        })
    }

    fn actionable_gaps_report() -> Value {
        stamped(unstamped_actionable_gaps_report())
    }

    fn unstamped_actionable_gaps_report() -> Value {
        let raw_finding = json!({
            "file": "src/pricing.rs",
            "line": 42,
            "kind": "weakly_exposed",
            "language": "rust",
            "language_status": "stable"
        });
        let repair_route = json!({
            "repair_kind": "add_boundary_assertion",
            "target_test_type": "boundary_discriminator",
            "assertion_shape": "assert_eq!(price(threshold, threshold), expected)"
        });
        let packet = json!({
            "canonical_gap_id": "gap:rust:pricing-boundary",
            "evidence_class": "predicate_boundary",
            "gap_state": "actionable",
            "actionability": "extend_related_test",
            "source_file": "src/pricing.rs",
            "primary_anchor": {
                "file": "src/pricing.rs",
                "line": 42
            },
            "repair_kind": "add_boundary_assertion",
            "target_test_type": "boundary_discriminator",
            "target_test": "tests/pricing.rs::below_threshold_has_no_discount",
            "assertion_shape": "assert_eq!(price(threshold, threshold), expected)",
            "repair_route": repair_route,
            "target_test_shape": "boundary_discriminator: assert_eq!(price(threshold, threshold), expected)",
            "recommended_repair": "Add the equality-boundary assertion.",
            "why": "Related tests reach the seam but miss equality at the threshold.",
            "related_test_or_observer": {
                "file": "tests/pricing.rs",
                "name": "below_threshold_has_no_discount",
                "line": 10
            },
            "verify_command": "ripr agent verify --root . --json",
            "repair_route_source": "canonical_item.repair_route",
            "verify_command_source": "canonical_item.verify_command",
            "receipt_command": "ripr agent receipt --root . --json",
            "receipt_command_or_path": "ripr agent receipt --root . --json",
            "command_specs": canonical_command_specs(),
            "receipt_source": "canonical_item.receipt_command",
            "public_projection_eligible": true,
            "projection_exclusion_reasons": [],
            "raw_evidence_refs": [raw_finding.clone()],
            "raw_findings": [raw_finding],
            "confidence_basis": "static_only",
            "must_not_change": [
                "Do not infer actionability from raw static class."
            ],
            "allowed_edit_surface": [
                "tests/pricing.rs"
            ]
        });
        json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "report": "actionable-gaps",
            "scope": "repo",
            "status": "advisory",
            "source_report": "target/ripr/reports/lane1-evidence-audit.json",
            "summary": {
                "actionable_gaps": 1,
                "packets_emitted": 1,
                "public_projection_eligible_packets": 1,
                "public_projection_excluded_packets": 0
            },
            "run_limitations": [],
            "packets": [packet],
            "must_not_infer": [
                "do not claim mutation execution or runtime proof from this packet"
            ]
        })
    }

    /// Attach the producer's `source_subject` stamp (#4544). Fixture files are
    /// absent under the fixture roots, so the stamp records `null` digests
    /// and stays current until a test creates, edits, or deletes one.
    fn stamped(artifact: Value) -> Value {
        crate::output::gap_source_subject::with_source_subject_for_test(&TEST_ROOT, artifact)
    }

    fn temp_root(label: &str) -> Result<PathBuf, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("system time before epoch: {err}"))?;
        Ok(std::env::temp_dir().join(format!(
            "ripr-lsp-gap-artifacts-{label}-{}-{}",
            std::process::id(),
            now.as_nanos()
        )))
    }

    fn preview_gap_ledger() -> Value {
        stamped(unstamped_preview_gap_ledger())
    }

    fn unstamped_preview_gap_ledger() -> Value {
        json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "gap_decision_ledger",
            "root": ".",
            "status": "advisory",
            "records": [
                {
                    "gap_id": "gap:py:pricing",
                    "canonical_gap_id": "gap:py:pricing",
                    "kind": "MissingBoundaryAssertion",
                    "language": "python",
                    "language_status": "preview",
                    "gap_state": "actionable",
                    "repairability": "repairable",
                    "static_limit_kind": "missing_import_graph",
                    "repair_route": {
                        "route_kind": "AddBoundaryAssertion",
                        "target_file": "tests/test_pricing.py",
                        "related_test": "tests/test_pricing.py::test_discount_boundary"
                    },
                    "verification_commands": [
                        "ripr agent verify --root . --json"
                    ],
                    "receipt_command": "ripr agent receipt --root . --json",
                    "projection_eligibility": {
                        "lsp_diagnostic": {
                            "eligible": true,
                            "reason": "local_file_scope"
                        }
                    }
                }
            ]
        })
    }

    fn no_action_gap_record() -> Value {
        json!({
            "gap_id": "gap:rust:observed",
            "canonical_gap_id": "gap:rust:observed",
            "kind": "NoActionAlreadyObserved",
            "language": "rust",
            "language_status": "stable",
            "scope": "repo_scoped",
            "evidence_class": "already_observed",
            "gap_state": "already_observed",
            "policy_state": "resolved",
            "repairability": "no_action",
            "projection_eligibility": {
                "lsp_diagnostic": {
                    "eligible": false,
                    "reason": "no_user_repair_needed"
                }
            }
        })
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn gap_artifact_state_helpers_classify_status_preview_and_static_limits() -> Result<(), String>
    {
        let artifact = preview_gap_ledger();
        let mut validated =
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
                .map_err(|err| format!("{err:?}"))?;

        assert!(validated.is_actionable_gap());
        assert!(!validated.is_no_action_gap());
        assert!(validated.is_preview());
        assert!(validated.has_static_limit());

        for status in [
            "already_improved",
            "baseline_only",
            "no_actionable_seam",
            "suppressed",
            "acknowledged",
            "waived",
        ] {
            validated.common_mut().gap_state = Some(status.to_string());
            assert!(validated.is_no_action_gap(), "{status}");
            assert!(!validated.is_actionable_gap(), "{status}");
        }

        validated.common_mut().gap_state = Some("unchanged_after_attempt".to_string());
        assert!(!validated.is_no_action_gap());
        assert!(!validated.is_actionable_gap());

        validated.common_mut().language_status = Some(LanguageStatus::Stable);
        assert!(!validated.is_preview());
        validated.common_mut().static_limit_kinds.clear();
        validated.common_mut().has_text_static_limit = false;
        assert!(!validated.has_static_limit());
        validated.common_mut().has_text_static_limit = true;
        assert!(validated.has_static_limit());
        Ok(())
    }

    #[test]
    fn rejection_kind_strings_cover_fail_closed_reasons() {
        let cases = [
            (
                GapArtifactRejection::DisabledLanguage("python".to_string()),
                "disabled_language",
            ),
            (
                GapArtifactRejection::MalformedArtifact("bad artifact"),
                "malformed_artifact",
            ),
            (
                GapArtifactRejection::MalformedCommandPayload("bad command".to_string()),
                "malformed_command_payload",
            ),
            (GapArtifactRejection::MissingIdentity, "missing_identity"),
            (
                GapArtifactRejection::OutOfWorkspacePath("../outside.py".to_string()),
                "out_of_workspace_path",
            ),
            (GapArtifactRejection::StaleArtifact, "stale_artifact"),
            (
                GapArtifactRejection::StaleSubject("src/lib.rs".to_string()),
                "stale_subject",
            ),
            (
                GapArtifactRejection::UnverifiableSubject("source_subject_missing"),
                "unverifiable_subject",
            ),
            (
                GapArtifactRejection::UnavailableLanguage("python".to_string()),
                "unavailable_language",
            ),
            (
                GapArtifactRejection::UnsupportedSchema("9.9".to_string()),
                "unsupported_schema",
            ),
            (
                GapArtifactRejection::UnsupportedStaticLimitKind("runtime_magic".to_string()),
                "unsupported_static_limit_kind",
            ),
            (
                GapArtifactRejection::UnsupportedKind("unknown".to_string()),
                "unsupported_kind",
            ),
            (
                GapArtifactRejection::WrongRoot("/other/workspace".to_string()),
                "wrong_root",
            ),
        ];

        for (rejection, expected) in cases {
            assert_eq!(rejection.as_str(), expected);
        }
    }

    #[test]
    fn first_useful_action_validates_read_only_projection_inputs() -> Result<(), String> {
        let artifact = first_action();
        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;

        assert_eq!(validated.kind(), GapArtifactKind::FirstUsefulAction);
        assert_eq!(validated.root(), Some("."));
        assert_eq!(validated.identities()[0].seam_id.as_deref(), Some("seam-1"));
        assert_eq!(validated.gap_state(), Some("actionable"));
        assert_eq!(validated.related_paths().len(), 3);
        assert_eq!(validated.verify_commands().len(), 1);
        assert_eq!(validated.receipt_commands().len(), 1);
        assert_eq!(validated.verify_command_specs().len(), 1);
        assert_eq!(validated.receipt_command_specs().len(), 1);
        Ok(())
    }

    #[test]
    fn first_useful_action_with_the_producers_verify_redirect_validates() -> Result<(), String> {
        // The first-useful-action producer (#4306) writes this exact verify
        // string; before #4758 the whole artifact was rejected as
        // `malformed_command_payload`. The root comes from `temp_root`
        // (#4921): a real absolute root on every host, where the previous
        // `/workspace` literal is drive-relative (not absolute) on Windows
        // and the producer's anchored redirect was refused.
        let workspace = temp_root("first-useful-redirect")?;
        let workspace_text = crate::agent::loop_commands::display_path(&workspace);
        let mut artifact = first_action();
        artifact["root"] = json!(workspace_text.as_str());
        artifact["commands"]["verify"] = json!(crate::agent::loop_commands::agent_verify_command(
            &workspace_text,
            crate::agent::loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            crate::agent::loop_commands::WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT),
        ));
        let context = GapArtifactValidationContext {
            root: &workspace,
            enabled_languages: &[LanguageId::Rust],
            repo_config: &TEST_REPO_CONFIG,
        };
        let validated =
            validate_gap_artifact(&artifact, &context).map_err(|err| format!("{err:?}"))?;
        assert_eq!(validated.kind(), GapArtifactKind::FirstUsefulAction);
        assert!(validated.verify_commands()[0].contains(" > "));

        artifact["commands"]["verify"] =
            json!("ripr agent verify --root . --json > /elsewhere/target/ripr/v.json");
        assert!(matches!(
            validate_gap_artifact(&artifact, &context),
            Err(GapArtifactRejection::MalformedCommandPayload(_))
        ));
        Ok(())
    }

    #[test]
    fn actionable_gaps_report_validates_read_only_queue_inputs() -> Result<(), String> {
        let artifact = actionable_gaps_report();
        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;

        assert_eq!(validated.kind(), GapArtifactKind::ActionableGaps);
        assert_eq!(
            validated.identities()[0].canonical_gap_id.as_deref(),
            Some("gap:rust:pricing-boundary")
        );
        assert_eq!(validated.language(), Some(LanguageId::Rust));
        assert_eq!(validated.language_status(), Some(LanguageStatus::Stable));
        assert_eq!(validated.gap_state(), Some("actionable"));
        assert!(validated.is_actionable_gap());
        assert!(validated.is_safe_projection_input());
        assert_eq!(validated.verify_commands().len(), 1);
        assert_eq!(validated.receipt_commands().len(), 1);
        assert_eq!(validated.verify_command_specs().len(), 1);
        assert_eq!(validated.receipt_command_specs().len(), 1);
        assert!(
            validated
                .related_paths()
                .iter()
                .any(|path| path == "tests/pricing.rs::below_threshold_has_no_discount")
        );
        Ok(())
    }

    #[test]
    fn typed_command_specs_are_validated_before_projection() -> Result<(), String> {
        let command: CommandSpec = serde_json::from_value(json!({
            "schema_version": "1",
            "command_id": "cmd:verify:pricing",
            "role": "verify",
            "execution_mode": "direct",
            "program": "cargo",
            "args": ["test", "-p", "pricing"],
            "working_directory": ".",
            "env_set": [],
            "env_passthrough": [],
            "environment": "declared",
            "stdin": "null",
            "timeout_ms": 120000,
            "cancellation": "allowed",
            "network": "forbidden",
            "expected_result_parser": "exit_code",
            "expected_exit_codes": [0],
            "expected_writes": ["target/**"],
            "cost_class": "compile_or_test",
            "platforms": ["linux"],
            "human_display": "cargo test -p pricing",
            "authority_boundary": "verification_route_only"
        }))
        .map_err(|error| error.to_string())?;
        command.validate().map_err(|error| error.to_string())?;
        let encoded = serde_json::to_value(&command).map_err(|error| error.to_string())?;
        let decoded: CommandSpec =
            serde_json::from_value(encoded).map_err(|error| error.to_string())?;
        if decoded != command {
            return Err("typed command spec changed during JSON round trip".to_string());
        }
        if decoded.args.get(2).map(String::as_str) != Some("pricing") {
            return Err("argument boundary was not preserved".to_string());
        }

        let artifact = actionable_gaps_report();
        let mut valid = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|error| format!("{error:?}"))?;
        *valid
            .verify_command_specs_mut()
            .ok_or_else(|| "actionable gaps omitted verify command specs".to_string())? =
            vec![command.clone()];
        if !valid.is_safe_projection_input() {
            return Err("valid typed command spec was rejected".to_string());
        }

        let mut invalid_command = command;
        invalid_command.program.clear();
        *valid
            .receipt_command_specs_mut()
            .ok_or_else(|| "actionable gaps omitted receipt command specs".to_string())? =
            vec![invalid_command];
        if valid.is_safe_projection_input() {
            return Err("invalid typed command spec was accepted".to_string());
        }

        let mut mismatched = actionable_gaps_report();
        let role = mismatched
            .get_mut("packets")
            .and_then(Value::as_array_mut)
            .and_then(|packets| packets.get_mut(0))
            .and_then(Value::as_object_mut)
            .and_then(|packet| packet.get_mut("command_specs"))
            .and_then(Value::as_object_mut)
            .and_then(|specs| specs.get_mut("verify"))
            .and_then(Value::as_object_mut)
            .and_then(|spec| spec.get_mut("role"));
        let Some(role) = role else {
            return Err("actionable fixture lost verify command spec role".to_string());
        };
        *role = Value::String("receipt".to_string());
        if !matches!(
            validate_gap_artifact(&mismatched, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedCommandPayload(_))
        ) {
            return Err("role-mismatched typed command spec was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn command_specs_container_must_be_an_object() -> Result<(), String> {
        let artifact = json!({"command_specs": "not-an-object"});
        let rejection = match command_specs_from_value(Some(&artifact)) {
            Ok(_) => return Err("scalar command_specs container was accepted".to_string()),
            Err(rejection) => rejection,
        };
        if !matches!(
            rejection,
            GapArtifactRejection::MalformedCommandPayload(ref message)
                if message == "command_specs must be an object"
        ) {
            return Err(format!("unexpected rejection: {rejection:?}"));
        }
        Ok(())
    }

    #[test]
    fn producer_command_specs_are_safe_for_action_projection() -> Result<(), String> {
        let artifact = actionable_gaps_report();
        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|error| format!("producer specs were rejected: {error:?}"))?;
        let projected = command_specs_for_projection(&validated)
            .ok_or_else(|| "producer specs were omitted".to_string())?;
        if projected["verify"]["command_id"] != "ripr:agent:verify"
            || projected["receipt"]["command_id"] != "ripr:agent:receipt"
        {
            return Err(format!("unexpected projected specs: {projected}"));
        }

        let mut multiple = validated.clone();
        let verify_spec = multiple
            .verify_command_specs()
            .first()
            .cloned()
            .ok_or_else(|| "validated artifact omitted verify command spec".to_string())?;
        let receipt_spec = multiple
            .receipt_command_specs()
            .first()
            .cloned()
            .ok_or_else(|| "validated artifact omitted receipt command spec".to_string())?;
        multiple
            .verify_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
            .push(verify_spec);
        multiple
            .receipt_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
            .push(receipt_spec);
        let projected_multiple = command_specs_for_projection(&multiple)
            .ok_or_else(|| "multiple producer specs were omitted".to_string())?;
        if !projected_multiple["verify"].is_array() || !projected_multiple["receipt"].is_array() {
            return Err(format!(
                "multiple producer specs were not arrays: {projected_multiple}"
            ));
        }

        let mut empty = validated.clone();
        empty
            .verify_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
            .clear();
        empty
            .receipt_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
            .clear();
        if command_specs_for_projection(&empty).is_some() {
            return Err("empty producer specs were projected".to_string());
        }

        let mut invalid = validated.clone();
        invalid
            .verify_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
            .first_mut()
            .ok_or_else(|| "validated artifact omitted verify command spec".to_string())?
            .program
            .clear();
        if command_specs_for_projection(&invalid).is_some() {
            return Err("invalid producer spec was projected".to_string());
        }

        let mut mismatched = validated;
        mismatched
            .receipt_command_specs_mut()
            .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
            .first_mut()
            .ok_or_else(|| "validated artifact omitted receipt command spec".to_string())?
            .role = crate::domain::CommandRole::Verify;
        if command_specs_for_projection(&mismatched).is_some() {
            return Err("role-mismatched producer spec was projected".to_string());
        }
        Ok(())
    }

    #[test]
    fn actionable_gaps_report_allows_empty_no_action_queue() -> Result<(), String> {
        let artifact = stamped(json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "report": "actionable-gaps",
            "scope": "repo",
            "status": "advisory",
            "summary": {
                "actionable_gaps": 0,
                "packets_emitted": 0,
                "public_projection_eligible_packets": 0,
                "public_projection_excluded_packets": 0
            },
            "run_limitations": [],
            "packets": []
        }));

        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;

        assert_eq!(validated.kind(), GapArtifactKind::ActionableGaps);
        assert!(validated.identities().is_empty());
        assert_eq!(validated.gap_state(), Some("no_actionable_seam"));
        assert!(validated.is_no_action_gap());
        assert!(validated.is_safe_projection_input());
        Ok(())
    }

    #[test]
    fn actionable_gaps_report_rejects_empty_queue_without_completed_summary() {
        let artifact = json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "report": "actionable-gaps",
            "scope": "repo",
            "status": "advisory",
            "run_limitations": [],
            "packets": []
        });

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "empty actionable-gaps report must carry completed zero-count summary"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_limited_run_artifacts() {
        let mut artifact = actionable_gaps_report();
        artifact["run_limitations"] = json!([
            {
                "category": "lane1_repo_exposure_timeout",
                "phase": "repo_exposure_generation",
                "repair_route": "inspect repo-exposure latency trace"
            }
        ]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable-gaps report must not carry run_limitations for editor projection"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_limited_runtime_status_without_run_limitations() {
        let mut artifact = actionable_gaps_report();
        artifact["run_status"] = json!("limited_stale_input");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable-gaps report runtime_status must be full and downstream-consumable for editor projection"
            ))
        );

        artifact["run_status"] = json!("full");
        artifact["runtime_status"] = json!({
            "state": "limited_large_cache_skip",
            "phase": "repo_seam_facts_cache",
            "downstream_consumable": false,
            "repair_route": "cargo xtask cache report && cargo xtask cache gc --dry-run"
        });

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable-gaps report runtime_status must be full and downstream-consumable for editor projection"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_actionable_packet_without_identity() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["canonical_gap_id"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry canonical_gap_id"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_actionable_packet_without_canonical_gap_id_even_with_seam_id()
    {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["canonical_gap_id"] = json!(null);
        artifact["packets"][0]["seam_id"] = json!("fallback-seam-id");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry canonical_gap_id"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_projection_excluded_actionable_packets() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["repair_route_source"] = json!("missing");
        artifact["packets"][0]["public_projection_eligible"] = json!(false);
        artifact["packets"][0]["projection_exclusion_reasons"] = json!(["missing_repair_route"]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry canonical repair_route_source"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_public_projection_exclusion_reasons() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["public_projection_eligible"] = json!(true);
        artifact["packets"][0]["projection_exclusion_reasons"] = json!(["missing_receipt_path"]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must not carry projection_exclusion_reasons"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_cross_language_target_unresolved_packet() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["public_projection_eligible"] = json!(false);
        artifact["packets"][0]["projection_exclusion_reasons"] =
            json!(["cross_language_target_unresolved"]);
        artifact["packets"][0]["allowed_edit_surface"] = json!([]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must be public_projection_eligible"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_repair_guidance() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["repair_kind"] = json!("repair_route_unknown");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry repair_kind"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_structured_repair_route() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["repair_route"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry structured repair_route"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_receipt_command_or_path() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["receipt_command_or_path"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry receipt_command_or_path"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_verify_command() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["verify_command"] = json!("verify_command_unknown");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry verify_command"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_target_test_shape() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["target_test_shape"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry target_test_shape"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_receipt_command() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["receipt_command"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry receipt_command"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_related_context() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["related_test_or_observer"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry typed related_test_or_observer"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_related_context_without_typed_target() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["related_test_or_observer"] = json!("input that reaches the branch");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry typed related_test_or_observer"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_must_not_change() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["must_not_change"] = json!([]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry must_not_change"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_allowed_edit_surface() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["allowed_edit_surface"] = json!([]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry allowed_edit_surface"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_raw_evidence_refs() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["raw_evidence_refs"] = json!([]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry raw_evidence_refs"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_malformed_raw_evidence_refs() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["raw_evidence_refs"] = json!([{}]);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry raw_evidence_refs"
            ))
        );

        artifact["packets"][0]["raw_evidence_refs"] = json!(["placeholder"]);
        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry raw_evidence_refs"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_compound_verify_command() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["verify_command"] =
            json!("ripr agent verify --root . --json; cargo test");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedCommandPayload(
                "ripr agent verify --root . --json; cargo test".to_string()
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_confidence_basis() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["confidence_basis"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry confidence_basis"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_missing_related_test_or_observer() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["related_test_or_observer"] = json!(null);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry typed related_test_or_observer"
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_placeholder_guidance_fields() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["confidence_basis"] = json!("unknown");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry confidence_basis"
            ))
        );

        artifact["packets"][0]["confidence_basis"] = json!("confidence_basis_unknown");
        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry confidence_basis"
            ))
        );

        artifact["packets"][0]["confidence_basis"] = json!("static_only");
        artifact["packets"][0]["receipt_command"] = json!("receipt_command_unknown");
        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedArtifact(
                "actionable packet must carry receipt_command"
            ))
        );
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn actionable_gaps_report_rejects_disabled_language_in_later_packet() -> Result<(), String> {
        let mut artifact = actionable_gaps_report();
        let python_packet = json!({
            "canonical_gap_id": "gap:python:pricing-boundary",
            "evidence_class": "predicate_boundary",
            "gap_state": "actionable",
            "actionability": "extend_related_test",
            "language": "python",
            "language_status": "preview",
            "source_file": "src/pricing.py",
            "repair_kind": "add_boundary_assertion",
            "target_test_type": "boundary_discriminator",
            "target_test": "tests/test_pricing.py::test_boundary",
            "assertion_shape": "assert price(threshold, threshold) == expected",
            "repair_route": {
                "repair_kind": "add_boundary_assertion",
                "target_test_type": "boundary_discriminator",
                "assertion_shape": "assert price(threshold, threshold) == expected"
            },
            "verify_command": "ripr agent verify --root . --json",
            "repair_route_source": "canonical_item.repair_route",
            "verify_command_source": "canonical_item.verify_command",
            "receipt_command_or_path": "ripr agent receipt --root . --json",
            "receipt_source": "canonical_item.receipt_command",
            "public_projection_eligible": true,
            "projection_exclusion_reasons": [],
            "confidence_basis": "static_only"
        });
        artifact["packets"]
            .as_array_mut()
            .ok_or_else(|| "packets fixture must be an array".to_string())?
            .push(python_packet);

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
        );
        Ok(())
    }

    #[test]
    fn actionable_gaps_report_rejects_unsafe_related_path() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["source_file"] = json!("../outside.rs");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::OutOfWorkspacePath(
                "../outside.rs".to_string()
            ))
        );
    }

    #[test]
    fn actionable_gaps_report_rejects_unsafe_verify_command() {
        let mut artifact = actionable_gaps_report();
        artifact["packets"][0]["verify_command"] =
            json!("ripr agent verify --root ../outside --json");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedCommandPayload(
                "ripr agent verify --root ../outside --json".to_string()
            ))
        );
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn preview_gap_ledger_validates_only_when_language_is_enabled() -> Result<(), String> {
        let artifact = preview_gap_ledger();
        let disabled = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]));
        assert_eq!(
            disabled,
            Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
        );

        let enabled =
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
                .map_err(|err| format!("{err:?}"))?;
        assert_eq!(enabled.kind(), GapArtifactKind::GapDecisionLedger);
        assert_eq!(enabled.language(), Some(LanguageId::Python));
        assert_eq!(enabled.language_status(), Some(LanguageStatus::Preview));
        assert_eq!(
            enabled.static_limit_kinds(),
            ["missing_import_graph".to_string()]
        );
        assert_eq!(
            enabled.identities()[0].canonical_gap_id.as_deref(),
            Some("gap:py:pricing")
        );
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-typescript")]
    fn javascript_preview_gap_ledger_is_enabled_by_typescript_adapter() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["gap_id"] = json!("gap:js:pricing");
        artifact["records"][0]["canonical_gap_id"] = json!("gap:js:pricing");
        artifact["records"][0]["language"] = json!("javascript");

        let disabled = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]));
        assert_eq!(
            disabled,
            Err(GapArtifactRejection::DisabledLanguage(
                "javascript".to_string()
            ))
        );

        let enabled = validate_gap_artifact(
            &artifact,
            &context(&[LanguageId::Rust, LanguageId::TypeScript]),
        )
        .map_err(|err| format!("{err:?}"))?;
        assert_eq!(enabled.language(), Some(LanguageId::JavaScript));
        assert_eq!(enabled.language_status(), Some(LanguageStatus::Preview));
        assert_eq!(
            enabled.identities()[0].canonical_gap_id.as_deref(),
            Some("gap:js:pricing")
        );
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn gap_ledger_summary_uses_all_records_for_actionability_and_preview_status()
    -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"]
            .as_array_mut()
            .ok_or_else(|| "expected records array".to_string())?
            .insert(0, no_action_gap_record());

        let validated =
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
                .map_err(|err| format!("{err:?}"))?;

        assert_eq!(validated.identities().len(), 2);
        assert_eq!(validated.gap_state(), Some("actionable"));
        assert!(validated.is_actionable_gap());
        assert!(validated.is_preview());
        Ok(())
    }

    #[test]
    fn gap_ledger_summary_reports_no_action_only_when_all_records_are_no_action()
    -> Result<(), String> {
        let artifact = stamped(json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "gap_decision_ledger",
            "root": ".",
            "status": "advisory",
            "records": [
                no_action_gap_record(),
                {
                    "gap_id": "gap:rust:suppressed",
                    "canonical_gap_id": "gap:rust:suppressed",
                    "kind": "MissingBoundaryAssertion",
                    "language": "rust",
                    "language_status": "stable",
                    "scope": "repo_scoped",
                    "evidence_class": "predicate_boundary",
                    "gap_state": "suppressed",
                    "policy_state": "suppressed",
                    "repairability": "repairable",
                    "projection_eligibility": {
                        "lsp_diagnostic": {
                            "eligible": false,
                            "reason": "suppressed"
                        }
                    }
                }
            ]
        }));

        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;

        assert_eq!(validated.gap_state(), Some("no_actionable_seam"));
        assert!(validated.is_no_action_gap());
        assert!(!validated.is_actionable_gap());
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn gap_ledger_validation_checks_languages_for_every_record() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"]
            .as_array_mut()
            .ok_or_else(|| "expected records array".to_string())?
            .insert(0, no_action_gap_record());

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
        );
        Ok(())
    }

    #[test]
    fn validation_rejects_wrong_root() {
        let mut artifact = first_action();
        artifact["root"] = json!("/other/workspace");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::WrongRoot(
                "/other/workspace".to_string()
            ))
        );
    }

    #[test]
    fn validation_rejects_unsupported_schema() {
        let mut artifact = first_action();
        artifact["schema_version"] = json!("9.9");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::UnsupportedSchema("9.9".to_string()))
        );
    }

    #[test]
    fn validation_rejects_missing_identity() {
        let mut artifact = first_action();
        artifact["selected"] = json!({"path": "src/pricing.rs"});

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MissingIdentity)
        );
    }

    #[test]
    fn validation_rejects_stale_artifact() {
        let mut artifact = first_action();
        artifact["status"] = json!("stale");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::StaleArtifact)
        );
    }

    #[test]
    fn validation_rejects_out_of_workspace_related_paths() {
        let mut artifact = first_action();
        artifact["target"]["file"] = json!("../outside.rs");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::OutOfWorkspacePath(
                "../outside.rs".to_string()
            ))
        );
    }

    #[test]
    fn validation_rejects_malformed_command_payloads() {
        let mut artifact = first_action();
        artifact["commands"]["verify"] = json!("ripr agent verify --root ../outside --json");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedCommandPayload(
                "ripr agent verify --root ../outside --json".to_string()
            ))
        );
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn validation_rejects_unregistered_static_limit_kind() {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["static_limit_kind"] = json!("runtime_magic");

        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python])),
            Err(GapArtifactRejection::UnsupportedStaticLimitKind(
                "runtime_magic".to_string()
            ))
        );
    }

    #[test]
    fn validation_accepts_rust_integration_public_api_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] =
            json!("rust_integration_public_api_path_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-typescript")]
    fn validation_accepts_typescript_workspace_read_limit() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("typescript");
        artifact["records"][0]["language_status"] = json!("preview");
        artifact["records"][0]["static_limit_kind"] = json!("typescript_workspace_read_limited");

        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::TypeScript]))
            .map_err(|err| format!("{err:?}"))?;
        assert!(validated.has_static_limit());
        Ok(())
    }

    #[test]
    fn validation_accepts_rust_macro_wrapped_test_call_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] =
            json!("rust_macro_wrapped_test_call_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    fn validation_accepts_rust_macro_wrapped_assertion_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] =
            json!("rust_macro_wrapped_assertion_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    fn validation_carries_observer_dispatch_limitation_without_licensing_unknown_kinds()
    -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] = json!("rust_observer_dispatch_unresolved");
        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        assert!(validated.has_static_limit());
        artifact["records"][0]["static_limit_kind"] = json!("rust_observer_dispatch_typo");
        assert_eq!(
            validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::UnsupportedStaticLimitKind(
                "rust_observer_dispatch_typo".to_string()
            )),
        );
        Ok(())
    }

    #[test]
    fn validation_accepts_rust_value_propagation_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] = json!("rust_value_propagation_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    fn validation_accepts_rust_subprocess_binary_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] =
            json!("rust_subprocess_binary_reach_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn validation_accepts_python_transitive_reach_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["static_limit_kind"] = json!("python_transitive_reach_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    fn validation_accepts_wrapper_error_binding_static_limit_kind() -> Result<(), String> {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("rust");
        artifact["records"][0]["language_status"] = json!("stable");
        artifact["records"][0]["static_limit_kind"] = json!("wrapper_error_binding_unresolved");

        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        Ok(())
    }

    #[test]
    fn evidence_record_validates_text_static_limits_without_parsing_action_semantics()
    -> Result<(), String> {
        let artifact = json!({
            "schema_version": "0.1",
            "seam_id": "seam-2",
            "canonical_gap_id": "gap:rust:seam-2",
            "language": "rust",
            "language_status": "stable",
            "location": {
                "file": "src/lib.rs",
                "line": 12
            },
            "canonical_item": {
                "gap_state": "static_limitation",
                "verify_command": "ripr agent verify --root . --json"
            },
            "evidence_path": {},
            "static_limit_detail": "helper indirection hides the observed value"
        });

        let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        assert_eq!(validated.kind(), GapArtifactKind::EvidenceRecord);
        assert!(validated.has_text_static_limit());
        assert!(validated.static_limit_kinds().is_empty());
        Ok(())
    }

    #[test]
    fn command_root_accepts_quoted_workspace_path() {
        let workspace = root().join("quoted workspace");
        let command = format!(
            "ripr agent verify --root \"{}\" --json",
            workspace.display()
        );

        assert!(command_payload_is_safe(&workspace, &command));
    }

    #[test]
    fn command_payload_refuses_substitution_metacharacters() {
        let workspace = root();

        for command in [
            "cargo test $(id)",
            "cargo test $HOME",
            "pytest tests/test_pricing.py (id",
            "cargo test foo)",
            "cargo test foo\0bar",
            // Unterminated span: the `(` is not quoted.
            "cargo test 'foo (id",
            // PowerShell closes a `'` span on U+2019, exposing `$(id)`.
            "ripr receipt write --gap 'gap:len(x)\u{2019} $(id) \u{2018}'",
        ] {
            for windows in [false, true] {
                assert!(
                    !command_payload_is_safe_for(&workspace, command, windows),
                    "windows={windows} accepted {command:?}"
                );
            }
        }
        // On the bash form a `"` or `\` elsewhere can end or escape the span.
        // The Windows console form reads both literally (a double-quoted span
        // is the renderer's own form, and `\` is a separator), so neither can
        // substitute there (#8509).
        for command in [
            "ripr receipt write --gap 'gap:len(x)' --out \"target/r.json\"",
            "ripr receipt write --gap 'gap:len(x)' --out target\\r.json",
        ] {
            assert!(
                !command_payload_is_safe_for(&workspace, command, false),
                "bash accepted {command:?}"
            );
            assert!(
                command_payload_is_safe_for(&workspace, command, true),
                "windows refused {command:?}"
            );
        }
        for command in [
            "cargo test -p ripr 'name with spaces' -- --exact",
            // `shell_arg` quotes a gap id built from an expression; this is the
            // real receipt renderer's output, not hand-written text.
            &crate::output::receipt_write::receipt_write_command(
                "gap:rust:src/lib.rs:total:predicate_boundary:items.len()",
                "cargo test -p pricing total_boundary",
                Some("target/ripr/receipts/gap.json"),
            ),
        ] {
            assert!(
                command_payload_is_safe(&workspace, command),
                "refused {command:?}"
            );
        }
    }

    #[test]
    fn command_payload_accepts_the_producers_anchored_verify_redirect() -> Result<(), String> {
        // #4306 persists `agent verify` output where the receipt reads it and
        // #3938 anchors the target at `--root`; the first-useful-action
        // artifact carries exactly this string, so refusing it dropped the
        // whole artifact as `malformed_command_payload`. The root comes from
        // `temp_root` (#4921): a real absolute root on every host, where the
        // previous `/workspace` literal is drive-relative (not absolute) on
        // Windows and the anchored redirect was refused.
        let workspace = temp_root("command-payload-redirect")?;
        let workspace_text = crate::agent::loop_commands::display_path(&workspace);
        for command_root in [".", workspace_text.as_str()] {
            let command = if command_root == "." {
                // `--root .` anchors at the process cwd; render it against
                // the workspace so the test does not depend on the cwd.
                format!(
                    "{} > {}/target/ripr/workflow/agent-verify.json",
                    crate::agent::loop_commands::agent_verify_command(
                        ".",
                        "target/ripr/workflow/before.repo-exposure.json",
                        "target/ripr/workflow/after.repo-exposure.json",
                        None,
                    ),
                    workspace_text
                )
            } else {
                crate::agent::loop_commands::agent_verify_command(
                    command_root,
                    "target/ripr/workflow/before.repo-exposure.json",
                    "target/ripr/workflow/after.repo-exposure.json",
                    Some("target/ripr/workflow/agent-verify.json"),
                )
            };
            assert!(command.contains(" > "), "{command}");
            assert!(
                command_payload_is_safe(&workspace, &command),
                "refused {command:?}"
            );
        }
        let body = "ripr agent verify --root . --before a.json --after b.json --json";
        assert!(command_payload_is_safe(
            &workspace,
            &format!("{body} > target/ripr/workflow/agent-verify.json")
        ));
        assert!(command_payload_is_safe(
            &workspace,
            &format!("{body} > '{workspace_text}/target/ripr/dir with space/v.json'")
        ));
        for command in [
            format!("{body} > /elsewhere/target/ripr/workflow/agent-verify.json"),
            format!("{body} > {workspace_text}/src/lib.rs"),
            format!("{body} > target/other.json"),
            format!("{body} > target/ripr"),
            format!("{body} > target/ripr/../../outside.json"),
            format!("{body} > ./target/ripr/v.json"),
            format!("{body} >> target/ripr/workflow/agent-verify.json"),
            format!("{body} > other.json > target/ripr/workflow/agent-verify.json"),
            format!("{body} > target/ripr/v.json extra"),
            format!("{body} > target/ripr/v.json; id"),
            format!("{body} > 'target/ripr/it'\\''s.json'"),
            format!("{body} > 'target/ripr/a\u{2019} ; Write-Output injected #.json'"),
            format!("{body} > 'target/ripr/a\u{201c}b.json'"),
            format!("{body} > $(id)/target/ripr/v.json"),
            format!("{body} 2> target/ripr/v.json"),
            format!("{body} >target/ripr/v.json"),
            "cargo test > target/ripr/v.json | tee x".to_string(),
        ] {
            assert!(
                !command_payload_is_safe(&workspace, &command),
                "accepted {command:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn command_payload_accepts_python_test_verify_commands() {
        let workspace = root();

        assert!(command_payload_is_safe(
            &workspace,
            "pytest tests/test_pricing.py::test_discount_boundary"
        ));
        assert!(command_payload_is_safe(
            &workspace,
            "python -m unittest tests.test_pricing.TestDiscount.test_boundary"
        ));
        assert!(command_payload_is_safe(
            &workspace,
            "python -m pytest tests/test_pricing.py::test_discount_boundary"
        ));
        assert!(looks_like_command_payload(
            "python -m pytest tests/test_pricing.py::test_discount_boundary"
        ));
        for venv in [".venv/bin/python", "venv/bin/python"] {
            let command = format!("{venv} -m pytest tests/test_pricing.py::test_discount_boundary");
            assert!(command_payload_is_safe(&workspace, &command), "{command}");
            assert!(looks_like_command_payload(&command), "{command}");
        }
        assert!(!command_payload_is_safe(
            &workspace,
            ".venv/bin/python -m pip install anything"
        ));
        assert!(!command_payload_is_safe(
            &workspace,
            "/opt/venv/bin/python -m pytest tests/test_pricing.py"
        ));
        assert!(!command_payload_is_safe(
            &workspace,
            "python -m pip install anything"
        ));
        assert!(!command_payload_is_safe(
            &workspace,
            "python -m pytest ../outside/test_pricing.py"
        ));
        assert!(!command_payload_is_safe(
            &workspace,
            "python script.py --do-anything"
        ));
        assert!(!command_payload_is_safe(&workspace, "tox -e py"));
        assert!(!command_payload_is_safe(
            &workspace,
            "pytest ../outside/test_pricing.py"
        ));
        assert!(looks_like_command_payload(
            " pytest tests/test_pricing.py::test_discount_boundary"
        ));
        assert!(looks_like_command_payload(
            "python -m unittest tests.test_pricing.TestDiscount.test_boundary"
        ));
    }

    #[test]
    fn command_payload_accepts_typescript_local_runner_verify_commands() {
        let workspace = root();

        // Every form `verify_command_for_discovery` emits (RIPR-SPEC-0085).
        for command in [
            "npx --no-install jest tests/discount.test.ts",
            "npx --no-install vitest run src/util.test.ts",
            "npx --no-install ava tests/math.test.ts",
            "pnpm exec jest tests/token.test.ts",
            "pnpm exec vitest run src/util.test.ts",
            "yarn jest tests/math.test.ts",
            "yarn ava tests/math.test.ts",
            "npx --no-install mocha test/age.spec.js",
            "yarn mocha test/age.spec.js",
            "bun run vitest run src/foo.test.ts",
            "bun test tests/math.test.ts",
            "node --test tests/math.test.ts",
            "npm test -- tests/math.test.ts",
            "pnpm test -- tests/math.test.ts",
            "yarn test tests/math.test.ts",
            "npx --no-install jest 'tests/my file.test.ts'",
        ] {
            assert!(command_payload_is_safe(&workspace, command), "{command}");
        }
        // Launchers that can fetch a registry package, other binaries, and
        // the shared path and metacharacter refusals.
        for command in [
            "npx jest tests/discount.test.ts",
            "npx --yes jest tests/discount.test.ts",
            "npx --no-install some-tool tests/discount.test.ts",
            "bunx vitest run src/foo.test.ts",
            "pnpm dlx jest tests/discount.test.ts",
            "yarn dlx jest tests/discount.test.ts",
            "pnpm exec rimraf .",
            "yarn add jest",
            "bun run build",
            "npm exec jest tests/discount.test.ts",
            "npm install",
            "node -e process.exit()",
            "vitest tests/discount.test.ts",
            "npx --no-install jest ../outside/discount.test.ts",
            "npx --no-install jest tests/a.test.ts; rm -rf target",
            // Runner options can load a config, plugin or module beyond the
            // one test the packet names.
            "npx --no-install jest --config other.config.js tests/a.test.ts",
            "node --test --import ./setup.mjs tests/math.test.ts",
            "npm test -- --watch tests/math.test.ts",
            "python -m pytest -p plugin tests/test_pricing.py",
            // Absolute and parent paths run tests outside the package.
            "node --test /tmp/outside.test.js",
            "python -m pytest ..",
            "npx --no-install jest ~/outside.test.ts",
        ] {
            assert!(!command_payload_is_safe(&workspace, command), "{command}");
        }
        // Built at runtime so the local-context policy does not read the
        // fixture as a machine path.
        let drive_command = format!("pytest {}:/outside/test_pricing.py", 'C');
        assert!(!command_payload_is_safe(&workspace, &drive_command));
    }

    /// #4544: the shared validator recomputes the `source_subject` digests.
    /// Unchanged files validate; an edited anchor, a deleted file, and a
    /// missing stamp are typed rejections for both editor-consumed kinds.
    #[test]
    fn source_subject_gates_ledger_and_actionable_gaps_validation() -> Result<(), String> {
        let root = temp_root("source-subject")?;
        let result = (|| {
            fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
            fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
            fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
                .map_err(|err| err.to_string())?;
            fs::write(root.join("tests/pricing.rs"), "#[test]\nfn t() {}\n")
                .map_err(|err| err.to_string())?;
            // Rust-only so the test holds in the `--no-default-features
            // --features lang-rust` lane as well as the default build.
            let context = GapArtifactValidationContext {
                root: &root,
                enabled_languages: &[LanguageId::Rust],
                repo_config: &TEST_REPO_CONFIG,
            };
            let stamp = |artifact: Value| {
                crate::output::gap_source_subject::with_source_subject_for_test(&root, artifact)
            };
            let ledger = stamp(unstamped_rust_gap_ledger());
            let actionable = stamp(unstamped_actionable_gaps_report());
            for artifact in [&ledger, &actionable] {
                validate_gap_artifact(artifact, &context)
                    .map_err(|err| format!("current artifact rejected: {err:?}"))?;
            }

            fs::write(root.join("src/pricing.rs"), "pub fn price() -> u8 { 1 }\n")
                .map_err(|err| err.to_string())?;
            for artifact in [&ledger, &actionable] {
                assert_eq!(
                    validate_gap_artifact(artifact, &context),
                    Err(GapArtifactRejection::StaleSubject(
                        "src/pricing.rs".to_string()
                    ))
                );
            }
            fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
                .map_err(|err| err.to_string())?;

            fs::remove_file(root.join("tests/pricing.rs")).map_err(|err| err.to_string())?;
            for artifact in [&ledger, &actionable] {
                assert_eq!(
                    validate_gap_artifact(artifact, &context),
                    Err(GapArtifactRejection::StaleSubject(
                        "tests/pricing.rs".to_string()
                    ))
                );
            }

            for artifact in [
                unstamped_rust_gap_ledger(),
                unstamped_actionable_gaps_report(),
            ] {
                assert_eq!(
                    validate_gap_artifact(&artifact, &context),
                    Err(GapArtifactRejection::UnverifiableSubject(
                        "source_subject_missing"
                    ))
                );
            }

            // A stamp that omits a file the records name vouches for only part
            // of the claim, so it cannot make the artifact current.
            let mut partial = ledger.clone();
            partial["source_subject"]["files"] = json!([]);
            assert_eq!(
                validate_gap_artifact(&partial, &context),
                Err(GapArtifactRejection::UnverifiableSubject(
                    "source_subject_incomplete"
                ))
            );
            Ok(())
        })();
        fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
        result
    }

    /// A Rust gap ledger whose record names `src/pricing.rs` and
    /// `tests/pricing.rs`, valid without any preview-language adapter.
    fn unstamped_rust_gap_ledger() -> Value {
        let mut ledger = unstamped_preview_gap_ledger();
        let record = &mut ledger["records"][0];
        record["gap_id"] = json!("gap:rust:pricing");
        record["canonical_gap_id"] = json!("gap:rust:pricing");
        record["language"] = json!("rust");
        record["language_status"] = json!("stable");
        if let Some(object) = record.as_object_mut() {
            object.remove("static_limit_kind");
        }
        record["anchor"] = json!({"file": "src/pricing.rs", "line": 1});
        record["repair_route"]["target_file"] = json!("tests/pricing.rs");
        record["repair_route"]["related_test"] = json!("tests/pricing.rs::t");
        ledger
    }

    /// #4544: every file an actionable packet names is part of its subject,
    /// whatever shape `related_test_or_observer` takes, and `target_test` /
    /// `target_file` count too. Editing any of them makes the report stale.
    #[test]
    fn source_subject_covers_every_packet_related_test_shape() -> Result<(), String> {
        let root = temp_root("source-subject-packet-shapes")?;
        let result = (|| {
            fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
            for file in [
                "tests/observer.rs",
                "tests/target_test.rs",
                "tests/target_file.rs",
            ] {
                fs::write(root.join(file), "#[test]\nfn t() {}\n")
                    .map_err(|err| err.to_string())?;
            }
            let context = GapArtifactValidationContext {
                root: &root,
                enabled_languages: &[LanguageId::Rust],
                repo_config: &TEST_REPO_CONFIG,
            };
            for (shape, observer) in [
                ("string", json!("tests/observer.rs::t")),
                ("object", json!({"file": "tests/observer.rs", "name": "t"})),
                (
                    "array",
                    json!(["observer name", {"file": "tests/observer.rs", "name": "t"}]),
                ),
            ] {
                let mut report = unstamped_actionable_gaps_report();
                report["packets"][0]["related_test_or_observer"] = observer;
                report["packets"][0]["target_test"] = json!("tests/target_test.rs::t");
                report["packets"][0]["target_file"] = json!("tests/target_file.rs");
                let report =
                    crate::output::gap_source_subject::with_source_subject_for_test(&root, report);
                validate_gap_artifact(&report, &context)
                    .map_err(|err| format!("{shape}: current report rejected: {err:?}"))?;
                for file in [
                    "tests/observer.rs",
                    "tests/target_test.rs",
                    "tests/target_file.rs",
                ] {
                    fs::write(root.join(file), "#[test]\nfn t() { assert!(true) }\n")
                        .map_err(|err| err.to_string())?;
                    assert_eq!(
                        validate_gap_artifact(&report, &context),
                        Err(GapArtifactRejection::StaleSubject(file.to_string())),
                        "{shape}: {file}"
                    );
                    fs::write(root.join(file), "#[test]\nfn t() {}\n")
                        .map_err(|err| err.to_string())?;
                }
                // A stamp that drops the observer file cannot vouch for it.
                let mut partial = report.clone();
                if let Some(files) = partial["source_subject"]["files"].as_array_mut() {
                    files.retain(|file| file["path"] != json!("tests/observer.rs"));
                }
                assert_eq!(
                    validate_gap_artifact(&partial, &context),
                    Err(GapArtifactRejection::UnverifiableSubject(
                        "source_subject_incomplete"
                    )),
                    "{shape}"
                );
            }
            Ok(())
        })();
        fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
        result
    }

    #[test]
    fn workspace_gap_artifact_loader_validates_known_report_paths() -> Result<(), String> {
        let root = temp_root("loader")?;
        let first_action_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
        let parent = first_action_path
            .parent()
            .ok_or_else(|| format!("missing parent for {}", first_action_path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
        fs::write(&first_action_path, first_action().to_string())
            .map_err(|err| format!("write {}: {err}", first_action_path.display()))?;

        let actionable_path = root.join(DEFAULT_ACTIONABLE_GAPS_OUT);
        let parent = actionable_path
            .parent()
            .ok_or_else(|| format!("missing parent for {}", actionable_path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
        fs::write(&actionable_path, actionable_gaps_report().to_string())
            .map_err(|err| format!("write {}: {err}", actionable_path.display()))?;

        let report =
            validate_workspace_gap_artifact_report(&root, &[LanguageId::Rust], &TEST_REPO_CONFIG);
        assert_eq!(report.artifacts.len(), 2);
        assert!(report.rejections.is_empty());
        assert!(
            report
                .artifacts
                .iter()
                .any(|artifact| artifact.kind() == GapArtifactKind::ActionableGaps)
        );
        assert!(
            report
                .artifacts
                .iter()
                .any(|artifact| artifact.kind() == GapArtifactKind::FirstUsefulAction)
        );

        fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
        Ok(())
    }

    #[test]
    fn workspace_gap_artifact_loader_reports_rejections_for_present_invalid_artifacts()
    -> Result<(), String> {
        let root = temp_root("loader-rejection")?;
        let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
        let parent = report_path
            .parent()
            .ok_or_else(|| format!("missing parent for {}", report_path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
        fs::write(&report_path, "{")
            .map_err(|err| format!("write {}: {err}", report_path.display()))?;

        let report =
            validate_workspace_gap_artifact_report(&root, &[LanguageId::Rust], &TEST_REPO_CONFIG);
        assert!(report.artifacts.is_empty());
        assert_eq!(
            report.rejections,
            vec![GapArtifactRejection::MalformedArtifact(
                "gap artifact JSON must parse"
            )]
        );
        assert_eq!(report.rejections[0].as_str(), "malformed_artifact");

        fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
        Ok(())
    }

    // These are explicit synthetic guard discriminators, separate from the
    // real producer/projector -> framed-LSP composition proof (#7471).
    #[test]
    fn actionable_projection_rejects_unknown_missing_and_recommendation_provenance() {
        let artifact = actionable_gaps_report();
        let packet = &artifact["packets"][0];
        assert_eq!(validate_actionable_packet_projection_fields(packet), Ok(()));
        for source in [
            json!("unrecognized.verify_command"),
            json!("evidence_record.recommendation.verify_command"),
            json!(""),
            Value::Null,
            json!(42),
            json!(true),
            json!([]),
            json!({}),
        ] {
            let mut altered = packet.clone();
            altered["verify_command_source"] = source.clone();
            assert!(
                matches!(
                    validate_actionable_packet_projection_fields(&altered),
                    Err(GapArtifactRejection::MalformedArtifact(_))
                ),
                "an allow-all provenance shortcut must refuse {source}: {altered}"
            );
        }
        let mut missing = packet.clone();
        if let Some(fields) = missing.as_object_mut() {
            fields.remove("verify_command_source");
        }
        assert!(matches!(
            validate_actionable_packet_projection_fields(&missing),
            Err(GapArtifactRejection::MalformedArtifact(_))
        ));
    }

    #[test]
    fn actionable_projection_rejects_broad_snapshot_verify_with_either_recognized_source() {
        let artifact = actionable_gaps_report();
        let packet = &artifact["packets"][0];
        assert_eq!(validate_actionable_packet_projection_fields(packet), Ok(()));
        // Explicit forged-eligible negative. Shell/root safety alone permits
        // this safe command body; it does not establish bounded verification.
        for source in [
            "canonical_item.verify_command",
            "related_test_or_observer.name",
        ] {
            let mut broad = packet.clone();
            broad["verify_command_source"] = json!(source);
            broad["verify_command"] = json!(
                "ripr agent verify --root . --before target/ripr/reports/before.repo-exposure.json --after target/ripr/reports/after.repo-exposure.json --json"
            );
            assert!(
                matches!(
                    validate_actionable_packet_projection_fields(&broad),
                    Err(GapArtifactRejection::MalformedArtifact(_))
                ),
                "recognized provenance must not upgrade a broad snapshot comparison: {broad}"
            );
        }
    }

    #[test]
    fn actionable_projection_related_source_preserves_exclusion_and_payload_guards() {
        for source in [
            "canonical_item.verify_command",
            "related_test_or_observer.name",
        ] {
            let mut packet = actionable_gaps_report()["packets"][0].clone();
            packet["verify_command_source"] = json!(source);
            for (field, value) in [
                ("public_projection_eligible", json!(false)),
                (
                    "projection_exclusion_reasons",
                    json!(["unbounded_verify_command"]),
                ),
            ] {
                let mut excluded = packet.clone();
                excluded[field] = value;
                assert!(matches!(
                    validate_actionable_packet_projection_fields(&excluded),
                    Err(GapArtifactRejection::MalformedArtifact(_))
                ));
            }
        }
        for command in [
            "ripr agent verify --root ../outside --json",
            "ripr agent verify --root . --json; echo injected",
        ] {
            let mut unsafe_artifact = actionable_gaps_report();
            unsafe_artifact["packets"][0]["verify_command_source"] =
                json!("related_test_or_observer.name");
            unsafe_artifact["packets"][0]["verify_command"] = json!(command);
            assert_eq!(
                validate_gap_artifact(&unsafe_artifact, &context(&[LanguageId::Rust])),
                Err(GapArtifactRejection::MalformedCommandPayload(
                    command.to_string()
                )),
                "accepting related provenance must preserve the full command/root safety gate"
            );
        }
    }

    #[test]
    fn actionable_projection_rejects_token_equivalent_broad_snapshot_at_full_admission()
    -> Result<(), String> {
        // Retained healthy canonical fixture establishes full admission and
        // safe bounded display before these explicit forged-eligible negatives.
        let healthy = actionable_gaps_report();
        let admitted = validate_gap_artifact(&healthy, &context(&[LanguageId::Rust]))
            .map_err(|error| format!("healthy full-admission control: {error:?}"))?;
        assert_eq!(admitted.kind(), GapArtifactKind::ActionableGaps);
        assert!(!admitted.identities().is_empty());
        assert!(command_payload_is_safe(
            &TEST_ROOT,
            "cargo test -p ordinary_shop above_threshold_discounts"
        ));
        for source in [
            "canonical_item.verify_command",
            "related_test_or_observer.name",
        ] {
            for prefix in [
                "ripr  agent verify",
                "ripr\tagent verify",
                "ripr agent\tverify",
                "ripr \t agent \t verify",
                "r'i'pr agent verify",
                "\"ripr\" agent verify",
                "ripr 'agent' verify",
                "ripr ag\"en\"t verify",
                "ripr agent \"verify\"",
                "ripr agent v\"er\"ify",
            ] {
                let command = format!(
                    "{prefix} --root . --before target/ripr/reports/before.repo-exposure.json --after target/ripr/reports/after.repo-exposure.json --json"
                );
                assert!(
                    command_payload_is_safe(&TEST_ROOT, &command),
                    "setup must reach boundedness after existing command/root safety: {command:?}"
                );
                let mut negative = healthy.clone();
                negative["packets"][0]["verify_command_source"] = json!(source);
                negative["packets"][0]["verify_command"] = json!(command);
                assert!(
                    matches!(
                        validate_gap_artifact(&negative, &context(&[LanguageId::Rust])),
                        Err(GapArtifactRejection::MalformedArtifact(_))
                    ),
                    "full admission must refuse token-equivalent broad verification with {source}: {negative}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn quoted_python_comparison_identity_preserves_payload_binding_and_one_redirect() {
        let root = &TEST_ROOT;
        let identity = "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold";
        let portable = format!("ripr receipt write --root . --gap '{identity}' --status not_run");
        assert!(command_payload_is_safe(root, &portable));
        let bound = bind_portable_command(root, &portable);
        assert!(bound.as_ref().is_some_and(|command| {
            command.contains(&format!("--gap '{identity}'"))
                && !command.contains("--root .")
                && editor_command_is_safe(root, command)
        }));
        let redirected = format!(
            "{portable} > '{}'",
            root.join("target/ripr/receipt.json").display()
        );
        assert!(command_payload_is_safe(root, &redirected));
        assert!(bind_portable_command(root, &redirected).is_some());
        // Retain the existing narrowly inert single-quote substitution rule.
        assert!(command_payload_is_safe(
            root,
            "ripr receipt write --gap 'gap:len(x):$(literal)' --status not_run"
        ));
    }

    #[test]
    fn comparison_identity_does_not_relax_active_shell_or_ambiguous_quote_payloads() {
        let root = &TEST_ROOT;
        for command in [
            "ripr receipt write --gap gap:amount>=threshold",
            "ripr receipt write --gap gap:amount<threshold",
            "ripr receipt write --gap 'gap:amount>=threshold",
            "ripr receipt write --gap 'gap:amount>=threshold’'",
            "ripr receipt write --gap 'gap:amount>=threshold'\\\"",
            "ripr receipt write --gap \"$(echo injected)\"",
            "ripr receipt write --gap `echo injected`",
            "ripr agent verify --root ../outside --json",
            "ripr agent verify --root . --json; echo injected",
            "ripr agent verify --root . --json < outside",
            "ripr agent verify --root . --json >> target/ripr/verify.json",
            "ripr agent verify --root . --json>target/ripr/verify.json",
            "ripr agent verify --root . --json > ../outside.json",
        ] {
            for windows in [false, true] {
                assert!(
                    !command_payload_is_safe_for(root, command, windows),
                    "windows={windows}: active/ambiguous input must remain refused: {command:?}"
                );
            }
        }
        // A `>` inside a double-quoted span is data on the Windows console
        // form (it stays one argument in PowerShell and cmd) but an active
        // redirect on the bash form (#8509).
        let quoted = "ripr receipt write --gap \"gap:amount>=threshold\"";
        assert!(!command_payload_is_safe_for(root, quoted, false));
        assert!(command_payload_is_safe_for(root, quoted, true));
        assert!(!known_static_limit_kind("runtime_magic"));
        assert!(!known_static_limit_kind("python_arbitrary_new_limit"));
    }

    #[test]
    fn quoted_spaced_comparison_identity_and_destination_preserve_one_redirect()
    -> Result<(), String> {
        let root = &TEST_ROOT;
        for (identity, target) in [
            ("gap:python:comparison:amount > threshold", None),
            (
                "gap:python:comparison:amount > threshold",
                Some("target/ripr/receipt.json"),
            ),
            (
                "gap:python:comparison:amount",
                Some("target/ripr/receipt > data.json"),
            ),
            (
                "gap:python:comparison:amount > threshold",
                Some("target/ripr/receipt > data.json"),
            ),
        ] {
            let body = format!("ripr receipt write --root . --gap '{identity}' --status not_run");
            let command = match target {
                Some(target) => format!("{body} > '{target}'"),
                None => body.clone(),
            };
            assert!(
                command_payload_is_safe(root, &command),
                "a whole single-quoted comparison is data: {command:?}"
            );
            assert_eq!(
                strip_workspace_redirect(root, &command),
                Some(body.as_str()),
                "only the real trailing redirect may be removed: {command:?}"
            );
            let bound = bind_portable_command(root, &command)
                .ok_or_else(|| format!("the safe portable route must bind: {command:?}"))?;
            assert!(
                bound.contains(&format!("--gap '{identity}'")) && !bound.contains("--root ."),
                "binding must preserve the entire quoted identity and select the root: {bound:?}"
            );
            assert!(editor_command_is_safe(root, &bound), "{bound:?}");
            if let Some(target) = target {
                // This is a lexical in-root target. No file is created, and
                // it makes no claim that this filename is valid on Windows.
                // The binder re-renders the anchored target with the host
                // renderer, so the expected ending is that rendering, not a
                // hard-coded quoting style (#8509).
                let bound_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
                let rendered = crate::agent::loop_commands::shell_arg_for(
                    &crate::agent::loop_commands::anchored_redirect_target(&bound_root, target),
                    cfg!(windows),
                );
                assert!(
                    bound.ends_with(&format!("> {rendered}")),
                    "binding must preserve and anchor the whole target: {bound:?}"
                );
            }
        }
        Ok(())
    }

    /// #8153: the binder's Windows core reuses recovery-parser console
    /// quoting (literal `\`, `""` doubling, even trailing-separator runs)
    /// so Linux CI covers the host that actually emits that form.
    #[test]
    fn command_tokens_for_windows_agrees_with_the_recovery_parser() -> Result<(), String> {
        use crate::agent::command_specs::shell_words_for;
        use crate::agent::loop_commands::shell_arg_for;

        for value in [
            format!("C:{}tmp{}probe win space", '\\', '\\'),
            "with\"quote".to_string(),
            format!("C:{}repo{}", '\\', '\\'),
            "folder space\\".to_string(),
        ] {
            let rendered = shell_arg_for(&value, true);
            let command = format!("ripr check --root {rendered} --base main");
            let recovered = shell_words_for(&command, true)
                .ok_or_else(|| format!("recovery parser withheld {command}"))?;
            let binder = command_tokens_for(&command, true);
            if binder != recovered {
                return Err(format!(
                    "binder Windows tokens must be the recovery parser, not a fourth dialect: {command} -> {binder:?} vs {recovered:?}"
                ));
            }
            if !binder
                .windows(2)
                .any(|pair| pair == ["--root", value.as_str()])
            {
                return Err(format!(
                    "Windows console token did not round-trip: {rendered} -> {binder:?}"
                ));
            }
        }
        Ok(())
    }

    /// #8153: `items.len()` is `shell_arg_for`-quoted on Windows (`"...()"`),
    /// which the bash-only metacharacter walk refused. The same double-quoted
    /// form stays refused on the bash core.
    #[test]
    fn command_payload_is_safe_for_windows_console_len_identity() {
        let workspace = root();
        let gap = "gap:rust:src/lib.rs:total:predicate_boundary:items.len()";
        let verify = "cargo test -p pricing total_boundary";
        let out = "target/ripr/receipts/gap.json";
        let windows_command = format!(
            "ripr receipt write --gap {} --verify-command {} --status not_run --out {}",
            crate::agent::loop_commands::shell_arg_for(gap, true),
            crate::agent::loop_commands::shell_arg_for(verify, true),
            crate::agent::loop_commands::shell_arg_for(out, true),
        );
        assert!(
            command_payload_is_safe_for(&workspace, &windows_command, true),
            "Windows console-quoted len() identity must be payload-safe: {windows_command}"
        );
        assert!(
            !command_payload_is_safe_for(&workspace, &windows_command, false),
            "bash core must keep refusing `\"` around substitution punctuation: {windows_command}"
        );
        let bash_command = format!(
            "ripr receipt write --gap {} --verify-command {} --status not_run --out {}",
            crate::agent::loop_commands::shell_arg_for(gap, false),
            crate::agent::loop_commands::shell_arg_for(verify, false),
            crate::agent::loop_commands::shell_arg_for(out, false),
        );
        assert!(
            command_payload_is_safe_for(&workspace, &bash_command, false),
            "bash single-quoted len() identity must stay payload-safe: {bash_command}"
        );
    }

    /// #8153: a spaced root binds through the Windows console form, and the
    /// bash core keeps single quotes. Both directions run on any host.
    #[test]
    fn bind_portable_command_for_is_host_aware() -> Result<(), String> {
        let root = std::env::temp_dir().join("ripr bind win space");
        let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
        let portable = "ripr agent verify --root . --json";
        for windows in [false, true] {
            let expected_arg = crate::agent::loop_commands::shell_arg_for(&bound, windows);
            let expected = format!("ripr agent verify --root {expected_arg} --json");
            let once = bind_portable_command_for(&root, portable, windows);
            if once.as_deref() != Some(expected.as_str()) {
                return Err(format!(
                    "windows={windows}: {portable:?} bound to {once:?}, expected {expected:?}"
                ));
            }
            let twice = bind_portable_command_for(&root, &expected, windows);
            if twice.as_deref() != Some(expected.as_str()) {
                return Err(format!(
                    "windows={windows}: binding is not idempotent: {expected:?} -> {twice:?}"
                ));
            }
            if !editor_command_is_safe_for(&root, &expected, windows) {
                return Err(format!(
                    "windows={windows}: binder rendering must be editor-safe: {expected}"
                ));
            }
        }
        Ok(())
    }

    /// #8153: a Windows-quoted comparison identity and redirect target with
    /// `>` stay one token each; the portable `--root .` still binds.
    #[test]
    fn bind_portable_command_for_windows_preserves_quoted_comparison_and_redirect()
    -> Result<(), String> {
        let root = &TEST_ROOT;
        let identity = "gap:python:comparison:amount > threshold";
        let target = "target/ripr/receipt > data.json";
        let quoted_identity = crate::agent::loop_commands::shell_arg_for(identity, true);
        let quoted_target = crate::agent::loop_commands::shell_arg_for(target, true);
        let command = format!(
            "ripr receipt write --root . --gap {quoted_identity} --status not_run > {quoted_target}"
        );
        if !command_payload_is_safe_for(root, &command, true) {
            return Err(format!(
                "Windows-quoted comparison payload must be safe: {command}"
            ));
        }
        let bound = bind_portable_command_for(root, &command, true)
            .ok_or_else(|| format!("Windows-quoted portable route must bind: {command}"))?;
        if bound.contains("--root .") || !bound.contains(&format!("--gap {quoted_identity}")) {
            return Err(format!(
                "binding must keep the quoted identity and select the root: {bound}"
            ));
        }
        let bound_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
        let anchored = crate::agent::loop_commands::shell_arg_for(
            &crate::agent::loop_commands::anchored_redirect_target(&bound_root, target),
            true,
        );
        if !bound.ends_with(&anchored) {
            return Err(format!(
                "binding must preserve and anchor the whole Windows-quoted target: {bound}"
            ));
        }
        if !editor_command_is_safe_for(root, &bound, true) {
            return Err(format!(
                "bound Windows command must be editor-safe: {bound}"
            ));
        }
        Ok(())
    }

    /// #8509: the bash apostrophe escape `'\''` is withheld on both host
    /// forms (no Windows console reads it, and the token scan cannot follow
    /// it), while a plain separator backslash still binds on Windows (#8153).
    #[test]
    fn bind_portable_command_for_withholds_apostrophe_escape_on_both_hosts() {
        let root = std::env::temp_dir().join("ripr-escape-root");
        let escaped = "ripr receipt write --verify-command 'ripr check --note it'\\''s --root . --json' --root . --json";
        for windows in [false, true] {
            assert_eq!(
                bind_portable_command_for(&root, escaped, windows),
                None,
                "windows={windows}"
            );
        }
        let plain = "ripr agent verify --note 'path\\file' --root sub --json";
        assert_eq!(
            bind_portable_command_for(&root, plain, true),
            Some(plain.to_string())
        );
    }

    /// #8153: substring decode of a simple Windows console token; `""`
    /// doubling stays with the recovery parser (owned decode) and is
    /// withheld from this `&str` undo.
    #[test]
    fn shell_arg_token_for_undoes_simple_windows_console_quotes() {
        assert_eq!(
            shell_arg_token_for(r#""ws/probe win space""#, true),
            Some("ws/probe win space")
        );
        assert_eq!(
            shell_arg_token_for(r#""target/ripr/receipt > data.json""#, true),
            Some("target/ripr/receipt > data.json")
        );
        assert_eq!(shell_arg_token_for(r#""a""b""#, true), None);
        assert_eq!(
            shell_arg_token_for("'gap:len(x):$(literal)'", true),
            Some("gap:len(x):$(literal)")
        );
        assert_eq!(
            shell_arg_token_for("'gap:len(x):$(literal)'", false),
            Some("gap:len(x):$(literal)")
        );
        assert_eq!(shell_arg_token_for(r#""ws/probe win space""#, false), None);
    }

    /// #8153: unquoted substitution stays refused on both cores.
    #[test]
    fn command_payload_is_safe_for_still_refuses_unquoted_substitution_on_both_hosts() {
        let workspace = root();
        for windows in [false, true] {
            for command in [
                "cargo test $(id)",
                "cargo test $HOME",
                "ripr check --root . --json; echo pwned",
                r#"ripr receipt write --gap "$(id)" --status not_run"#,
            ] {
                assert!(
                    !command_payload_is_safe_for(&workspace, command, windows),
                    "windows={windows} accepted {command:?}"
                );
            }
        }
    }

    #[test]
    fn quoted_comparison_data_keeps_duplicate_redirects_and_other_metacharacters_refused() {
        let root = &TEST_ROOT;
        for command in [
            "ripr receipt write --root . --gap 'gap:amount > threshold' > target/ripr/one.json > target/ripr/two.json",
            "ripr receipt write --root . --gap 'gap:amount > threshold' > 'target/ripr/one.json' extra",
            "ripr receipt write --root . --gap 'gap:amount > threshold' >> target/ripr/one.json",
            "ripr receipt write --root . --gap 'gap:amount;threshold' --status not_run",
            "ripr receipt write --root . --gap 'gap:amount|threshold' --status not_run",
            "ripr receipt write --root . --gap 'gap:amount&threshold' --status not_run",
            "ripr receipt write --root . --gap 'gap:amount;threshold' > target/ripr/one.json",
            "ripr receipt write --root . --gap 'gap:amount|threshold' > target/ripr/one.json",
            "ripr receipt write --root . --gap 'gap:amount&threshold' > target/ripr/one.json",
        ] {
            assert!(
                !command_payload_is_safe(root, command),
                "comparison quoting must not admit unrelated syntax: {command:?}"
            );
            assert!(
                !editor_command_is_safe(root, command),
                "unsafe input must also be withheld at the editor guard: {command:?}"
            );
        }
    }

    #[test]
    fn validated_gap_artifact_enum_enforces_variant_payload_invariants() -> Result<(), String> {
        let ctx = context(&[LanguageId::Rust]);

        let actionable = validate_gap_artifact(&actionable_gaps_report(), &ctx)
            .map_err(|err| format!("{err:?}"))?;
        assert!(matches!(
            actionable,
            ValidatedGapArtifact::ActionableGaps(_)
        ));
        assert_eq!(
            actionable.corpus_currentness(),
            Some(GapArtifactCorpusCurrentness::CurrentRustWorkspace)
        );
        assert!(actionable.corpus_currentness_json().is_some());

        let first =
            validate_gap_artifact(&first_action(), &ctx).map_err(|err| format!("{err:?}"))?;
        assert!(matches!(first, ValidatedGapArtifact::FirstUsefulAction(_)));
        assert_eq!(first.corpus_currentness(), None);
        assert!(first.corpus_currentness_json().is_none());
        assert_eq!(first.identities().len(), 1);

        let evidence_json = json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "seam_id": "seam-ev",
            "location": { "file": "src/lib.rs", "line": 1 },
            "canonical_item": {
                "gap_state": "actionable",
                "verify_command": "ripr agent verify --root . --json"
            },
            "evidence_path": {}
        });
        let evidence =
            validate_gap_artifact(&evidence_json, &ctx).map_err(|err| format!("{err:?}"))?;
        assert!(matches!(evidence, ValidatedGapArtifact::EvidenceRecord(_)));
        assert_eq!(evidence.corpus_currentness(), None);
        assert!(evidence.corpus_currentness_json().is_none());
        assert_eq!(evidence.identities().len(), 1);
        assert!(evidence.receipt_commands().is_empty());

        let receipt_json = json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "agent_receipt",
            "canonical_gap_id": "gap:rust:receipt",
            "movement": "evidence_improved",
            "inputs": {
                "verify": "target/ripr/verify.json"
            },
            "target": {
                "file": "src/lib.rs"
            }
        });
        let receipt =
            validate_gap_artifact(&receipt_json, &ctx).map_err(|err| format!("{err:?}"))?;
        assert!(matches!(receipt, ValidatedGapArtifact::AgentReceipt(_)));
        assert_eq!(receipt.corpus_currentness(), None);
        assert!(receipt.corpus_currentness_json().is_none());
        assert_eq!(receipt.identities().len(), 1);
        assert!(receipt.verify_commands().is_empty());
        assert!(receipt.receipt_commands().is_empty());
        assert!(receipt.verify_command_specs().is_empty());
        assert!(receipt.receipt_command_specs().is_empty());
        assert!(receipt.is_safe_projection_input());
        Ok(())
    }
}
