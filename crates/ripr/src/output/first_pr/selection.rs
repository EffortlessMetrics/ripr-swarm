//! Represent an actionable gap or recovery and project it into a start-here packet.

use super::STATIC_EVIDENCE_BOUNDARY;
use super::ledger_selection::regenerate_gap_ledger_command;
use super::options::FirstPrOptions;
use crate::domain::CommandSpec;
use crate::output::start_here_state::{
    START_HERE_PREVIEW_LIMITED, normalize_start_here_output_state,
};
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Selection {
    TopGap(Box<TopGapSelection>),
    MissingArtifact {
        id: String,
        label: String,
        path: String,
        regeneration_command: String,
        // Boxed to keep the variant small: CommandSpec is a wide struct
        // and `Selection` is matched by value on the render paths.
        command_spec: Option<Box<CommandSpec>>,
    },
    Blocked {
        state: String,
        message: String,
        next_command: Option<String>,
        reason_code: Option<String>,
        withhold_gap_ledger_regeneration: bool,
    },
    NoAction {
        state: String,
        reason: String,
        records_total: usize,
    },
}

impl Selection {
    pub(super) fn missing_artifact(
        id: &str,
        label: &str,
        path: &str,
        regeneration_command: String,
        command_spec: Option<CommandSpec>,
    ) -> Self {
        Self::MissingArtifact {
            id: id.to_string(),
            label: label.to_string(),
            path: path.to_string(),
            regeneration_command,
            command_spec: command_spec.map(Box::new),
        }
    }

    pub(super) fn blocked(state: &str, message: String, next_command: Option<String>) -> Self {
        Self::Blocked {
            state: state.to_string(),
            message,
            next_command,
            reason_code: None,
            withhold_gap_ledger_regeneration: false,
        }
    }

    pub(super) fn blocked_with_reason(
        state: &str,
        reason_code: &str,
        message: String,
        next_command: Option<String>,
    ) -> Self {
        Self::Blocked {
            state: state.to_string(),
            message,
            next_command,
            reason_code: Some(reason_code.to_string()),
            withhold_gap_ledger_regeneration: false,
        }
    }

    pub(super) fn no_action(state: &str, reason: String, records_total: usize) -> Self {
        Self::NoAction {
            state: state.to_string(),
            reason,
            records_total,
        }
    }

    pub(super) fn status(&self) -> &'static str {
        match self {
            Self::TopGap(_) => "actionable",
            Self::MissingArtifact { .. } | Self::Blocked { .. } => "blocked",
            Self::NoAction { .. } => "no_action",
        }
    }

    pub(super) fn warning(&self) -> Option<String> {
        match self {
            Self::MissingArtifact { label, path, .. } => {
                Some(format!("{label} is missing: {path}"))
            }
            Self::Blocked { message, .. } => Some(message.clone()),
            Self::TopGap(_) | Self::NoAction { .. } => None,
        }
    }

    pub(super) fn is_unbound_no_action_limit(&self) -> bool {
        matches!(self, Self::Blocked { reason_code: Some(code), .. }
            if matches!(code.as_str(), "check_output_wrong_root" | "source_currentness_unavailable"))
    }

    pub(super) fn agent_packet_command(&self) -> Option<String> {
        let Self::TopGap(top_gap) = self else {
            return None;
        };
        top_gap.agent_packet_command.clone()
    }

    pub(super) fn gap_ledger_regeneration_command(
        &self,
        root: &Path,
        options: &FirstPrOptions,
    ) -> Option<String> {
        // The normal generator writes to the selected ledger path, so it
        // cannot be offered for an explicitly supplied malformed or unread input.
        (!self.is_unbound_no_action_limit()
            && !matches!(
                self,
                Self::Blocked {
                    withhold_gap_ledger_regeneration: true,
                    ..
                }
            ))
        .then(|| regenerate_gap_ledger_command(root, options))
    }

    pub(super) fn commands_json(&self, root: &Path, options: &FirstPrOptions) -> Value {
        let mut commands = Map::new();
        if let Some(command) = self.gap_ledger_regeneration_command(root, options) {
            commands.insert("regenerate_gap_ledger".to_string(), Value::String(command));
        }
        match self {
            Self::TopGap(top_gap) => {
                if let Some(command) = &top_gap.agent_packet_command {
                    commands.insert("agent_packet".to_string(), Value::String(command.clone()));
                }
                // The review card's repair start stays on `selected` only: the
                // editor's first-pr projection fails the whole packet closed on
                // a `commands` value outside its allowlist, and `agent repair`
                // is not on it.
                // The carried analysis-outcome step also stays in selected
                // metadata and Markdown: `ripr check` is outside that editor
                // allowlist. Do not make an otherwise usable packet unsafe.
                commands.insert(
                    "verify".to_string(),
                    Value::String(top_gap.verify_command.clone()),
                );
                commands.insert(
                    "receipt".to_string(),
                    Value::String(top_gap.receipt_command.clone()),
                );
            }
            Self::MissingArtifact {
                regeneration_command,
                ..
            } => {
                commands.insert(
                    "next".to_string(),
                    Value::String(regeneration_command.clone()),
                );
            }
            Self::Blocked { next_command, .. } => {
                if let Some(command) = next_command {
                    commands.insert("next".to_string(), Value::String(command.clone()));
                }
            }
            Self::NoAction { .. } => {}
        }
        Value::Object(commands)
    }

    pub(super) fn to_json(&self) -> Value {
        match self {
            Self::TopGap(top_gap) => top_gap.to_json(),
            Self::MissingArtifact {
                id,
                label,
                path,
                regeneration_command,
                command_spec,
            } => {
                // FIX #1617 slice 2: the typed spec is additive beside the
                // legacy string; the `commands` map stays string-only.
                let mut value = json!({
                    "state": "missing_artifact",
                    "output_state": normalize_start_here_output_state("missing_artifact"),
                    "artifact": {
                        "id": id,
                        "label": label,
                        "path": path
                    },
                    "next_action": "regenerate_missing_artifact",
                    "regeneration_command": regeneration_command
                });
                if let Some(spec) = command_spec
                    && let Ok(spec_value) = serde_json::to_value(spec)
                {
                    value["regeneration_command_spec"] = spec_value;
                }
                value
            }
            Self::Blocked {
                state,
                message,
                next_command,
                reason_code,
                ..
            } => {
                let mut value = json!({
                    "state": state,
                    "output_state": normalize_start_here_output_state(state),
                    "message": message,
                    "next_command": next_command
                });
                if let Some(reason_code) = reason_code {
                    value["reason_code"] = Value::String(reason_code.clone());
                }
                value
            }
            Self::NoAction {
                state,
                reason,
                records_total,
            } => json!({
                "state": state,
                "output_state": normalize_start_here_output_state(state),
                "reason": reason,
                "records_total": records_total
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TopGapSelection {
    pub(super) gap_id: String,
    pub(super) canonical_gap_id: Option<String>,
    pub(super) language: Option<String>,
    pub(super) language_status: Option<String>,
    pub(super) kind: String,
    pub(super) source_artifact: String,
    pub(super) changed_behavior: Option<String>,
    pub(super) current_evidence_strength: String,
    pub(super) missing_discriminator: String,
    pub(super) focused_proof_intent: String,
    pub(super) why: String,
    pub(super) repair_route: String,
    pub(super) target_file: Option<String>,
    pub(super) related_test: Option<String>,
    pub(super) suggested_assertion: Option<String>,
    pub(super) anchor_file: Option<String>,
    pub(super) anchor_line: Option<u64>,
    pub(super) anchor_owner: Option<String>,
    pub(super) dedupe_fingerprint: Option<String>,
    pub(super) analysis_outcome_command: Option<String>,
    pub(super) verify_command: String,
    pub(super) receipt_command: String,
    /// Human-only shell forms; never execution or receipt identity authority.
    pub(super) command_context: Option<Value>,
    /// `None` for a review-card selection: its carried receipt command names
    /// its own output, and first-pr does not parse commands for paths.
    pub(super) receipt_path: Option<String>,
    pub(super) receipt_command_source: String,
    pub(super) receipt_state: Option<String>,
    pub(super) static_limit_kind: Option<String>,
    pub(super) static_limit_detail: Option<String>,
    /// `None` for a review-card selection: `agent packet --gap-id` resolves
    /// ledger gaps, and the card is not one of them.
    pub(super) agent_packet_command: Option<String>,
    /// The review card's `llm_guidance.repair_command`, carried unchanged
    /// (#3906). Ledger selections never carry one: first-pr does not build
    /// `agent repair` from a gap id, probe id, or seam id.
    pub(super) repair_command: Option<String>,
    /// The static re-check after verify on the check-output route: rerun
    /// check over the working tree and compare it with the check report the
    /// gap came from. `None` when that report is absent or a repair start
    /// carries its own after phase.
    pub(super) static_recheck_command: Option<String>,
    /// The one recommended follow-through for a Python/TypeScript ledger gap
    /// (#10709): the gap-bound `ripr agent repair` start, present only when
    /// the shared agent-packet validator accepts the record, the same
    /// decision `ripr check` uses to print that start. `None` leaves the
    /// by-hand verify/receipt route as the only route (fail closed).
    pub(super) recommended_repair_command: Option<String>,
}

impl TopGapSelection {
    pub(super) fn to_json(&self) -> Value {
        let mut value = json!({
            "state": "top_gap",
            "output_state": self.output_state(),
            "gap_id": self.gap_id,
            "canonical_gap_id": self.canonical_gap_id,
            "language": self.language,
            "language_status": self.language_status,
            "kind": self.kind,
            "source_artifact": self.source_artifact,
            "changed_behavior": self.changed_behavior,
            "current_evidence_strength": self.current_evidence_strength,
            "missing_discriminator": self.missing_discriminator,
            "focused_proof_intent": self.focused_proof_intent,
            "why": self.why,
            "repair": {
                "route": self.repair_route,
                "target_file": self.target_file,
                "related_test": self.related_test,
                "suggested_assertion": self.suggested_assertion
            },
            "anchor": {
                "file": self.anchor_file,
                "line": self.anchor_line,
                "owner": self.anchor_owner,
                "dedupe_fingerprint": self.dedupe_fingerprint
            },
            "verify_command": self.verify_command,
            "receipt_command": self.receipt_command,
            "receipt_path": self.receipt_path,
            "receipt_command_source": self.receipt_command_source,
            "receipt_state": self.receipt_state,
            "static_limit_kind": self.static_limit_kind,
            "static_limit_detail": self.static_limit_detail,
            "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
            "agent_packet_command": self.agent_packet_command
        });
        if let Some(context) = &self.command_context {
            value["command_context"] = context.clone();
        }
        // Present only when carried, like the card field it projects; ledger
        // selections keep their existing shape.
        if let Some(command) = &self.repair_command {
            value["repair_command"] = Value::String(command.clone());
        }
        if let Some(command) = &self.recommended_repair_command {
            value["recommended_repair_command"] = Value::String(command.clone());
        }
        if let Some(command) = &self.analysis_outcome_command {
            value["analysis_outcome_command"] = Value::String(command.clone());
        }
        if let Some(command) = &self.static_recheck_command {
            value["static_recheck_command"] = Value::String(command.clone());
        }
        value
    }

    pub(super) fn output_state(&self) -> &'static str {
        if self.language_status.as_deref() == Some("preview") || self.static_limit_kind.is_some() {
            START_HERE_PREVIEW_LIMITED
        } else {
            normalize_start_here_output_state("top_gap")
        }
    }
}
