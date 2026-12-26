//! Versioned `CodeAction` data contract (#1892, #1661, RIPR-SPEC-0129).
//!
//! Every ripr code action carries a bounded `data` payload so a client (or a
//! future `codeAction/resolve` handler, #1751) can identify what the action
//! addresses without parsing title text. The payload mirrors the
//! `stable_id()` disclosure posture: hashed identities and producer-owned
//! identifiers only — no absolute paths, no fix-instruction summaries, no
//! retrieval references (those belong to resolve). Each action also carries
//! its stable snake_case machine name (`action_name`), which joins the
//! `action_id` fingerprint so constructors that share one command id on one
//! diagnostic still fingerprint distinctly.
//!
//! Disabled reasons are a closed vocabulary. Only reasons with a real
//! producer in the current code may be emitted (real producers only,
//! `docs/LEARNINGS.md`); reserved variants name their future producer and
//! the emit guard keeps them unemittable until that producer lands.
//!
//! The backend health gate can disclose retained actions inert to a
//! disabled-capable client. Missing snapshots and blocked roots stay
//! omit-only; retained presentation does not grant execution authority.

use super::capabilities::ADVERTISED_CODE_ACTION_KINDS;
use serde_json::Value;
use tower_lsp_server::ls_types::{Diagnostic, NumberOrString};

/// Payload schema version for `CodeAction.data` (#1892). Bump only with a
/// spec amendment to RIPR-SPEC-0129.
pub(super) const RIPR_CODE_ACTION_DATA_SCHEMA_VERSION: &str = "ripr-code-action-data-v1";

/// Closed vocabulary of machine-readable disabled reasons carried in
/// `CodeAction.data.disabled_reason`. Conservative language only: a reason
/// names why the action cannot execute, never an evidence verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActionDisabledReason {
    /// The shared analysis-health gate blocks current actions on retained
    /// evidence (#7458).
    AnalysisNotCurrent,
    /// The current snapshot no longer carries the diagnostic the action
    /// addresses (stale gap-diagnostic suppression in `lsp/actions.rs`).
    StaleSnapshot,
    /// The negotiated client profile did not advertise the command the
    /// action would execute (disabled form of the #1776 filter).
    ClientCapabilityMissing,
    /// The gap record carries no safe verification command, so the verify
    /// handoff cannot be constructed.
    VerificationRouteUnavailable,
    /// The gap record carries no safe receipt command, so the receipt
    /// handoff cannot be constructed.
    ReceiptRouteUnavailable,
    /// The action addresses a preview/static limitation (a cross-language
    /// unresolved test target suppressed the repair-packet surface).
    PreviewOrStaticLimitation,
    /// The finding has no bounded repair route yet: its seam fails the
    /// producer-owned repair-packet flip (or no fix site is known): ripr
    /// lacks a selected test target or the exact discriminator it must
    /// check (#13716). Distinct from a static
    /// limitation, which names something ripr cannot trace.
    RepairRouteNotReady,
    /// The seam repair start would be refused right now because tracked
    /// source files differ from HEAD (#13636): the shared before-phase
    /// checks (`app::repair_attempt::seam_start_refused_files`) name them.
    /// That is the dirty production premise and, since #16645, the files the
    /// start's exact surface check refuses over, such as a dirty selected
    /// test file. The emitted human text carries the commit step.
    UncommittedProductionChange,
    /// The committed snapshot came from an interactive refresh that deferred
    /// the full spot inventory (`seams_deferred`, #13636), so no seam-bound
    /// repair start exists for the finding yet. The emitted human text names
    /// the full refresh; it does not promise a start after it.
    SeamEvidenceDeferred,
    /// The configuration builds no spot inventory even on a full refresh
    /// (the default `actionable` diagnostic profile, or spot diagnostics
    /// off; #13636), so no seam-bound repair start exists for the finding.
    /// The emitted human text names the setting and the full refresh.
    SeamInventoryNotEnabled,
    // Reserved below: closed-vocabulary members with named future producers.
    // The emit guard (`disabled_reason_emittable`) keeps every reserved
    // reason unemitted until its producer lands — real producers only.
    /// Reserved: producer is a document-version staleness path that
    /// suppresses actions when the open document moved past the snapshot.
    StaleDocument,
    /// Reserved: producer is the backend root gate, which today
    /// stays omit-only (see module docs).
    WorkspaceRootBlocked,
    /// Reserved: producer is the quickfix repair-action fix-site resolution
    /// (#1904).
    FixSiteUnavailable,
    /// Reserved: producer is the quickfix exact-replacement availability
    /// check (#1904).
    ExactReplacementUnavailable,
    /// Reserved: producer is the quickfix ambiguous fix-site check (#1904).
    AmbiguousFixSite,
    /// Reserved: producer is the quickfix allowed-edit-surface check
    /// (#1904).
    OutsideAllowedEditSurface,
    /// Reserved: producer is the session-configuration validation path.
    ConfigurationInvalid,
}

impl ActionDisabledReason {
    /// Machine-readable reason string for `data.disabled_reason`.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::AnalysisNotCurrent => "analysis_not_current",
            Self::StaleSnapshot => "stale_snapshot",
            Self::StaleDocument => "stale_document",
            Self::ClientCapabilityMissing => "client_capability_missing",
            Self::VerificationRouteUnavailable => "verification_route_unavailable",
            Self::ReceiptRouteUnavailable => "receipt_route_unavailable",
            Self::PreviewOrStaticLimitation => "preview_or_static_limitation",
            Self::RepairRouteNotReady => "repair_route_not_ready",
            Self::UncommittedProductionChange => "uncommitted_production_change",
            Self::SeamEvidenceDeferred => "seam_evidence_deferred",
            Self::SeamInventoryNotEnabled => "seam_inventory_not_enabled",
            Self::WorkspaceRootBlocked => "workspace_root_blocked",
            Self::FixSiteUnavailable => "fix_site_unavailable",
            Self::ExactReplacementUnavailable => "exact_replacement_unavailable",
            Self::AmbiguousFixSite => "ambiguous_fix_site",
            Self::OutsideAllowedEditSurface => "outside_allowed_edit_surface",
            Self::ConfigurationInvalid => "configuration_invalid",
        }
    }

    /// Human-readable `CodeAction.disabled.reason` text (LSP surfaces it in
    /// the editor UI). Advisory, conservative wording.
    pub(super) fn human_reason(self) -> &'static str {
        match self {
            Self::AnalysisNotCurrent => {
                "Analysis is not current; wait or resolve the failure and refresh analysis"
            }
            Self::StaleSnapshot => {
                "Analysis snapshot changed; refresh analysis before using this action"
            }
            Self::ClientCapabilityMissing => {
                "This editor did not advertise the command this action needs; run the same step from the ripr CLI instead"
            }
            Self::VerificationRouteUnavailable => {
                "This gap record has no safe verification command; refresh analysis, or run the project test command yourself after editing"
            }
            Self::ReceiptRouteUnavailable => {
                "This gap record has no safe receipt command; run the verify step first, then refresh analysis"
            }
            Self::PreviewOrStaticLimitation => {
                "Static limitation: ripr has no bounded repair route for this finding yet; inspect the test target by hand"
            }
            Self::RepairRouteNotReady => {
                "ripr does not have a complete repair route for this finding yet (a test to extend and the exact value it must check); copy the context packet and inspect it by hand"
            }
            Self::UncommittedProductionChange => {
                "Commit your uncommitted source files first, then run the repair start again; it refuses to begin while they are uncommitted."
            }
            Self::SeamEvidenceDeferred => {
                "The last save ran a quick analysis that skips repair spots, so there is no repair start here yet; run \"ripr: Refresh Full Analysis\", then check this finding again."
            }
            Self::SeamInventoryNotEnabled => {
                "Your ripr settings skip repair spots, so there is no repair start here; set ripr.diagnosticProfile to \"full\" and ripr.seamDiagnostics to true in your editor settings (diagnostic_profile and seam_diagnostics under [lsp] in ripr.toml apply only where no editor setting overrides them, and \"rust\" must be enabled under [languages]), then run \"ripr: Refresh Full Analysis\"."
            }
            Self::StaleDocument => "The document changed after this analysis snapshot",
            Self::WorkspaceRootBlocked => "The workspace root is blocked for analysis",
            Self::FixSiteUnavailable => "No fix site is available for this finding",
            Self::ExactReplacementUnavailable => "No exact replacement is available",
            Self::AmbiguousFixSite => "The fix site is ambiguous",
            Self::OutsideAllowedEditSurface => "The fix is outside the allowed edit surface",
            Self::ConfigurationInvalid => "The session configuration is invalid",
        }
    }
}

/// `CodeAction.disabled.reason` text for the one `PreviewOrStaticLimitation`
/// producer whose cause is a cross-language test target the analysis could
/// not resolve. Same-language static limitations use
/// [`ActionDisabledReason::human_reason`] instead, so the editor never claims
/// a language boundary the finding does not cross (#13797).
pub(super) const CROSS_LANGUAGE_LIMITATION_REASON: &str = "Static preview limitation: this finding crosses a language boundary ripr cannot trace; inspect the test target by hand";

/// Reasons a real producer emits today (#1892).
pub(super) const EMITTED_DISABLED_REASONS: &[ActionDisabledReason] = &[
    ActionDisabledReason::AnalysisNotCurrent,
    ActionDisabledReason::StaleSnapshot,
    ActionDisabledReason::ClientCapabilityMissing,
    ActionDisabledReason::VerificationRouteUnavailable,
    ActionDisabledReason::ReceiptRouteUnavailable,
    ActionDisabledReason::PreviewOrStaticLimitation,
    ActionDisabledReason::RepairRouteNotReady,
    ActionDisabledReason::UncommittedProductionChange,
    ActionDisabledReason::SeamEvidenceDeferred,
    ActionDisabledReason::SeamInventoryNotEnabled,
];

/// Reserved reasons with named future producers. Never emitted until the
/// producer lands (real producers only).
pub(super) const RESERVED_DISABLED_REASONS: &[ActionDisabledReason] = &[
    ActionDisabledReason::StaleDocument,
    ActionDisabledReason::WorkspaceRootBlocked,
    ActionDisabledReason::FixSiteUnavailable,
    ActionDisabledReason::ExactReplacementUnavailable,
    ActionDisabledReason::AmbiguousFixSite,
    ActionDisabledReason::OutsideAllowedEditSurface,
    ActionDisabledReason::ConfigurationInvalid,
];

/// Fail-closed emit guard: a disabled action may only carry a reason with a
/// real producer. A reserved reason stays unemittable until its producer
/// lands; the redundant reserved check pins the disjointness invariant at
/// the emit site, not just in tests.
pub(super) fn disabled_reason_emittable(reason: ActionDisabledReason) -> bool {
    EMITTED_DISABLED_REASONS.contains(&reason) && !RESERVED_DISABLED_REASONS.contains(&reason)
}

/// Bounded action classes mirroring the advertised kind hierarchy
/// (`quickfix.ripr.*` / `source.ripr.refresh`). `verify` stays a reserved
/// class for the future `quickfix.ripr.verify` emitter; the kind itself is
/// not advertised until that emitter lands (#7773), so this arm is
/// currently unreachable from emitted actions and remains only so a future
/// producer classifies correctly from day one.
pub(super) fn action_class_for_kind(kind: &str) -> &'static str {
    match kind {
        "quickfix.ripr.navigate" => "navigate",
        "source.ripr.refresh" => "refresh",
        "quickfix.ripr.verify" => "verify",
        _ => "inspect",
    }
}

/// Producer-owned addressed identities copied into `CodeAction.data` and
/// used, first-present, as the `action_id` fingerprint subject. Title text,
/// diagnostic messages, snapshot handles, client capability, and disabled
/// reasons never appear here.
const ADDRESSED_IDENTITY_KEYS: [&str; 4] = ["canonical_gap_id", "gap_id", "seam_id", "finding_id"];

/// One fingerprint formula for build and parse (#1932). Snapshot
/// `input_identity` is instance freshness on the payload, not this id.
fn fingerprint_action_id(
    action_class: &str,
    canonical_identity: &str,
    command_id: &str,
    action_name: &str,
) -> String {
    crate::config::config_fingerprint(&format!(
        "{action_class}|{canonical_identity}|{command_id}|{action_name}"
    ))
}

fn first_addressed_identity(data: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ADDRESSED_IDENTITY_KEYS {
        if let Some(value) = optional_payload_string(data, key) {
            return Some(value);
        }
    }
    None
}

/// Inputs for one action's `data` payload. Identity fields come from the
/// addressed diagnostic's producer-owned `data` block and diagnostic code;
/// nothing is re-derived from title text.
pub(super) struct ActionDataInputs<'a> {
    /// The action's `CodeActionKind` string (e.g. `quickfix.ripr.inspect`).
    pub(super) action_kind: &'a str,
    /// The action's stable snake_case machine name (e.g.
    /// `copy_gap_repair_packet`) — never title text. Several constructors
    /// share a command id and kind, so the name is what keeps their
    /// `action_id` fingerprints distinct on one diagnostic.
    pub(super) action_name: &'a str,
    /// The command the action executes (or would execute, when disabled).
    pub(super) command_id: &'a str,
    /// The capability the client must have for the action to run: the
    /// client-command id, or `"server"` for server-executed commands.
    pub(super) required_client_capability: &'a str,
    /// The diagnostic the action addresses, when it addresses one.
    pub(super) diagnostic: Option<&'a Diagnostic>,
    /// The snapshot's `stable_id()` input identity, when a snapshot exists.
    pub(super) input_identity: Option<String>,
    /// The refresh snapshot identity for seam actions, when one exists.
    pub(super) evidence_identity: Option<Value>,
    /// The disabled reason, only when the action is disabled.
    pub(super) disabled_reason: Option<ActionDisabledReason>,
}

/// Builds the bounded, versioned `CodeAction.data` payload (#1892). The
/// `action_id` fingerprints the action class, the canonical addressed
/// identity, the command id, and the action's stable machine name — never
/// title text — so it is stable across calls and distinct across actions,
/// including the constructors that share one command id on one diagnostic.
pub(super) fn action_data(inputs: &ActionDataInputs<'_>) -> Value {
    let action_class = action_class_for_kind(inputs.action_kind);
    let canonical_identity = canonical_identity(inputs.diagnostic).unwrap_or_default();
    let action_id = fingerprint_action_id(
        action_class,
        &canonical_identity,
        inputs.command_id,
        inputs.action_name,
    );
    let mut payload = serde_json::Map::new();
    payload.insert(
        "schema_version".to_string(),
        Value::String(RIPR_CODE_ACTION_DATA_SCHEMA_VERSION.to_string()),
    );
    payload.insert("action_id".to_string(), Value::String(action_id));
    payload.insert(
        "action_class".to_string(),
        Value::String(action_class.to_string()),
    );
    payload.insert(
        "action_kind".to_string(),
        Value::String(inputs.action_kind.to_string()),
    );
    payload.insert(
        "action_name".to_string(),
        Value::String(inputs.action_name.to_string()),
    );
    if let Some(diagnostic) = inputs.diagnostic {
        if let Some(code) = diagnostic_code_id(diagnostic) {
            payload.insert("diagnostic_id".to_string(), Value::String(code));
        }
        if let Some(data) = diagnostic.data.as_ref().and_then(Value::as_object) {
            for key in ADDRESSED_IDENTITY_KEYS {
                if let Some(value) = optional_payload_string(data, key) {
                    payload.insert(key.to_string(), Value::String(value));
                }
            }
        }
    }
    if let Some(identity) = &inputs.input_identity {
        payload.insert(
            "input_identity".to_string(),
            Value::String(identity.clone()),
        );
    }
    if let Some(identity) = &inputs.evidence_identity {
        payload.insert("evidence_identity".to_string(), identity.clone());
    }
    payload.insert(
        "required_client_capability".to_string(),
        Value::String(inputs.required_client_capability.to_string()),
    );
    if let Some(reason) = inputs.disabled_reason {
        payload.insert(
            "disabled_reason".to_string(),
            Value::String(reason.as_str().to_string()),
        );
    }
    Value::Object(payload)
}

/// The canonical addressed identity for the `action_id` fingerprint: the
/// first producer-owned identity present on the diagnostic.
fn canonical_identity(diagnostic: Option<&Diagnostic>) -> Option<String> {
    first_addressed_identity(diagnostic?.data.as_ref()?.as_object()?)
}

/// The diagnostic's producer-owned code (e.g. `ripr-gap-...`), when set.
fn diagnostic_code_id(diagnostic: &Diagnostic) -> Option<String> {
    match diagnostic.code.as_ref()? {
        NumberOrString::String(code) => {
            let code = code.trim();
            if code.is_empty() {
                None
            } else {
                Some(code.to_string())
            }
        }
        NumberOrString::Number(code) => Some(code.to_string()),
    }
}

/// Typed, validated view of one action's `data` payload for
/// `codeAction/resolve` revalidation (#1751, RIPR-SPEC-0129). The payload is
/// build-only for `textDocument/codeAction`; resolve is its first consumer.
pub(super) struct ParsedActionData {
    /// The bounded action class (`inspect` / `navigate` / `refresh` /
    /// `verify`), consistent with the payload's `action_kind`.
    pub(super) action_class: String,
    /// The action's stable snake_case machine name.
    pub(super) action_name: String,
    /// Addressed identities, first-present precedence mirroring
    /// `canonical_identity`.
    pub(super) canonical_gap_id: Option<String>,
    /// See `canonical_gap_id`.
    pub(super) gap_id: Option<String>,
    /// See `canonical_gap_id`.
    pub(super) seam_id: Option<String>,
    /// See `canonical_gap_id`.
    pub(super) finding_id: Option<String>,
    /// The snapshot `stable_id()` input identity the action was built
    /// against, when the payload carries one.
    pub(super) input_identity: Option<String>,
    /// The refresh snapshot identity the seam action was built against.
    pub(super) evidence_identity: Option<Value>,
    /// The capability the client must hold for the action's command: the
    /// client-command id, or `"server"` for server-executed commands.
    pub(super) required_client_capability: String,
}

impl ParsedActionData {
    /// The first producer-owned addressed identity, in the same precedence
    /// `canonical_identity` uses for the build-side fingerprint.
    pub(super) fn canonical_identity(&self) -> Option<&str> {
        self.canonical_gap_id
            .as_deref()
            .or(self.gap_id.as_deref())
            .or(self.seam_id.as_deref())
            .or(self.finding_id.as_deref())
    }

    /// Whether the action addresses a gap record (gap identity present).
    pub(super) fn addresses_gap(&self) -> bool {
        self.canonical_gap_id.is_some() || self.gap_id.is_some()
    }

    /// Whether the action addresses any snapshot-bound artifact. An action
    /// that addresses nothing (Refresh Analysis) carries no freshness state
    /// and stays enabled — it is the recovery path out of staleness.
    pub(super) fn addresses_artifact(&self) -> bool {
        self.canonical_identity().is_some()
    }
}

/// Parse and validate one action's `data` payload for `codeAction/resolve`
/// (#1751). Fail-closed: a non-object payload, a missing or foreign
/// `schema_version`, a malformed or missing required field, an
/// `action_class`/`action_kind` disagreement, or an `action_id` that does
/// not recompute from the payload's own action class, canonical addressed
/// identity, command id, and action name is a rejection — resolve never
/// best-effort reads a payload it cannot validate. `command_id` is the id
/// the payload was fingerprinted with (the attached command, or the
/// recovered capability for a stripped client command).
pub(super) fn parse_validated_action_data(
    data: &Value,
    command_id: &str,
) -> Result<ParsedActionData, String> {
    let object = data
        .as_object()
        .ok_or_else(|| "code action data payload must be an object; refresh diagnostics (save the file) so ripr offers a fresh action".to_string())?;
    let schema_version = required_payload_string(object, "schema_version")?;
    if schema_version != RIPR_CODE_ACTION_DATA_SCHEMA_VERSION {
        return Err(format!(
            "unsupported code action data schema version `{schema_version}`; update the editor extension and ripr to matching versions"
        ));
    }
    let action_id = required_payload_string(object, "action_id")?;
    let action_class = required_payload_string(object, "action_class")?;
    let action_kind = required_payload_string(object, "action_kind")?;
    if !ADVERTISED_CODE_ACTION_KINDS.contains(&action_kind.as_str()) {
        return Err(
            "code action data has an unsupported action_kind; ask the client to request code actions again"
                .to_string(),
        );
    }
    if action_class_for_kind(&action_kind) != action_class {
        return Err(format!(
            "code action data action_class `{action_class}` disagrees with action_kind `{action_kind}`"
        ));
    }
    let action_name = required_payload_string(object, "action_name")?;
    let required_client_capability = required_payload_string(object, "required_client_capability")?;
    let parsed = ParsedActionData {
        action_class,
        action_name,
        canonical_gap_id: optional_payload_string(object, "canonical_gap_id"),
        gap_id: optional_payload_string(object, "gap_id"),
        seam_id: optional_payload_string(object, "seam_id"),
        finding_id: optional_payload_string(object, "finding_id"),
        input_identity: optional_payload_string(object, "input_identity"),
        evidence_identity: object
            .get("evidence_identity")
            .filter(|value| !value.is_null())
            .cloned(),
        required_client_capability,
    };
    let canonical_identity = parsed.canonical_identity().unwrap_or_default();
    let recomputed = fingerprint_action_id(
        &parsed.action_class,
        canonical_identity,
        command_id,
        &parsed.action_name,
    );
    if recomputed != action_id {
        return Err(
            "code action data action_id does not recompute from its payload identity; send the action data exactly as ripr returned it, or refresh diagnostics (save the file) so ripr offers a fresh action".to_string(),
        );
    }
    Ok(parsed)
}

/// A required non-empty string field of the versioned payload (#1751).
fn required_payload_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<String, String> {
    optional_payload_string(object, key)
        .ok_or_else(|| format!("code action data payload is missing `{key}`; refresh diagnostics (save the file) so ripr offers a fresh action"))
}

/// An optional string field of the versioned payload (#1751): absent or
/// empty maps to `None`, mirroring the build-side non-empty filter.
fn optional_payload_string(object: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests;
