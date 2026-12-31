use super::action_contract::{
    ActionDataInputs, ActionDisabledReason, CROSS_LANGUAGE_LIMITATION_REASON, ParsedActionData,
    action_data, disabled_reason_emittable, parse_validated_action_data,
};
use super::client_features::ClientFeatureProfile;
use super::component_outcome::{AnalysisComponent, ComponentState};
use super::fix_instruction_authority;
use super::gap_artifacts::{
    ValidatedGapArtifact, bind_portable_command, editor_command_is_safe, workspace_path_is_safe,
};
use super::state::{AnalysisAttemptState, AnalysisHealth, AnalysisSnapshot};
use super::uri::file_uri_for_path;
use super::{
    COLLECT_CONTEXT_COMMAND, COLLECT_EVIDENCE_CONTEXT_COMMAND, COLLECT_RECEIPT_STATUS_COMMAND,
    COLLECT_REPAIR_PACKET_COMMAND, COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND, COPY_AFTER_SNAPSHOT_COMMAND, COPY_AGENT_BRIEF_COMMAND,
    COPY_AGENT_PACKET_COMMAND, COPY_AGENT_RECEIPT_COMMAND, COPY_AGENT_REPAIR_COMMAND,
    COPY_AGENT_VERIFY_COMMAND, COPY_BEFORE_SNAPSHOT_COMMAND, COPY_CONTEXT_COMMAND,
    COPY_SUGGESTED_ASSERTION_COMMAND, COPY_TARGETED_TEST_BRIEF_COMMAND, OPEN_RELATED_TEST_COMMAND,
    REFRESH_COMMAND, SHOW_RELATED_TEST_COMMAND,
};
use crate::agent::loop_commands;
use crate::analysis::ClassifiedSeam;
use crate::analysis::repair_route::{
    cross_language_test_target_unresolved, repair_packet_eligibility,
};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, RelationConfidence, RelationReason};
use crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY;
use crate::domain::{EvidenceState, OracleStrength};
use crate::lsp::gap_artifacts::command_specs_for_projection;
use crate::output::agent_seam_packets::{
    suggested_assertion_for_classified_seam, targeted_test_brief_for_classified_seam,
};
use crate::output::evidence_record::{
    CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY, repair_start_command_for,
};
use crate::output::human::plain_stop_condition;
use crate::output::placeholder_assertion::fill_in_note_line;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower_lsp_server::ls_types::{
    CodeAction, CodeActionDisabled, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    CodeActionResponse, Command, Diagnostic, LSPAny,
};

pub(super) fn code_action_response(
    params: &CodeActionParams,
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> CodeActionResponse {
    let mut actions = Vec::new();
    if let Some(context) = seam_action_context(params, snapshot) {
        push_seam_actions(&mut actions, params, context, client_features);
    }
    if let Some(context) = gap_action_context(params, snapshot) {
        push_gap_actions(&mut actions, params, context, client_features);
    } else if client_features.code_action_disabled
        && let Some((diagnostic, current)) = stale_gap_diagnostic(params, snapshot)
        && let Some(action) = disabled_action(
            INSPECT_GAP_PACKET_TITLE,
            "quickfix.ripr.inspect",
            "copy_gap_repair_packet",
            COPY_CONTEXT_COMMAND,
            diagnostic,
            Some(current),
            ActionDisabledReason::StaleSnapshot,
        )
    {
        // #1892: the gap diagnostic is stale against the current snapshot —
        // a disabled-capable client sees the packet action inert instead of
        // absent; other clients keep the legacy omission.
        actions.push(action);
    }
    // #18817: one Inspect action per finding in the request. A changed
    // comparison in a `return` is a `predicate` and a `return_value` finding
    // on one line, and the editor sends both diagnostics; answering only the
    // first left the other finding's context unreachable from Quick Fix.
    let finding_diagnostics = inspectable_finding_diagnostics(&params.context.diagnostics);
    let several_findings = finding_diagnostics.len() > 1;
    for diagnostic in &finding_diagnostics {
        let title = if several_findings {
            format!(
                "{INSPECT_FINDING_CONTEXT_TITLE} ({})",
                finding_action_label(diagnostic)
            )
        } else {
            INSPECT_FINDING_CONTEXT_TITLE.to_string()
        };
        actions.push(copy_context_action(
            &title,
            INSPECT_FINDING_CONTEXT_COMMAND_TITLE,
            "copy_finding_context",
            copy_context_target(params, diagnostic),
            diagnostic,
            snapshot,
        ));
        // RIPR-SPEC-0088: read the packet from the published diagnostic of
        // the current snapshot, never from the diagnostic the client echoed.
        if let Some(current) = snapshot
            && let Some(published) = current_finding_diagnostic(params, current, diagnostic)
            && let Some(data) = published.data.as_ref()
            && let Some(target) =
                typescript_repair_packet_target(params, current.root.as_path(), published, data)
        {
            let title = if several_findings {
                format!(
                    "{COPY_TYPESCRIPT_REPAIR_PACKET_TITLE} ({})",
                    finding_action_label(diagnostic)
                )
            } else {
                COPY_TYPESCRIPT_REPAIR_PACKET_TITLE.to_string()
            };
            actions.push(copy_context_action(
                &title,
                COPY_TYPESCRIPT_REPAIR_PACKET_TITLE,
                "copy_typescript_repair_packet",
                target,
                diagnostic,
                snapshot,
            ));
        }
        // #21064: the same instructions for a Python finding `ripr check`
        // offers a repair start for, also read from the published diagnostic.
        if let Some(current) = snapshot
            && let Some(published) = current_finding_diagnostic(params, current, diagnostic)
            && let Some(data) = published.data.as_ref()
            && let Some(target) =
                python_repair_instructions_target(params, current.root.as_path(), published, data)
        {
            let title = if several_findings {
                format!(
                    "{COPY_PYTHON_REPAIR_INSTRUCTIONS_TITLE} ({})",
                    finding_action_label(diagnostic)
                )
            } else {
                COPY_PYTHON_REPAIR_INSTRUCTIONS_TITLE.to_string()
            };
            actions.push(copy_context_action(
                &title,
                COPY_PYTHON_REPAIR_INSTRUCTIONS_TITLE,
                "copy_python_repair_instructions",
                target,
                diagnostic,
                snapshot,
            ));
        }
    }
    if let Some(diagnostic) = finding_diagnostics.first() {
        // #13636: with no spot inventory (deferred by a quick save, or not
        // built in this configuration) the finding has no seam-bound start.
        // A disabled-capable client sees the start inert with the blocker
        // and next step named; other clients keep the legacy omission. A
        // gap record in the same request carries its own repair-packet
        // actions, so no inert finding start is added beside them.
        if client_features.code_action_disabled
            && !params.context.diagnostics.iter().any(is_gap_diagnostic)
            && let Some(action) = finding_start_blocked_action(diagnostic, snapshot)
        {
            actions.push(action);
        }
    }
    actions.push(CodeActionOrCommand::CodeAction(CodeAction {
        title: REFRESH_ANALYSIS_TITLE.to_string(),
        kind: Some(CodeActionKind::new("source.ripr.refresh")),
        command: Some(Command {
            title: REFRESH_ANALYSIS_TITLE.to_string(),
            command: REFRESH_COMMAND.to_string(),
            arguments: Some(Vec::new()),
        }),
        data: Some(action_data_payload(
            "source.ripr.refresh",
            "refresh_analysis",
            REFRESH_COMMAND,
            None,
            snapshot,
        )),
        ..CodeAction::default()
    }));
    // `CodeActionContext.only` filter (#1750, RIPR-SPEC-0129): LSP 3.17
    // hierarchical kind semantics — an action survives when a requested
    // kind equals or dot-segment-prefixes the action's kind. Absent `only`
    // leaves the response unfiltered; a kind-less action fails closed.
    if let Some(only) = &params.context.only {
        actions.retain(|action| kind_matches_only(action, only));
    }
    // Client-command policy (#1776 omit, #1892 disabled form,
    // RIPR-SPEC-0129): an action whose command executes client-side
    // (clipboard copies, related-test navigation) requires the negotiated
    // profile to have advertised that command. A client without
    // `CodeAction.disabled` support keeps the fail-closed omission; a
    // disabled-capable client instead receives the action inert — command
    // and edit stripped (a disabled action that still executes is the
    // cardinal-sin flip), kind retained for the `only` filter, and the
    // machine reason named in the data payload. Server-executed commands
    // run inside the server and stay unconditional.
    if client_features.code_action_disabled {
        for action in &mut actions {
            disable_missing_client_command_action(action, client_features);
        }
    } else {
        actions.retain(|action| command_allowed_for_client(action, client_features));
    }
    actions
}

/// LSP 3.17 `CodeActionContext.only` matching (#1750, RIPR-SPEC-0129): an
/// action survives when any requested kind equals the action's kind or is a
/// dot-segment prefix of it (`quickfix` matches `quickfix.ripr.inspect` and
/// `quickfix.ripr.navigate`; `source` matches only `source.ripr.refresh`;
/// `quickfix.ripr.navigate` matches only that subtree). An action with no
/// kind fails closed when `only` is present.
fn kind_matches_only(action: &CodeActionOrCommand, only: &[CodeActionKind]) -> bool {
    let kind = match action {
        CodeActionOrCommand::CodeAction(action) => action.kind.as_ref(),
        CodeActionOrCommand::Command(_) => None,
    };
    let Some(kind) = kind else {
        return false;
    };
    only.iter().any(|requested| {
        kind.as_str() == requested.as_str()
            || kind
                .as_str()
                .strip_prefix(requested.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Server-executed commands: the `executeCommandProvider` set from
/// `lsp/capabilities.rs`. They run inside the server through
/// `workspace/executeCommand`, so every client can run them regardless of
/// the negotiated `riprEditor` advertisement (#1776).
pub(super) const SERVER_EXECUTED_COMMANDS: [&str; 8] = [
    REFRESH_COMMAND,
    COLLECT_CONTEXT_COMMAND,
    COLLECT_EVIDENCE_CONTEXT_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND,
    COLLECT_REPAIR_PACKET_COMMAND,
    COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_RECEIPT_STATUS_COMMAND,
    SHOW_RELATED_TEST_COMMAND,
];

/// A code action survives the client-command filter when its command
/// executes inside the server, or when the negotiated profile advertised
/// the client-executed command (#1776, RIPR-SPEC-0129). An action with no
/// command executes nothing client-side and always survives; an unknown
/// client command fails closed to unsupported.
fn command_allowed_for_client(
    action: &CodeActionOrCommand,
    client_features: &ClientFeatureProfile,
) -> bool {
    let command = match action {
        CodeActionOrCommand::CodeAction(action) => action.command.as_ref(),
        CodeActionOrCommand::Command(command) => Some(command),
    };
    match command {
        None => true,
        Some(command) => command_permitted(&command.command, client_features),
    }
}

/// The shared client-command permission predicate (#1776, #1892): a command
/// is permitted when it executes inside the server or when the negotiated
/// profile advertised it. Both the omit filter and the disabled-form policy
/// delegate here so the two paths can never drift apart.
fn command_permitted(command: &str, client_features: &ClientFeatureProfile) -> bool {
    SERVER_EXECUTED_COMMANDS.contains(&command) || client_features.supports_client_command(command)
}

/// Whether the negotiated client is offered an executable "Inspect finding"
/// quick fix (#13440). It is the same `command_permitted` decision that
/// gates `copy_context_action` in `code_action_response`, so hover guidance
/// can never promise the action to a client the gate would strip or disable.
pub(super) fn inspect_finding_quick_fix_offered(client_features: &ClientFeatureProfile) -> bool {
    command_permitted(COPY_CONTEXT_COMMAND, client_features)
}

/// The capability the client must hold for a command (#1892): a
/// server-executed command runs inside the server (`"server"`); any other
/// command requires the client-command advertisement itself (#1776).
fn required_client_capability(command_id: &str) -> &str {
    if SERVER_EXECUTED_COMMANDS.contains(&command_id) {
        "server"
    } else {
        command_id
    }
}

/// The versioned `CodeAction.data` payload for an enabled action (#1892).
/// `action_name` is the action's stable snake_case machine identity — never
/// title text — and keeps the `action_id` distinct across constructors that
/// share one command id on one diagnostic.
fn action_data_payload(
    action_kind: &str,
    action_name: &'static str,
    command_id: &str,
    diagnostic: Option<&Diagnostic>,
    snapshot: Option<&AnalysisSnapshot>,
) -> LSPAny {
    action_data(&ActionDataInputs {
        action_kind,
        action_name,
        command_id,
        required_client_capability: required_client_capability(command_id),
        diagnostic,
        input_identity: snapshot.and_then(AnalysisSnapshot::input_identity_id),
        evidence_identity: snapshot.map(AnalysisSnapshot::evidence_identity),
        disabled_reason: None,
    })
}

/// Disabled form of the client-command filter (#1892, RIPR-SPEC-0129): an
/// action whose client-executed command was not advertised stays visible
/// but inert. The command/edit strip is mandatory — a disabled action that
/// still executes is the cardinal-sin flip — and `is_preferred` is never
/// true on a disabled action. Actions without a command (including actions
/// disabled at their suppression site) execute nothing and are left alone.
fn disable_missing_client_command_action(
    action: &mut CodeActionOrCommand,
    client_features: &ClientFeatureProfile,
) {
    let CodeActionOrCommand::CodeAction(action) = action else {
        return;
    };
    let Some(command) = action.command.as_ref() else {
        return;
    };
    if command_permitted(&command.command, client_features) {
        return;
    }
    disable_action_in_place(action, ActionDisabledReason::ClientCapabilityMissing);
}

/// Puts an already-emitted action into the inert disabled form with
/// `reason` (#1892, #1751): command and edit stripped (a disabled action
/// that still executes is the cardinal-sin flip), `is_preferred` cleared,
/// kind retained for the `CodeActionContext.only` filter, and the machine
/// reason named in the data payload. Call-site reasons are statically
/// emittable; if the fail-closed emit guard ever rejects one, the action is
/// still stripped so it can never stay executable.
fn disable_action_in_place(action: &mut CodeAction, reason: ActionDisabledReason) {
    action.command = None;
    action.edit = None;
    action.is_preferred = None;
    if !disabled_reason_emittable(reason) {
        return;
    }
    action.disabled = Some(CodeActionDisabled {
        reason: reason.human_reason().to_string(),
    });
    if let Some(object) = action.data.as_mut().and_then(Value::as_object_mut) {
        object.insert(
            "disabled_reason".to_string(),
            Value::String(reason.as_str().to_string()),
        );
    }
}

/// Presentation for the backend's blocked-health/retained-snapshot case.
/// Reuse the existing constructors and inert conversion; leave refresh
/// active, preserve existing stale-snapshot and route/static refusals, and
/// update other disabled actions with the current health guidance.
pub(super) fn disable_retained_analysis_actions(
    actions: &mut CodeActionResponse,
    health: &AnalysisHealth,
) {
    for action in actions {
        let CodeActionOrCommand::CodeAction(action) = action else {
            continue;
        };
        let refusal = action
            .data
            .as_ref()
            .and_then(|data| data.get("disabled_reason"))
            .and_then(Value::as_str);
        if action
            .diagnostics
            .as_ref()
            .is_none_or(|diagnostics| diagnostics.is_empty())
            || matches!(
                refusal,
                Some(
                    "stale_snapshot"
                        | "verification_route_unavailable"
                        | "receipt_route_unavailable"
                        | "preview_or_static_limitation"
                        | "repair_route_not_ready"
                        | "uncommitted_production_change"
                )
            )
        {
            continue;
        }
        disable_action_in_place(action, ActionDisabledReason::AnalysisNotCurrent);
        if let Some(disabled) = &mut action.disabled {
            disabled.reason = match health.state {
                AnalysisAttemptState::Queued | AnalysisAttemptState::Running => format!(
                    "Analysis is {}; wait for saved-workspace analysis to complete before using this action",
                    health.state.as_str()
                ),
                AnalysisAttemptState::Succeeded => {
                    "Retained analysis is stale; refresh analysis before using this action"
                        .to_string()
                }
                _ => format!(
                    "The latest analysis attempt is {}; resolve any reported failure and refresh analysis before using this action",
                    health.state.as_str()
                ),
            };
        }
    }
}

/// `codeAction/resolve` revalidation (#1751, RIPR-SPEC-0129).
/// `textDocument/codeAction` already emits fully-resolved actions, so
/// resolve never strips or lazily attaches commands: it revalidates the
/// action against the current snapshot and the negotiated client profile
/// before the client executes it. A payload that is missing,
/// foreign-versioned, malformed, or fingerprint-inconsistent is a
/// fail-closed rejection (the `Err` message maps to `InvalidParams`,
/// mirroring the unsupported-command rejection at the backend). A
/// well-formed action whose snapshot, addressed artifact, or required
/// capability has lapsed returns in the inert disabled form naming the
/// emittable reason.
pub(super) fn resolve_action(
    mut action: CodeAction,
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> Result<CodeAction, String> {
    let data = action
        .data
        .clone()
        .ok_or_else(|| "code action is missing its ripr data payload; ask the client to request code actions again, and send each action back unchanged".to_string())?;
    let command_id = resolve_command_id(&action, &data)?;
    let parsed = parse_validated_action_data(&data, &command_id)?;
    if parsed.addresses_artifact() {
        // Same health/root gate as `code_action`: without a current snapshot
        // the addressed evidence cannot be confirmed.
        let Some(snapshot) = snapshot else {
            disable_action_in_place(&mut action, ActionDisabledReason::StaleSnapshot);
            return Ok(action);
        };
        if let Some(payload_identity) = parsed.input_identity.as_deref()
            && Some(payload_identity) != snapshot.input_identity_id().as_deref()
        {
            disable_action_in_place(&mut action, ActionDisabledReason::StaleSnapshot);
            return Ok(action);
        }
        if parsed.seam_id.is_some()
            && snapshot.refresh.snapshot_id.is_some()
            && !AnalysisSnapshot::evidence_identities_match(
                parsed.evidence_identity.as_ref(),
                Some(&snapshot.evidence_identity()),
            )
        {
            // A cached action can outlive an otherwise identical full refresh.
            // The command target already carries this identity; keep resolve
            // fail-closed too so an old enabled action cannot execute.
            disable_action_in_place(&mut action, ActionDisabledReason::StaleSnapshot);
            return Ok(action);
        }
        if !addressed_artifact_still_present(&parsed, &data, snapshot) {
            disable_action_in_place(&mut action, ActionDisabledReason::StaleSnapshot);
            return Ok(action);
        }
    }
    if let Some(command) = action.command.as_ref() {
        // The payload's declared capability must agree with the attached
        // command — a mismatch is payload tampering, not a negotiation
        // difference.
        if parsed.required_client_capability != required_client_capability(&command.command) {
            return Err(
                "code action data required_client_capability disagrees with its command"
                    .to_string(),
            );
        }
        if !command_permitted(&command.command, client_features) {
            disable_action_in_place(&mut action, ActionDisabledReason::ClientCapabilityMissing);
            return Ok(action);
        }
        // Revalidation passed: the action resolves in its enabled form.
        // An enabled repair start is not re-checked against the dirty
        // premise here (#13636): resolve is not advertised, the action only
        // copies the command, and the before phase it names still refuses.
        action.disabled = None;
    }
    // An action that arrives without a command (already inert when emitted)
    // is returned as-is after revalidation: the constructors need the
    // original request context, so the command is not rebuilt here.
    Ok(action)
}

/// The command id the payload's `action_id` was fingerprinted with (#1751):
/// the attached command when present, otherwise — for an action the
/// omit-vs-disabled policy stripped — the payload's required capability,
/// which for a client-executed command is the command id itself. A stripped
/// server-executed command cannot be recovered and fails closed.
fn resolve_command_id(action: &CodeAction, data: &Value) -> Result<String, String> {
    if let Some(command) = action.command.as_ref() {
        return Ok(command.command.clone());
    }
    match data
        .get("required_client_capability")
        .and_then(Value::as_str)
    {
        Some(capability) if capability != "server" && !capability.trim().is_empty() => {
            Ok(capability.to_string())
        }
        _ => Err("code action carries no command and its payload cannot recover one; ask the client to request code actions again, and send each action back unchanged".to_string()),
    }
}

/// The addressed-artifact freshness re-verification (#1751): the snapshot
/// must still carry the artifact the action addresses — the validated gap
/// artifact for a gap action (same predicate as the `code_action` emit
/// site), the classified seam for a seam action, the finding for a finding
/// action. The payload carries the addressed identities under the same keys
/// the diagnostic data uses, so the shared matcher consumes it directly.
fn addressed_artifact_still_present(
    parsed: &ParsedActionData,
    data: &Value,
    snapshot: &AnalysisSnapshot,
) -> bool {
    if parsed.addresses_gap() {
        return snapshot.gap_artifacts.iter().any(|artifact| {
            artifact.is_safe_projection_input()
                && artifact.is_actionable_gap()
                && artifact_matches_gap_diagnostic(artifact, data)
        });
    }
    if let Some(seam_id) = parsed.seam_id.as_deref() {
        return snapshot.classified_seam_by_id(seam_id).is_some();
    }
    if let Some(finding_id) = parsed.finding_id.as_deref() {
        return snapshot.finding_by_id(finding_id).is_some();
    }
    false
}

/// Builds an inert, diagnostic-addressing action for a suppression site
/// (#1892): the kind is retained (the `CodeActionContext.only` filter
/// fail-closes on kind-less actions), no command or edit is attached, and
/// the machine reason sits in the versioned data payload. Returns `None` —
/// the caller keeps the legacy omission — when the reason has no real
/// producer yet (fail-closed emit guard).
fn disabled_action(
    title: &str,
    action_kind: &'static str,
    action_name: &'static str,
    command_id: &str,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
    reason: ActionDisabledReason,
) -> Option<CodeActionOrCommand> {
    if !disabled_reason_emittable(reason) {
        return None;
    }
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_string(),
        kind: Some(CodeActionKind::new(action_kind)),
        diagnostics: Some(vec![diagnostic.clone()]),
        disabled: Some(CodeActionDisabled {
            reason: reason.human_reason().to_string(),
        }),
        data: Some(action_data(&ActionDataInputs {
            action_kind,
            action_name,
            command_id,
            required_client_capability: required_client_capability(command_id),
            diagnostic: Some(diagnostic),
            input_identity: snapshot.and_then(AnalysisSnapshot::input_identity_id),
            evidence_identity: snapshot.map(AnalysisSnapshot::evidence_identity),
            disabled_reason: Some(reason),
        })),
        ..CodeAction::default()
    }))
}

/// The cross-language form of [`disabled_action`]: same machine reason
/// (`preview_or_static_limitation`), but the human text names the language
/// boundary. Only the sites that matched the producer-owned cross-language
/// target limitation call this (#13797).
fn cross_language_disabled_action(
    title: &str,
    action_kind: &'static str,
    action_name: &'static str,
    command_id: &str,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> Option<CodeActionOrCommand> {
    let mut action = disabled_action(
        title,
        action_kind,
        action_name,
        command_id,
        diagnostic,
        snapshot,
        ActionDisabledReason::PreviewOrStaticLimitation,
    )?;
    if let CodeActionOrCommand::CodeAction(code_action) = &mut action
        && let Some(disabled) = code_action.disabled.as_mut()
    {
        disabled.reason = CROSS_LANGUAGE_LIMITATION_REASON.to_string();
    }
    Some(action)
}

/// What the editor may show for a seam repair start (#13636, #16381).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SeamStartStep {
    /// The start's prerequisite checks succeeded.
    Runnable,
    /// The editor could not validate the prerequisites for this start.
    Unreadable,
    /// The start refuses until this commit runs.
    Commit(String),
    /// The start refuses until a dirty file whose name breaks a line is
    /// committed, and no printed commit can name it: offer no start.
    Withheld,
    /// The start refuses until its dirty files are committed, but no path
    /// commit ripr can print records them as the user has them (#16518):
    /// offer neither the commit nor the start, and name the reasons and the
    /// read-only inspect command `ripr check` prints for the same files.
    UnsafeCommit(crate::app::PathCommitUnsafe),
}

/// The [`SeamStartStep`] for a start of `entry` at `snapshot_root`: the
/// shared before-phase checks (`app::repair_attempt::seam_start_refused_files`)
/// name the dirty production premise plus the files the start's exact surface
/// check refuses over (the selected external test file, test files outside the
/// packet's surface, oversized or unreadable files; #16645), and the commit is
/// spelled with the `root_display` the start command binds. An unreadable premise offers
/// no start. The line-break refusal is matched by
/// containment, so context a caller adds to the error keeps it `Withheld`.
pub(super) fn seam_start_step(
    snapshot_root: &Path,
    root_display: &str,
    entry: &ClassifiedSeam,
) -> SeamStartStep {
    match seam_start_dirty_files(snapshot_root, entry) {
        Ok((_, hazards)) if !hazards.is_empty() => {
            SeamStartStep::UnsafeCommit(crate::app::path_commit_unsafe(root_display, &hazards))
        }
        Ok((files, _)) => crate::app::commit_prerequisite_command(root_display, &files)
            .map_or(SeamStartStep::Runnable, SeamStartStep::Commit),
        Err(error) if error.contains(crate::app::repair_attempt::LINE_BREAK_PREMISE) => {
            SeamStartStep::Withheld
        }
        Err(_) => SeamStartStep::Unreadable,
    }
}

/// The dirty premise files and, for those, why a path commit would not
/// record them (#16518, `edit_cage::path_commit_hazards`).
type PremiseObservation = (
    Vec<String>,
    Vec<(String, crate::edit_cage::PathCommitHazard)>,
);

fn seam_start_dirty_files(
    snapshot_root: &Path,
    entry: &ClassifiedSeam,
) -> Result<PremiseObservation, String> {
    #[cfg(test)]
    if let Some(files) = test_premise::overridden() {
        return Ok((files, Vec::new()));
    }
    recent_premise::get_or_probe(snapshot_root, entry)
}

/// A one-second memo of the seam start's refusal checks (#13636), keyed by
/// root and seam (#16645). Editors send a code-action and a hover request
/// together on each cursor move. Only an observation that offers neither a
/// start nor a commit is reused (see [`reusable`]), so a reused answer can
/// only keep a start withheld for up to one second; it never offers one. An
/// error is never memoized.
mod recent_premise {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const TTL: Duration = Duration::from_secs(1);

    type Entry = (PathBuf, String, Instant, super::PremiseObservation);

    static RECENT: Mutex<Option<Entry>> = Mutex::new(None);

    pub(super) fn get_or_probe(
        root: &Path,
        entry: &crate::analysis::ClassifiedSeam,
    ) -> Result<super::PremiseObservation, String> {
        let seam_id = entry.seam.id().as_str();
        if let Ok(guard) = RECENT.lock()
            && let Some((cached_root, cached_seam, at, observed)) = guard.as_ref()
            && cached_root == root
            && cached_seam == seam_id
            && at.elapsed() < TTL
            && reusable(observed)
        {
            return Ok(observed.clone());
        }
        // No held target is excluded: the editor reports none separately,
        // and a dirty inline target refuses the start too (#16408). The
        // start's own surface check is asked too (#16645), so a dirty
        // selected test file names its commit instead of a start that
        // refuses.
        let mut files = crate::app::repair_attempt::seam_start_refused_files(root, None, entry)?;
        // #16499: the premise reads the worktree against HEAD, so an
        // index-only edit to the seam's selected inline target (staged, its
        // worktree copy back at HEAD) names no file there, yet the start
        // refuses it (`require_inline_target_at_head` reads the index too).
        // Ask the same held-target predicate `ripr check` and `ripr pilot`
        // use. Its hazard (`StagedDiffers`) then withholds both the commit
        // and the start: a path commit would record the worktree copy and
        // drop the staged edit.
        if let Some(held) = crate::app::task_first::held_inline_start_file(
            root,
            seam_id,
            std::slice::from_ref(entry),
        ) && !files.contains(&held)
        {
            files.push(held);
        }
        // A held target whose name breaks a line gets the same withheld
        // start as a dirty premise file of that kind (#16381).
        let files = crate::app::repair_attempt::refuse_line_break_paths(files)?;
        // #16518: the hazards are read only when a commit would be printed.
        let hazards = if files.is_empty() {
            Vec::new()
        } else {
            crate::edit_cage::path_commit_hazards(root, &files)
        };
        let observed = (files, hazards);
        if let Ok(mut guard) = RECENT.lock() {
            *guard = Some((
                root.to_path_buf(),
                seam_id.to_string(),
                Instant::now(),
                observed.clone(),
            ));
        }
        Ok(observed)
    }

    /// Whether a memoized observation may be shown again without a fresh
    /// probe. Only an observation that offers neither a commit nor a start
    /// (dirty files that no path commit records as they are) is reused:
    ///
    /// - one that prints a path commit is never reused (#16518 review),
    ///   because the same file can be staged apart inside the window and the
    ///   cached commit would then replace that staged work;
    /// - a clean one is never reused (#16645 review), because a tracked
    ///   test file can change inside the window and the cached start would
    ///   then be refused by the start's own surface check.
    pub(super) fn reusable(observed: &super::PremiseObservation) -> bool {
        let (files, hazards) = observed;
        !files.is_empty() && !hazards.is_empty()
    }

    /// Drops the memo so the next request probes git again (tests that
    /// change the repository between requests).
    #[cfg(test)]
    pub(crate) fn forget() {
        if let Ok(mut guard) = RECENT.lock() {
            *guard = None;
        }
    }
}

#[cfg(test)]
pub(crate) use recent_premise::forget as forget_recent_premise;

/// Test-only premise pin (#13636). The checked-in LSP goldens render from
/// fixture roots inside this repository's own checkout, where the live
/// preflight would report the developer's uncommitted edits (as `../..`
/// paths) and drift the golden. Those harnesses pin a clean premise for the
/// current thread; every other test, and production, reads the live
/// preflight.
#[cfg(test)]
#[path = "actions/test_premise_tests.rs"]
pub(super) mod test_premise;

/// The inert "Start repair" action for a gap-class finding that has no
/// seam-bound start because the snapshot carries no spot inventory (#13636).
/// The cited finding must be a candidate-current actionable Rust gap with no
/// static limit: an exposed or base-side finding has no start to explain, and
/// a preview, non-Rust or static-limited finding gets no spot start in any
/// configuration. The reason names the real blocker:
/// - `seam_inventory_not_enabled` when even a full refresh builds no spots
///   under the snapshot's configuration (the default actionable profile, or
///   spot diagnostics off), naming the setting;
/// - `seam_evidence_deferred` when an interactive refresh deferred the
///   inventory a full refresh would build, naming that refresh.
///
/// `None` for a full snapshot whose configuration builds spots: the seam
/// diagnostics carry their own start.
fn finding_start_blocked_action(
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> Option<CodeActionOrCommand> {
    let snapshot = snapshot?;
    let reason = if !snapshot.seam_inventory_on_full_refresh {
        ActionDisabledReason::SeamInventoryNotEnabled
    } else if snapshot.seams_deferred {
        ActionDisabledReason::SeamEvidenceDeferred
    } else {
        return None;
    };
    let finding_id = diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("finding_id"))
        .and_then(Value::as_str)?;
    snapshot.findings.iter().find(|finding| {
        finding.id == finding_id
            && super::diagnostics::finding_is_withheld_gap(finding)
            && finding.language_status != Some(crate::domain::LanguageStatus::Preview)
            && finding
                .language
                .is_none_or(|language| language == crate::domain::LanguageId::Rust)
            && finding.static_limit_kind.is_none()
    })?;
    disabled_action(
        AGENT_REPAIR_COMMAND_TITLE,
        "quickfix.ripr.inspect",
        "copy_agent_repair_command",
        COPY_AGENT_REPAIR_COMMAND,
        diagnostic,
        Some(snapshot),
        reason,
    )
}

/// The inert "Start repair" action for a seam whose start the dirty-premise
/// preflight refuses (#13636): same title, kind and command identity as the
/// enabled start, no command, and a human reason naming the commit step.
fn uncommitted_start_disabled_action(
    reason: &str,
    diagnostic: &Diagnostic,
    snapshot: &AnalysisSnapshot,
) -> Option<CodeActionOrCommand> {
    let mut action = disabled_action(
        AGENT_REPAIR_COMMAND_TITLE,
        "quickfix.ripr.inspect",
        "copy_agent_repair_command",
        COPY_AGENT_REPAIR_COMMAND,
        diagnostic,
        Some(snapshot),
        ActionDisabledReason::UncommittedProductionChange,
    )?;
    if let CodeActionOrCommand::CodeAction(code_action) = &mut action
        && let Some(disabled) = code_action.disabled.as_mut()
    {
        disabled.reason = reason.to_string();
    }
    Some(action)
}

/// Human text for the inert start when no path commit can be printed
/// (#16518): the start still refuses its uncommitted files, and the shared
/// reasons and read-only inspect command replace the commit.
pub(super) fn unsafe_commit_start_reason(unsafe_commit: &crate::app::PathCommitUnsafe) -> String {
    format!(
        "{} ripr prints no commit: {}. Inspect them with: {}",
        ActionDisabledReason::UncommittedProductionChange.human_reason(),
        unsafe_commit.reasons,
        unsafe_commit.inspect
    )
}

/// Human text for the inert start (#13636), in the `ripr check` route's words.
pub(super) fn uncommitted_start_reason(commit: &str) -> String {
    format!(
        "{} Commit command: {commit}",
        ActionDisabledReason::UncommittedProductionChange.human_reason()
    )
}

/// A gap diagnostic the current snapshot no longer carries (#1892): any
/// action built from it would address superseded evidence, so a
/// disabled-capable client receives an inert action naming `stale_snapshot`
/// instead of silence. Returns the diagnostic and the snapshot only for the
/// staleness case — a missing artifact or missing snapshot stays omit-only.
fn stale_gap_diagnostic<'a>(
    params: &'a CodeActionParams,
    snapshot: Option<&'a AnalysisSnapshot>,
) -> Option<(&'a Diagnostic, &'a AnalysisSnapshot)> {
    let snapshot = snapshot?;
    let diagnostic = params
        .context
        .diagnostics
        .iter()
        .find(|d| is_ripr_diagnostic(d) && is_gap_diagnostic(d))?;
    let data = diagnostic.data.as_ref()?;
    if current_gap_diagnostic_data(params, snapshot, data).is_some() {
        return None;
    }
    Some((diagnostic, snapshot))
}

struct SeamActionContext<'a> {
    diagnostic: &'a Diagnostic,
    seam: &'a ClassifiedSeam,
    snapshot: &'a AnalysisSnapshot,
}

struct GapActionContext<'a> {
    diagnostic: &'a Diagnostic,
    data: &'a Value,
    snapshot: &'a AnalysisSnapshot,
    artifact: &'a ValidatedGapArtifact,
    project_verify: Option<&'a Value>,
}

fn seam_action_context<'a>(
    params: &'a CodeActionParams,
    snapshot: Option<&'a AnalysisSnapshot>,
) -> Option<SeamActionContext<'a>> {
    let snapshot = snapshot?;
    params
        .context
        .diagnostics
        .iter()
        .filter(|d| is_ripr_diagnostic(d) && is_seam_diagnostic(d))
        .find_map(|diagnostic| {
            snapshot
                .classified_seam_for_diagnostic(diagnostic)
                .filter(|_| snapshot_has_current_seam_diagnostic(params, snapshot, diagnostic))
                .map(|seam| SeamActionContext {
                    diagnostic,
                    seam,
                    snapshot,
                })
        })
}

fn snapshot_has_current_seam_diagnostic(
    params: &CodeActionParams,
    snapshot: &AnalysisSnapshot,
    cited: &Diagnostic,
) -> bool {
    let Some(cited_data) = cited.data.as_ref() else {
        return false;
    };
    snapshot
        .diagnostics_for_uri(&params.text_document.uri)
        .is_some_and(|diagnostics| {
            diagnostics.iter().any(|current| {
                is_ripr_diagnostic(current)
                    && is_seam_diagnostic(current)
                    && current.data.as_ref().is_some_and(|current_data| {
                        string_at(current_data, &["seam_id"]) == string_at(cited_data, &["seam_id"])
                            && evidence_identities_match(current_data, cited_data)
                    })
            })
        })
}

/// The published diagnostic of the current snapshot that the client's finding
/// diagnostic cites, or `None` when the finding or its evidence has moved on.
fn current_finding_diagnostic<'a>(
    params: &CodeActionParams,
    snapshot: &'a AnalysisSnapshot,
    cited: &Diagnostic,
) -> Option<&'a Diagnostic> {
    let cited_data = cited.data.as_ref()?;
    let finding_id = string_at(cited_data, &["finding_id"])?;
    snapshot
        .diagnostics_for_uri(&params.text_document.uri)?
        .iter()
        .find(|current| {
            is_ripr_diagnostic(current)
                && current.data.as_ref().is_some_and(|data| {
                    string_at(data, &["finding_id"]) == Some(finding_id)
                        && evidence_identities_match(data, cited_data)
                })
        })
}

fn evidence_identities_match(left: &Value, right: &Value) -> bool {
    AnalysisSnapshot::evidence_identities_match(
        left.get("evidence_identity"),
        right.get("evidence_identity"),
    )
}

fn gap_action_context<'a>(
    params: &'a CodeActionParams,
    snapshot: Option<&'a AnalysisSnapshot>,
) -> Option<GapActionContext<'a>> {
    let snapshot = snapshot?;
    let diagnostic = params
        .context
        .diagnostics
        .iter()
        .find(|d| is_ripr_diagnostic(d) && is_gap_diagnostic(d))?;
    let data = diagnostic.data.as_ref()?;
    let published = current_gap_diagnostic_data(params, snapshot, data)?;
    let artifact = snapshot.gap_artifacts.iter().find(|artifact| {
        artifact.is_safe_projection_input()
            && artifact.is_actionable_gap()
            && artifact_matches_gap_diagnostic(artifact, data)
    })?;
    Some(GapActionContext {
        diagnostic,
        data,
        snapshot,
        artifact,
        project_verify: published.get("project_verify"),
    })
}

fn current_gap_diagnostic_data<'a>(
    params: &CodeActionParams,
    snapshot: &'a AnalysisSnapshot,
    data: &Value,
) -> Option<&'a Value> {
    snapshot
        .diagnostics_for_uri(&params.text_document.uri)?
        .iter()
        .filter(|diagnostic| is_gap_diagnostic(diagnostic))
        .filter_map(|diagnostic| diagnostic.data.as_ref())
        .find(|current| gap_identities_overlap(current, data))
}

fn artifact_matches_gap_diagnostic(artifact: &ValidatedGapArtifact, data: &Value) -> bool {
    let canonical_gap_id = string_at(data, &["canonical_gap_id"]);
    let seam_id = string_at(data, &["seam_id"]);
    let finding_id = string_at(data, &["finding_id"]);
    artifact.identities().iter().any(|identity| {
        canonical_gap_id.is_some_and(|value| identity.canonical_gap_id.as_deref() == Some(value))
            || seam_id.is_some_and(|value| identity.seam_id.as_deref() == Some(value))
            || finding_id.is_some_and(|value| identity.finding_id.as_deref() == Some(value))
    })
}

fn gap_identities_overlap(left: &Value, right: &Value) -> bool {
    for key in ["canonical_gap_id", "gap_id", "seam_id", "finding_id"] {
        if let (Some(left), Some(right)) = (string_at(left, &[key]), string_at(right, &[key]))
            && left == right
        {
            return true;
        }
    }
    false
}

/// A saved-workspace finding may withhold a start the classified seam could
/// otherwise format. This ceiling leaves the packet and card readable and
/// lets code actions, hover, and the standard context packet agree.
pub(super) fn seam_repair_start_command(
    entry: &ClassifiedSeam,
    snapshot: &AnalysisSnapshot,
    root: &str,
) -> Option<String> {
    // Retained diagnostics still support inspection after truncation, but
    // a partial inventory cannot promise a Start. An absent card witness
    // without a recorded inventory limit keeps the ordinary seam route.
    if snapshot.component_outcomes.iter().any(|outcome| {
        outcome.component == AnalysisComponent::SeamInventory
            && outcome.state == ComponentState::Limited
    }) {
        return None;
    }
    if let Some(candidate_seams) = snapshot.repair_card_candidate_seams.as_deref()
        && crate::app::repair_card_handoff::bound_no_path_start_refusal(
            &snapshot.findings,
            entry,
            candidate_seams,
        )
        .is_some()
    {
        return None;
    }
    repair_start_command_for(entry, root)
}

fn push_seam_actions(
    actions: &mut CodeActionResponse,
    params: &CodeActionParams,
    context: SeamActionContext<'_>,
    client_features: &ClientFeatureProfile,
) {
    let suggested_assertion = suggested_assertion_for_classified_seam(context.seam);
    let related_test = best_related_test_for_editor(context.seam);
    actions.push(copy_context_action(
        INSPECT_SEAM_PACKET_TITLE,
        INSPECT_SEAM_PACKET_TITLE,
        "copy_seam_packet",
        copy_seam_packet_target(params, context.diagnostic, context.seam),
        context.diagnostic,
        Some(context.snapshot),
    ));
    if cross_language_test_target_unresolved(context.seam) {
        // #1892: the cross-language limitation suppresses the repair-packet
        // surface; a disabled-capable client still sees the brief action
        // inert with the preview/static limitation named.
        if client_features.code_action_disabled
            && let Some(action) = cross_language_disabled_action(
                TARGETED_TEST_BRIEF_TITLE,
                "quickfix.ripr.inspect",
                "copy_targeted_test_brief",
                COPY_TARGETED_TEST_BRIEF_COMMAND,
                context.diagnostic,
                Some(context.snapshot),
            )
        {
            actions.push(action);
        }
        return;
    }
    let instruction_summary =
        fix_instruction_authority::summary_for_seam_action(context.diagnostic, context.seam);
    let instruction_blocks_repair =
        fix_instruction_authority::blocks_repair_ready_actions(&instruction_summary);
    // The targeted-test brief is the editor's repair-packet surface, so the
    // flip routes through the single producer-owned authority
    // (`repair_packet_eligibility`, RIPR-SPEC-0087 §8) instead of hand-conjoining
    // readiness and cross-language predicates. The remaining guard is content
    // availability (a concrete assertion template or any related test), not a
    // readiness predicate. It reads every related test, proximity-only ones
    // included: #5354 narrows only which test the editor opens.
    if instruction_blocks_repair {
        if client_features.code_action_disabled
            && let Some(reason) = fix_instruction_authority::disabled_reason_for_instruction_state(
                &instruction_summary,
            )
            && let Some(action) = disabled_action(
                TARGETED_TEST_BRIEF_TITLE,
                "quickfix.ripr.inspect",
                "copy_targeted_test_brief",
                COPY_TARGETED_TEST_BRIEF_COMMAND,
                context.diagnostic,
                Some(context.snapshot),
                reason,
            )
        {
            actions.push(action);
        }
    } else if repair_packet_eligibility(context.seam).eligible()
        && (suggested_assertion.is_some() || !context.seam.evidence.related_tests.is_empty())
    {
        actions.push(copy_targeted_test_brief_action(
            context.seam,
            targeted_test_brief_for_classified_seam(context.seam),
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    // The repair start leads the agent loop, but only for a seam `agent
    // repair` would accept (the fail-closed repair-packet flip, RIPR-SPEC-0087
    // §8, plus a test-surface target): any other seam gets no new action
    // rather than a command that would be refused (#3906). The shared
    // builder is the only place the command string and its gate live.
    // #4001/#3999: the loop commands bind the snapshot's selected workspace
    // root, never the language-server process working directory. The
    // payload's `root` field stays the portable role (`COMMAND_ROOT`).
    let root = loop_commands::bound_root(&context.snapshot.root.to_string_lossy());
    if !instruction_blocks_repair
        && let Some(command) = seam_repair_start_command(context.seam, context.snapshot, &root)
    {
        // #13636: `ripr agent repair` refuses a dirty production premise
        // ("commit first ... Nothing was started"). Ask its own preflight so
        // the editor names the commit step on an inert start instead of
        // offering one that refuses. Checked live on each request, not from
        // the snapshot, so committing re-enables the start without a
        // refresh. A client without disabled support keeps the legacy
        // omission.
        let step = seam_start_step(&context.snapshot.root, &root, context.seam);
        if let SeamStartStep::Commit(commit) = &step {
            if client_features.code_action_disabled
                && let Some(action) = uncommitted_start_disabled_action(
                    &uncommitted_start_reason(commit),
                    context.diagnostic,
                    context.snapshot,
                )
            {
                actions.push(action);
            }
        } else if let SeamStartStep::UnsafeCommit(unsafe_commit) = &step {
            // #16518: no commit records these files as they are, so the
            // inert start names the reasons and the inspect command instead.
            if client_features.code_action_disabled
                && let Some(action) = uncommitted_start_disabled_action(
                    &unsafe_commit_start_reason(unsafe_commit),
                    context.diagnostic,
                    context.snapshot,
                )
            {
                actions.push(action);
            }
        } else if step == SeamStartStep::Runnable {
            actions.push(copy_agent_loop_command_action(
                AGENT_REPAIR_COMMAND_TITLE,
                COPY_AGENT_REPAIR_COMMAND,
                "copy_agent_repair_command",
                agent_loop_command_target(
                    context.snapshot,
                    context.diagnostic,
                    context.seam,
                    "agent_repair",
                    REPAIR_ATTEMPT_DIRECTORY,
                    command,
                ),
                context.diagnostic,
                Some(context.snapshot),
            ));
        }
    }
    let commands = loop_commands::editor_agent_commands(
        &root,
        context.seam.seam.id().as_str(),
        context.snapshot.mode.as_str(),
    );
    actions.push(copy_agent_loop_command_action(
        AGENT_PACKET_COMMAND_TITLE,
        COPY_AGENT_PACKET_COMMAND,
        "copy_agent_packet_command",
        agent_loop_command_target(
            context.snapshot,
            context.diagnostic,
            context.seam,
            "agent_packet",
            loop_commands::EDITOR_AGENT_PACKET_ARTIFACT,
            commands.packet,
        ),
        context.diagnostic,
        Some(context.snapshot),
    ));
    // Gate rather than reroute or annotate: the brief command refuses
    // static-limitation seams (opaque and `*_unknown`) with an empty brief
    // and a named omission warning (#6775, #7126). Matching that refusal
    // here keeps the editor from advertising a handoff that will not
    // populate. The packet action stays so `inspect_static_limitation`
    // remains copyable.
    if !context.seam.class.is_static_limitation() {
        actions.push(copy_agent_loop_command_action(
            AGENT_BRIEF_COMMAND_TITLE,
            COPY_AGENT_BRIEF_COMMAND,
            "copy_agent_brief_command",
            agent_loop_command_target(
                context.snapshot,
                context.diagnostic,
                context.seam,
                "agent_brief",
                loop_commands::EDITOR_AGENT_BRIEF_ARTIFACT,
                commands.brief,
            ),
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    actions.push(copy_agent_loop_command_action(
        BEFORE_SNAPSHOT_COMMAND_TITLE,
        COPY_BEFORE_SNAPSHOT_COMMAND,
        "copy_before_snapshot_command",
        agent_loop_command_target(
            context.snapshot,
            context.diagnostic,
            context.seam,
            "before_snapshot",
            loop_commands::PILOT_BEFORE_SNAPSHOT_ARTIFACT,
            commands.before_snapshot,
        ),
        context.diagnostic,
        Some(context.snapshot),
    ));
    actions.push(copy_agent_loop_command_action(
        AFTER_SNAPSHOT_COMMAND_TITLE,
        COPY_AFTER_SNAPSHOT_COMMAND,
        "copy_after_snapshot_command",
        agent_loop_command_target(
            context.snapshot,
            context.diagnostic,
            context.seam,
            "after_snapshot",
            loop_commands::PILOT_AFTER_SNAPSHOT_ARTIFACT,
            commands.after_snapshot,
        ),
        context.diagnostic,
        Some(context.snapshot),
    ));
    actions.push(copy_agent_loop_command_action(
        AGENT_VERIFY_COMMAND_TITLE,
        COPY_AGENT_VERIFY_COMMAND,
        "copy_agent_verify_command",
        agent_loop_command_target(
            context.snapshot,
            context.diagnostic,
            context.seam,
            "agent_verify",
            loop_commands::EDITOR_AGENT_VERIFY_ARTIFACT,
            commands.verify,
        ),
        context.diagnostic,
        Some(context.snapshot),
    ));
    actions.push(copy_agent_loop_command_action(
        AGENT_RECEIPT_COMMAND_TITLE,
        COPY_AGENT_RECEIPT_COMMAND,
        "copy_agent_receipt_command",
        agent_loop_command_target(
            context.snapshot,
            context.diagnostic,
            context.seam,
            "agent_receipt",
            loop_commands::EDITOR_AGENT_RECEIPT_ARTIFACT,
            commands.receipt,
        ),
        context.diagnostic,
        Some(context.snapshot),
    ));
    // The compact RepairCard is the same agent handoff object the CLI
    // `ripr agent card` builds (#4667): assembled here from the snapshot's
    // own authorities through `app::repair_card_handoff`, never re-derived.
    // Fail-closed omission when a producer fact cannot be bound; the card's
    // own route gate decides whether a next action rides on the wire.
    if let Some(action) =
        copy_repair_card_action(params, context.diagnostic, context.seam, context.snapshot)
    {
        actions.push(action);
    }
    if let Some(assertion) = suggested_assertion {
        actions.push(copy_suggested_assertion_action(
            context.seam,
            assertion,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(related) = related_test
        && let Some(target) = related_test_target(context.snapshot, related)
    {
        actions.extend(open_related_test_action(
            target,
            context.diagnostic,
            Some(context.snapshot),
            client_features,
        ));
    }
}

fn push_gap_repair_ready_actions(
    actions: &mut CodeActionResponse,
    params: &CodeActionParams,
    context: &GapActionContext<'_>,
    client_features: &ClientFeatureProfile,
) {
    if let Some(target) =
        first_repair_packet_target(context.snapshot, context.diagnostic, context.artifact)
    {
        actions.push(copy_context_action(
            COPY_FIRST_REPAIR_PACKET_TITLE,
            COPY_FIRST_REPAIR_PACKET_TITLE,
            "copy_first_repair_packet",
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(target) = python_agent_packet_target(
        params,
        context.snapshot,
        context.diagnostic,
        context.artifact,
    ) {
        actions.push(copy_context_action(
            COPY_PYTHON_AGENT_PACKET_TITLE,
            COPY_PYTHON_AGENT_PACKET_TITLE,
            "copy_python_agent_packet",
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(target) = gap_repair_packet_target(
        params,
        context.snapshot,
        context.diagnostic,
        context.artifact,
    ) {
        actions.push(copy_context_action(
            INSPECT_GAP_PACKET_TITLE,
            INSPECT_GAP_PACKET_COMMAND_TITLE,
            "copy_gap_repair_packet",
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(target) = python_repair_card_target(context.snapshot, context.data) {
        actions.push(copy_python_repair_card_action(
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(target) = python_pytest_skeleton_target(context.snapshot, context.data) {
        actions.push(copy_python_pytest_skeleton_action(
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
    if let Some(target) = gap_related_test_target(context.snapshot, context.data) {
        actions.extend(open_related_test_action(
            target,
            context.diagnostic,
            Some(context.snapshot),
            client_features,
        ));
    }
    let verify_command = string_at(context.data, &["verify_command_clipboard"])
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_string)
        .or_else(|| {
            if string_at(context.data, &["typescript_package_root"]).is_some()
                // A present `verify_cwd`, even blank, means the command is
                // spelled relative to a nested project: never copy it bare.
                || context.data.get("verify_cwd").is_some()
            {
                None
            } else {
                first_safe_command_at(
                    context.snapshot.root.as_path(),
                    context.data,
                    &["verification_commands"],
                )
            }
        });
    match &verify_command {
        Some(command) => actions.push(copy_agent_loop_command_action(
            AGENT_VERIFY_COMMAND_TITLE,
            COPY_AGENT_VERIFY_COMMAND,
            "copy_agent_verify_command",
            gap_command_target(params, context.diagnostic, "gap_verify", command),
            context.diagnostic,
            Some(context.snapshot),
        )),
        None => {
            // #1892: the gap record carries no safe verification route —
            // a disabled-capable client sees the verify handoff inert
            // instead of absent.
            if client_features.code_action_disabled
                && let Some(action) = disabled_action(
                    AGENT_VERIFY_COMMAND_TITLE,
                    "quickfix.ripr.inspect",
                    "copy_agent_verify_command",
                    COPY_AGENT_VERIFY_COMMAND,
                    context.diagnostic,
                    Some(context.snapshot),
                    ActionDisabledReason::VerificationRouteUnavailable,
                )
            {
                actions.push(action);
            }
        }
    }
    if verify_command.is_some() {
        match first_safe_receipt_command(context.snapshot.root.as_path(), context.data) {
            Some(command) => actions.push(copy_agent_loop_command_action(
                AGENT_RECEIPT_COMMAND_TITLE,
                COPY_AGENT_RECEIPT_COMMAND,
                "copy_agent_receipt_command",
                gap_command_target(params, context.diagnostic, "gap_receipt", &command),
                context.diagnostic,
                Some(context.snapshot),
            )),
            None => {
                // #1892: the gap record carries a verify route but no
                // safe receipt route — a disabled-capable client sees
                // the receipt handoff inert instead of absent.
                if client_features.code_action_disabled
                    && let Some(action) = disabled_action(
                        AGENT_RECEIPT_COMMAND_TITLE,
                        "quickfix.ripr.inspect",
                        "copy_agent_receipt_command",
                        COPY_AGENT_RECEIPT_COMMAND,
                        context.diagnostic,
                        Some(context.snapshot),
                        ActionDisabledReason::ReceiptRouteUnavailable,
                    )
                {
                    actions.push(action);
                }
            }
        }
    }
}

/// #17657: the project-scoped pytest forms are advisory copy commands, not
/// repair actions. Python gap records always carry the preview static limit,
/// which withholds repair-ready actions, so these are offered beside that gate.
/// The editor reconstructs each form from `project_verify` before copying.
fn push_project_pytest_actions(
    actions: &mut CodeActionResponse,
    params: &CodeActionParams,
    context: &GapActionContext<'_>,
) {
    if let Some(project) = context.project_verify {
        for (shell, title, action_name) in [
            (
                "powershell",
                "Verify from Python project: copy PowerShell command",
                "copy_project_pytest_powershell",
            ),
            (
                "bash",
                "Verify from Python project: copy Git Bash command",
                "copy_project_pytest_bash",
            ),
        ] {
            if let Some(command) = string_at(project, &["shells", shell]) {
                let mut target =
                    gap_command_target(params, context.diagnostic, "gap_project_verify", command);
                target["project_verify"] = project.clone();
                target["shell"] = Value::String(shell.to_owned());
                actions.push(copy_agent_loop_command_action(
                    title,
                    COPY_AGENT_VERIFY_COMMAND,
                    action_name,
                    target,
                    context.diagnostic,
                    Some(context.snapshot),
                ));
            }
        }
    }
}

fn push_gap_actions(
    actions: &mut CodeActionResponse,
    params: &CodeActionParams,
    context: GapActionContext<'_>,
    client_features: &ClientFeatureProfile,
) {
    let instruction_summary = fix_instruction_authority::summary_for_gap_action(context.diagnostic);
    let instruction_blocks_repair =
        fix_instruction_authority::blocks_repair_ready_actions(&instruction_summary);
    if !gap_cross_language_target_unresolved(context.data) {
        push_project_pytest_actions(actions, params, &context);
        if instruction_blocks_repair {
            if client_features.code_action_disabled
                && let Some(reason) =
                    fix_instruction_authority::disabled_reason_for_instruction_state(
                        &instruction_summary,
                    )
                && let Some(action) = disabled_action(
                    INSPECT_GAP_PACKET_TITLE,
                    "quickfix.ripr.inspect",
                    "copy_gap_repair_packet",
                    COPY_CONTEXT_COMMAND,
                    context.diagnostic,
                    Some(context.snapshot),
                    reason,
                )
            {
                actions.push(action);
            }
        } else {
            push_gap_repair_ready_actions(actions, params, &context, client_features);
        }
    } else if client_features.code_action_disabled
        && let Some(action) = cross_language_disabled_action(
            INSPECT_GAP_PACKET_TITLE,
            "quickfix.ripr.inspect",
            "copy_gap_repair_packet",
            COPY_CONTEXT_COMMAND,
            context.diagnostic,
            Some(context.snapshot),
        )
    {
        // #1892: the producer-owned cross-language limitation suppresses the
        // whole repair-packet block; a disabled-capable client still sees
        // the packet action inert with the limitation named.
        actions.push(action);
    }
    if let Some(target) = static_limit_note_target(params, context.diagnostic) {
        actions.push(copy_context_action(
            COPY_STATIC_LIMIT_NOTE_TITLE,
            COPY_STATIC_LIMIT_NOTE_TITLE,
            "copy_static_limit_note",
            target,
            context.diagnostic,
            Some(context.snapshot),
        ));
    }
}

/// The finding diagnostics of a code-action request that each get an
/// Inspect action (#18817): ripr diagnostics that are not a seam, gap or
/// delivery limitation, one per `finding_id` in request order. A diagnostic
/// without a finding id is kept as sent; only repeated ids collapse.
fn inspectable_finding_diagnostics(diagnostics: &[Diagnostic]) -> Vec<&Diagnostic> {
    let mut seen = std::collections::BTreeSet::new();
    diagnostics
        .iter()
        .filter(|d| {
            is_ripr_diagnostic(d)
                && !is_seam_diagnostic(d)
                && !is_gap_diagnostic(d)
                && !is_delivery_limitation(d)
        })
        .filter(|d| match diagnostic_finding_id(d) {
            Some(id) => seen.insert(id.to_string()),
            None => true,
        })
        .collect()
}

fn diagnostic_finding_id(diagnostic: &Diagnostic) -> Option<&str> {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("finding_id"))
        .and_then(serde_json::Value::as_str)
}

/// What tells several Inspect actions on one line apart (#18817): the
/// finding's probe family when the diagnostic names one, else its finding
/// id, else its code.
fn finding_action_label(diagnostic: &Diagnostic) -> String {
    let data = diagnostic.data.as_ref();
    if let Some(family) = data
        .and_then(|data| data.get("probe_family"))
        .and_then(serde_json::Value::as_str)
        .filter(|family| !family.is_empty())
    {
        return family.to_string();
    }
    if let Some(id) = diagnostic_finding_id(diagnostic) {
        return id.to_string();
    }
    match &diagnostic.code {
        Some(tower_lsp_server::ls_types::NumberOrString::String(code)) => code.clone(),
        Some(tower_lsp_server::ls_types::NumberOrString::Number(code)) => code.to_string(),
        None => "finding".to_string(),
    }
}

fn copy_context_action(
    title: &str,
    command_title: &str,
    action_name: &'static str,
    target: LSPAny,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: command_title.to_string(),
            command: COPY_CONTEXT_COMMAND.to_string(),
            arguments: Some(vec![target]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            action_name,
            COPY_CONTEXT_COMMAND,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

/// The compact RepairCard copy action (#4668, RIPR-SPEC-0198): the same
/// card the CLI `ripr agent card` handoff assembles, projected through the
/// already-advertised `ripr.copyContext` client command so no new client
/// capability is required. The wire card rides in the target's `packet`
/// field; its budget stays the ratified default (RIPR-SPEC-0196). Returns
/// `None` when any producer fact cannot be bound — the projection fails
/// closed instead of shipping a weakened card.
fn copy_repair_card_action(
    params: &CodeActionParams,
    diagnostic: &Diagnostic,
    seam: &ClassifiedSeam,
    snapshot: &AnalysisSnapshot,
) -> Option<CodeActionOrCommand> {
    let card = super::repair_card::seam_repair_card(seam, snapshot)?;
    let rendered = crate::output::json::render_pretty_with_newline(&card, "repair card").ok()?;
    let mut target = copy_context_target(params, diagnostic);
    let object = target.as_object_mut()?;
    object.insert(
        "label".to_string(),
        Value::String("repair_card".to_string()),
    );
    object.insert("packet".to_string(), Value::String(rendered));
    Some(copy_context_action(
        AGENT_CARD_COMMAND_TITLE,
        AGENT_CARD_COMMAND_TITLE,
        "copy_repair_card",
        target,
        diagnostic,
        Some(snapshot),
    ))
}

const COMMAND_ROOT: &str = ".";

const INSPECT_GAP_PACKET_TITLE: &str = "Inspect gap: copy repair packet";
const INSPECT_GAP_PACKET_COMMAND_TITLE: &str = "Inspect gap: copy context";
const INSPECT_FINDING_CONTEXT_TITLE: &str = "Inspect finding: copy details as JSON";
const INSPECT_FINDING_CONTEXT_COMMAND_TITLE: &str = "Inspect finding: copy context";
const INSPECT_SEAM_PACKET_TITLE: &str = "Inspect Test Gap - Copy Context";
const TARGETED_TEST_BRIEF_TITLE: &str = "Write targeted test: copy brief";
const SUGGESTED_ASSERTION_TITLE: &str = "Write targeted test: copy suggested assertion";
const OPEN_RELATED_TEST_TITLE: &str = "Write targeted test: open best related test";
const AGENT_REPAIR_COMMAND_TITLE: &str = "Start repair: copy repair command";
const AGENT_PACKET_COMMAND_TITLE: &str = "Agent handoff: copy packet command";
const AGENT_BRIEF_COMMAND_TITLE: &str = "Agent handoff: copy brief command";
const BEFORE_SNAPSHOT_COMMAND_TITLE: &str = "Before adding the test: copy before-snapshot command";
const AFTER_SNAPSHOT_COMMAND_TITLE: &str = "Verify after test: copy after-snapshot command";
const AGENT_VERIFY_COMMAND_TITLE: &str = "Verify after test: copy verify command";
const AGENT_RECEIPT_COMMAND_TITLE: &str = "Review result: copy receipt command";
const AGENT_CARD_COMMAND_TITLE: &str = "Agent handoff: copy repair card";
const COPY_STATIC_LIMIT_NOTE_TITLE: &str = "Inspect gap: copy static-limit note";
const COPY_FIRST_REPAIR_PACKET_TITLE: &str = "Copy repair instructions for an AI agent";
const COPY_PYTHON_AGENT_PACKET_TITLE: &str = "Agent handoff: copy Python packet";
const COPY_PYTHON_REPAIR_CARD_TITLE: &str = "Copy Python repair instructions for an AI agent";
const COPY_PYTHON_PYTEST_SKELETON_TITLE: &str = "Write Python test: copy pytest skeleton";
const COPY_TYPESCRIPT_REPAIR_PACKET_TITLE: &str =
    "Copy TypeScript repair instructions for an AI agent (advisory)";
const COPY_PYTHON_REPAIR_INSTRUCTIONS_TITLE: &str =
    "Copy Python repair instructions for an AI agent (advisory)";
const REFRESH_ANALYSIS_TITLE: &str = "Refresh Analysis - Saved Workspace Check";

fn copy_agent_loop_command_action(
    title: &str,
    command: &str,
    action_name: &'static str,
    target: LSPAny,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: title.to_string(),
            command: command.to_string(),
            arguments: Some(vec![target]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            action_name,
            command,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

fn agent_loop_command_target(
    snapshot: &AnalysisSnapshot,
    diagnostic: &Diagnostic,
    seam: &ClassifiedSeam,
    label: &str,
    target_artifact: &str,
    command: String,
) -> LSPAny {
    serde_json::json!({
        "label": label,
        "command": command,
        "root": COMMAND_ROOT,
        "base": snapshot.base.as_deref(),
        "mode": snapshot.mode.as_str(),
        "seam_id": seam.seam.id().as_str(),
        "evidence_identity": snapshot.evidence_identity(),
        "seam_kind": seam.seam.kind().as_str(),
        "seam_file": seam.seam.file().to_string_lossy(),
        "owner": seam.seam.owner(),
        "line": seam.seam.display_line(),
        "severity": diagnostic.severity.and_then(diagnostic_severity_label),
        "diagnostic_range": {
            "start": {
                "line": diagnostic.range.start.line,
                "character": diagnostic.range.start.character,
            },
            "end": {
                "line": diagnostic.range.end.line,
                "character": diagnostic.range.end.character,
            },
        },
        "target_artifact": target_artifact,
        "before_snapshot": loop_commands::PILOT_BEFORE_SNAPSHOT_ARTIFACT,
        "after_snapshot": loop_commands::PILOT_AFTER_SNAPSHOT_ARTIFACT,
        "agent_packet_json": loop_commands::EDITOR_AGENT_PACKET_ARTIFACT,
        "agent_brief_json": loop_commands::EDITOR_AGENT_BRIEF_ARTIFACT,
        "agent_verify_json": loop_commands::EDITOR_AGENT_VERIFY_ARTIFACT,
        "agent_receipt_json": loop_commands::EDITOR_AGENT_RECEIPT_ARTIFACT,
    })
}

fn diagnostic_severity_label(
    severity: tower_lsp_server::ls_types::DiagnosticSeverity,
) -> Option<&'static str> {
    match severity {
        tower_lsp_server::ls_types::DiagnosticSeverity::ERROR => Some("error"),
        tower_lsp_server::ls_types::DiagnosticSeverity::WARNING => Some("warning"),
        tower_lsp_server::ls_types::DiagnosticSeverity::INFORMATION => Some("information"),
        tower_lsp_server::ls_types::DiagnosticSeverity::HINT => Some("hint"),
        _ => None,
    }
}

fn gap_repair_packet_target(
    params: &CodeActionParams,
    snapshot: &AnalysisSnapshot,
    diagnostic: &Diagnostic,
    artifact: &ValidatedGapArtifact,
) -> Option<LSPAny> {
    let data = diagnostic.data.as_ref()?;
    let repair_route = data.get("repair_route")?;
    repair_route.get("route_kind").and_then(non_empty_string)?;
    for key in ["target_file", "related_test"] {
        if let Some(path) = repair_route.get(key).and_then(non_empty_string)
            && !workspace_path_is_safe(snapshot.root.as_path(), path)
        {
            return None;
        }
    }
    let mut target = copy_context_target(params, diagnostic);
    let object = target.as_object_mut()?;
    object.insert(
        "label".to_string(),
        Value::String("gap_repair_packet".to_string()),
    );
    copy_optional_string(object, data, "language");
    copy_optional_string(object, data, "language_status");
    copy_optional_string(object, data, "gap_state");
    copy_optional_string(object, data, "policy_state");
    copy_optional_string(object, data, "repairability");
    copy_optional_string(object, data, "authority_boundary");
    copy_optional_value(object, data, "repair_route");
    let verification_commands =
        safe_commands_at(snapshot.root.as_path(), data, &["verification_commands"]);
    if !verification_commands.is_empty() {
        object.insert(
            "verification_commands".to_string(),
            serde_json::json!(verification_commands),
        );
    }
    let regeneration_commands =
        safe_commands_at(snapshot.root.as_path(), data, &["regeneration_commands"]);
    if !regeneration_commands.is_empty() {
        object.insert(
            "regeneration_commands".to_string(),
            serde_json::json!(regeneration_commands),
        );
    }
    if let Some(command) = first_safe_receipt_command(snapshot.root.as_path(), data) {
        object.insert("receipt_command".to_string(), Value::String(command));
    }
    if let Some(command_specs) = command_specs_for_projection(snapshot.root.as_path(), artifact) {
        object.insert("command_specs".to_string(), command_specs);
    }
    copy_optional_value(object, data, "receipt");
    if let Some(note) = static_limit_note(data) {
        object.insert("static_limit_note".to_string(), Value::String(note));
    }
    object.insert(
        "limits_note".to_string(),
        Value::String(
            "Static evidence only; no source edits, generated tests, provider calls, or runtime mutation execution."
                .to_string(),
        ),
    );
    Some(target)
}

fn python_agent_packet_target(
    params: &CodeActionParams,
    snapshot: &AnalysisSnapshot,
    diagnostic: &Diagnostic,
    artifact: &ValidatedGapArtifact,
) -> Option<LSPAny> {
    let data = diagnostic.data.as_ref()?;
    if string_at(data, &["source"]) != Some("gap_decision_ledger")
        || string_at(data, &["language"]) != Some("python")
        || !string_at(data, &["gap_state"]).is_some_and(EvidenceState::is_actionable_word)
        || string_at(data, &["repairability"]) != Some("repairable")
    {
        return None;
    }
    // #2657: an absent producer-owned discriminator strips agent-handoff
    // authority; fail closed instead of presenting the packet as actionable.
    let repair_route = data.get("repair_route")?;
    missing_discriminator_for_packet(data, repair_route)?;
    string_at(data, &["gap_id"])?;
    let gap_ledger = string_at(data, &["gap_ledger"])?;
    if !workspace_path_is_safe(snapshot.root.as_path(), gap_ledger) {
        return None;
    }
    gap_verify_command(snapshot.root.as_path(), data)?;
    first_safe_receipt_command(snapshot.root.as_path(), data)?;
    let mut target = gap_repair_packet_target(params, snapshot, diagnostic, artifact)?;
    let object = target.as_object_mut()?;
    object.insert(
        "label".to_string(),
        Value::String("python_agent_packet".to_string()),
    );
    object.insert(
        "freshness".to_string(),
        Value::String("validated_current_gap_record".to_string()),
    );
    object.insert(
        "packet_source".to_string(),
        Value::String("gap_decision_ledger".to_string()),
    );
    object.insert(
        "packet_kind".to_string(),
        Value::String("agent_gap_record_packet".to_string()),
    );
    Some(target)
}

fn first_repair_packet_target(
    snapshot: &AnalysisSnapshot,
    diagnostic: &Diagnostic,
    artifact: &ValidatedGapArtifact,
) -> Option<LSPAny> {
    let data = diagnostic.data.as_ref()?;
    let gap_identity = first_gap_identity(data)?;
    let repair_route = data.get("repair_route")?;
    repair_route.get("route_kind").and_then(non_empty_string)?;
    for key in ["target_file", "related_test"] {
        if let Some(path) = repair_route.get(key).and_then(non_empty_string)
            && !workspace_path_is_safe(snapshot.root.as_path(), path)
        {
            return None;
        }
    }
    let verify_command = gap_verify_command(snapshot.root.as_path(), data)?;
    let receipt_command = first_safe_receipt_command(snapshot.root.as_path(), data)?;
    let packet = first_repair_packet_text(data, repair_route, &verify_command, &receipt_command)?;
    let mut target = serde_json::Map::new();
    target.insert(
        "label".to_string(),
        Value::String("first_repair_packet".to_string()),
    );
    target.insert("packet".to_string(), Value::String(packet));
    target.insert(
        "gap_identity".to_string(),
        Value::String(gap_identity.to_string()),
    );
    copy_optional_string(&mut target, data, "gap_id");
    copy_optional_string(&mut target, data, "canonical_gap_id");
    copy_optional_string(&mut target, data, "seam_id");
    copy_optional_string(&mut target, data, "finding_id");
    copy_optional_string(&mut target, data, "language");
    copy_optional_string(&mut target, data, "language_status");
    copy_optional_string(&mut target, data, "gap_state");
    copy_optional_value(&mut target, data, "repair_route");
    target.insert("verify_command".to_string(), Value::String(verify_command));
    target.insert(
        "receipt_command".to_string(),
        Value::String(receipt_command),
    );
    if let Some(command_specs) = command_specs_for_projection(snapshot.root.as_path(), artifact) {
        target.insert("command_specs".to_string(), command_specs);
    }
    Some(Value::Object(target))
}

fn first_gap_identity(data: &Value) -> Option<&str> {
    ["canonical_gap_id", "gap_id", "seam_id", "finding_id"]
        .iter()
        .find_map(|key| string_at(data, &[*key]))
}

fn first_repair_packet_text(
    data: &Value,
    repair_route: &Value,
    verify_command: &str,
    receipt_command: &str,
) -> Option<String> {
    let gap_identity = first_gap_identity(data)?;
    let route_kind = repair_route.get("route_kind").and_then(non_empty_string)?;
    let missing_discriminator = missing_discriminator_for_packet(data, repair_route)?;
    let mut lines = vec![
        "RIPR first repair packet".to_string(),
        String::new(),
        format!("Gap identity: {gap_identity}"),
    ];
    if let Some(language) = string_at(data, &["language"]) {
        lines.push(format!("Language: {language}"));
    }
    if let Some(status) = string_at(data, &["language_status"]) {
        lines.push(format!("Language status: {status}"));
    }
    if let Some(state) = string_at(data, &["gap_state"]) {
        lines.push(format!("Gap state: {state}"));
    }
    if let Some(note) = static_limit_note(data) {
        lines.push(String::new());
        lines.push(note);
    }
    lines.push(String::new());
    lines.push("Suggested action:".to_string());
    lines.push(format!("- Route: {route_kind}"));
    if let Some(changed_behavior) = repair_route
        .get("changed_behavior")
        .and_then(non_empty_string)
    {
        lines.push(format!("- Changed behavior: {changed_behavior}"));
    }
    lines.push(format!("- Missing check: {missing_discriminator}"));
    if let Some(focused_proof_intent) = focused_proof_intent_for_packet(repair_route) {
        lines.push(format!("- Focused proof intent: {focused_proof_intent}"));
        if let Some(note) = fill_in_note_line("  ", &focused_proof_intent) {
            lines.push(note);
        }
    }
    if let Some(assertion_shape) = repair_route
        .get("assertion_shape")
        .and_then(non_empty_string)
    {
        lines.push(format!(
            "- Add or strengthen one focused assertion: {assertion_shape}"
        ));
        if let Some(note) = fill_in_note_line("  ", assertion_shape) {
            lines.push(note);
        }
    }
    if let Some(related_test) = repair_route.get("related_test").and_then(non_empty_string) {
        lines.push(format!("- Related test: {related_test}"));
    } else if let Some(target_file) = repair_route.get("target_file").and_then(non_empty_string) {
        lines.push(format!("- Repair target: {target_file}"));
    }
    if let Some(items) = repair_route
        .get("stop_conditions")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        lines.push("- Stop conditions:".to_string());
        for item in items {
            if let Some(text) = item.as_str().map(str::trim).filter(|text| !text.is_empty()) {
                lines.push(format!("  - {}", plain_stop_condition(text)));
            }
        }
    }
    lines.push(String::new());
    let artifacts = repair_packet_artifacts(data);
    if !artifacts.is_empty() {
        lines.push("Artifacts:".to_string());
        for artifact in artifacts {
            lines.push(format!("- {artifact}"));
        }
        lines.push(String::new());
    }
    lines.push("Verify command:".to_string());
    lines.push(verify_command.to_string());
    lines.push(String::new());
    lines.push("Receipt command:".to_string());
    lines.push(receipt_command.to_string());
    lines.push(String::new());
    lines.push("Limits and non-claims:".to_string());
    lines.push("- Static editor evidence only.".to_string());
    lines.push("- Advisory by default; no gate eligibility or runtime adequacy claim.".to_string());
    lines.push("- Do not edit production code unless the packet explicitly scopes it.".to_string());
    lines.push(
        "- Do not generate tests, call providers, or run mutation execution from the editor."
            .to_string(),
    );
    Some(lines.join("\n"))
}

fn python_repair_card_target(snapshot: &AnalysisSnapshot, data: &Value) -> Option<LSPAny> {
    if string_at(data, &["language"]) != Some("python") {
        return None;
    }
    let route = data.get("repair_route")?;
    route.get("route_kind").and_then(non_empty_string)?;
    let target_file = route.get("target_file").and_then(non_empty_string)?;
    if !workspace_path_is_safe(snapshot.root.as_path(), target_file)
        || !path_matches_diagnostic_language(data, target_file)
    {
        return None;
    }
    if let Some(path) = route.get("related_test").and_then(non_empty_string)
        && !workspace_path_is_safe(snapshot.root.as_path(), path)
    {
        return None;
    }
    let verify_command = gap_verify_command(snapshot.root.as_path(), data)?;
    let receipt_command = first_safe_receipt_command(snapshot.root.as_path(), data);
    let card = python_repair_card_text(data, route, &verify_command, receipt_command.as_deref())?;
    let mut target = serde_json::Map::new();
    target.insert(
        "label".to_string(),
        Value::String("python_repair_card".to_string()),
    );
    target.insert("brief".to_string(), Value::String(card));
    target.insert(
        "freshness".to_string(),
        Value::String("validated_current_gap_record".to_string()),
    );
    copy_optional_string(&mut target, data, "gap_id");
    copy_optional_string(&mut target, data, "canonical_gap_id");
    copy_optional_string(&mut target, data, "language");
    copy_optional_string(&mut target, data, "language_status");
    copy_optional_string(&mut target, data, "gap_state");
    copy_optional_value(&mut target, data, "repair_route");
    target.insert("verify_command".to_string(), Value::String(verify_command));
    if let Some(command) = receipt_command {
        target.insert("receipt_command".to_string(), Value::String(command));
    }
    Some(Value::Object(target))
}

fn python_repair_card_text(
    data: &Value,
    route: &Value,
    verify_command: &str,
    receipt_command: Option<&str>,
) -> Option<String> {
    let gap_identity = first_gap_identity(data)?;
    let changed_owner = string_at(data, &["anchor", "owner"]).unwrap_or(gap_identity);
    let missing_discriminator = missing_discriminator_for_packet(data, route)?;
    let route_kind = route.get("route_kind").and_then(non_empty_string)?;
    let assertion = route
        .get("assertion_shape")
        .and_then(non_empty_string)
        .unwrap_or(missing_discriminator.as_str());
    let target_file = route.get("target_file").and_then(non_empty_string);
    let related_test = route.get("related_test").and_then(non_empty_string);
    let test_name = related_test
        .map(related_test_name_or_raw)
        .filter(|name| !name.is_empty());
    let mut lines = vec![
        "Python repair card (preview/advisory)".to_string(),
        String::new(),
        "Freshness: current validated GapRecord diagnostic.".to_string(),
        "If the editor status is stale, refresh analysis before assigning repair work.".to_string(),
        String::new(),
        "Changed owner:".to_string(),
        format!("  {changed_owner}"),
    ];
    if let Some(changed_behavior) = route.get("changed_behavior").and_then(non_empty_string) {
        lines.push("Changed behavior:".to_string());
        lines.push(format!("  {changed_behavior}"));
    }
    lines.push("Current test evidence:".to_string());
    if let Some(related_test) = related_test {
        lines.push(format!("  Related test target: {related_test}"));
        lines.push(
            "  Current evidence is weak preview evidence; strengthen it with the missing check."
                .to_string(),
        );
    } else {
        lines.push(
            "  No related test selector is available in this GapRecord; use the suggested file."
                .to_string(),
        );
    }
    lines.push("Missing check:".to_string());
    lines.push(format!("  {missing_discriminator}"));
    lines.push("Recommended repair:".to_string());
    lines.push(format!("  {route_kind}"));
    lines.push("Suggested assertion:".to_string());
    lines.push(format!("  {assertion}"));
    lines.push("Suggested location:".to_string());
    match (target_file, test_name) {
        (Some(file), Some(name)) => {
            lines.push(format!("  File: {file}"));
            lines.push(format!("  Test: {name}"));
        }
        (Some(file), None) => lines.push(format!("  File: {file}")),
        (None, Some(name)) => lines.push(format!("  Test: {name}")),
        (None, None) => {
            lines.push("  No safe suggested location is available in this GapRecord.".to_string());
        }
    }
    lines.push("Verify:".to_string());
    lines.push(format!("  {verify_command}"));
    lines.push("Receipt:".to_string());
    lines.push(format!(
        "  {}",
        receipt_command.unwrap_or(
            "unavailable in this GapRecord; regenerate the gap ledger from check output"
        )
    ));
    if let Some(items) = route
        .get("stop_conditions")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        lines.push("Stop conditions:".to_string());
        for item in items {
            if let Some(text) = item.as_str().map(str::trim).filter(|text| !text.is_empty()) {
                lines.push(format!("  - {}", plain_stop_condition(text)));
            }
        }
    }
    lines.push("Limits:".to_string());
    lines.push(
        "  - Static preview evidence only; no correctness or mutation adequacy claim.".to_string(),
    );
    lines.push(
        "  - Edit only the suggested test surface unless a separate packet says otherwise."
            .to_string(),
    );
    lines.push("  - Do not generate tests, call providers, run imports, or edit production code from this card.".to_string());
    Some(lines.join("\n"))
}

fn python_pytest_skeleton_target(snapshot: &AnalysisSnapshot, data: &Value) -> Option<LSPAny> {
    if string_at(data, &["language"]) != Some("python") {
        return None;
    }
    let route = data.get("repair_route")?;
    let target_file = route.get("target_file").and_then(non_empty_string)?;
    if !workspace_path_is_safe(snapshot.root.as_path(), target_file)
        || !path_matches_diagnostic_language(data, target_file)
    {
        return None;
    }
    let verify_command =
        first_safe_command_at(snapshot.root.as_path(), data, &["verification_commands"])?;
    if !crate::domain::is_pytest_verify_command(&verify_command) {
        return None;
    }
    let test_name = python_test_name_for_skeleton(data, route, &verify_command);
    let verify_display = gap_verify_command(snapshot.root.as_path(), data)?;
    let assertion = route
        .get("assertion_shape")
        .and_then(non_empty_string)
        .unwrap_or("assert <observed> == <expected>");
    let missing_discriminator = missing_discriminator_for_packet(data, route)?;
    let gap_identity = first_gap_identity(data).unwrap_or("unknown");
    let mut lines = vec![
        "# RIPR Python repair skeleton".to_string(),
        format!("# Gap: {gap_identity}"),
        format!("# Suggested file: {target_file}"),
        format!("# Missing check: {missing_discriminator}"),
    ];
    if let Some(changed_behavior) = route.get("changed_behavior").and_then(non_empty_string) {
        lines.push(format!("# Changed behavior: {changed_behavior}"));
    }
    lines.push(format!("# Verify: {verify_display}"));
    lines.push(
        "# Boundary: preview static evidence; do not edit production code from this skeleton."
            .to_string(),
    );
    let stop_conditions = route
        .get("stop_conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .take(3)
        .map(plain_stop_condition)
        .collect::<Vec<_>>();
    if !stop_conditions.is_empty() {
        lines.push("# Stop if:".to_string());
        for condition in stop_conditions {
            lines.push(format!("# - {condition}"));
        }
    }
    lines.push(String::new());
    lines.push(format!("def {test_name}():"));
    lines.push(format!(
        "    # Arrange inputs/fixtures that exercise {missing_discriminator}."
    ));
    lines.push("    # Act through the changed owner or route.".to_string());
    lines.push("    # Suggested assertion:".to_string());
    lines.push(format!("    # {assertion}"));
    lines.push(
        "    raise NotImplementedError(\"fill RIPR skeleton with imports, fixtures, and expected value\")"
            .to_string(),
    );

    Some(serde_json::json!({
        "label": "python_pytest_skeleton",
        "gap_id": string_at(data, &["gap_id"]),
        "canonical_gap_id": string_at(data, &["canonical_gap_id"]),
        "target_file": target_file,
        "test_name": test_name,
        "verify_command": verify_command,
        "brief": lines.join("\n"),
    }))
}

/// Build the LSP action target for "Copy TypeScript repair instructions for an AI agent (advisory)"
/// (RIPR-SPEC-0088 §PR8). Returns `None` unless the producer published both
/// `preview_actionability.repair_packet_ready: true` and the validated
/// `typescript_repair_packet` on this diagnostic. This function renders that
/// packet; it makes no readiness decision of its own.
fn typescript_repair_packet_target(
    params: &CodeActionParams,
    root: &Path,
    diagnostic: &Diagnostic,
    data: &Value,
) -> Option<LSPAny> {
    let language = string_at(data, &["language"])?;
    if language != "typescript" && language != "javascript" {
        return None;
    }
    if string_at(data, &["language_status"]) != Some("preview")
        || value_at(data, &["preview_actionability", "repair_packet_ready"])
            .and_then(Value::as_bool)
            != Some(true)
    {
        return None;
    }
    let packet = data.get("typescript_repair_packet")?;
    let verify_command = string_at(packet, &["verify_command"])?;

    let mut target = copy_context_target(params, diagnostic);
    let object = target.as_object_mut()?;
    object.insert(
        "label".to_string(),
        Value::String("typescript_repair_packet".to_string()),
    );
    object.insert(
        "authority_boundary".to_string(),
        Value::String("preview_advisory_only".to_string()),
    );
    object.insert(
        "verify_command".to_string(),
        Value::String(verify_command.to_string()),
    );
    for key in [
        "canonical_gap_id",
        "receipt_command",
        "allowed_edit_surface",
    ] {
        copy_optional_value(object, packet, key);
    }
    object.insert(
        "packet".to_string(),
        Value::String(typescript_repair_instructions(root, packet, verify_command)),
    );
    Some(target)
}

/// One-line rendering for repository strings copied into repair instructions.
fn typescript_repair_single_line(text: &str) -> String {
    crate::terminal_text::single_line(text)
}

/// The clipboard text of the TypeScript repair-instructions action, worded
/// from the packet's own fields.
fn typescript_repair_instructions(root: &Path, packet: &Value, verify_command: &str) -> String {
    let language = if string_at(packet, &["language"]) == Some("javascript") {
        "JavaScript"
    } else {
        "TypeScript"
    };
    let list = |key: &str| -> Vec<String> {
        value_at(packet, &[key])
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(non_empty_string)
                    .map(typescript_repair_single_line)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut lines = vec![
        format!("# ripr {language} repair instructions (preview, advisory)"),
        format!(
            "Workspace: {}",
            typescript_repair_single_line(&root.display().to_string())
        ),
    ];
    if let Some(file) = string_at(packet, &["file"]) {
        let file = typescript_repair_single_line(file);
        let line = value_at(packet, &["line"])
            .and_then(Value::as_u64)
            .map(|line| format!(":{line}"))
            .unwrap_or_default();
        let owner = string_at(packet, &["owner"])
            .map(|owner| format!(" (`{}`)", typescript_repair_single_line(owner)))
            .unwrap_or_default();
        lines.push(format!("Changed code: {file}{line}{owner}"));
    }
    if let Some(missing) = string_at(packet, &["missing_discriminator"]) {
        lines.push(format!(
            "Missing check: {}",
            typescript_repair_single_line(missing)
        ));
    }
    if let Some(test) = string_at(packet, &["target_test"]) {
        lines.push(format!(
            "Related test: {}",
            typescript_repair_single_line(test)
        ));
    }
    let edit_surface = list("allowed_edit_surface");
    if !edit_surface.is_empty() {
        lines.push(format!("Edit only: {}", edit_surface.join(", ")));
    }
    if let Some(shape) = string_at(packet, &["assertion_shape"]) {
        lines.push(format!(
            "Assertion shape: {}",
            typescript_repair_single_line(shape)
        ));
        lines.push(
            "Use the value the code is meant to produce for that input, not the value it \
             returns now."
                .to_string(),
        );
    }
    let must_not_change = list("must_not_change");
    if !must_not_change.is_empty() {
        lines.push(String::new());
        lines.push("Do not:".to_string());
        lines.extend(must_not_change.iter().map(|item| {
            let plain = item
                .strip_prefix("Do not ")
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or(item.as_str());
            format!("- {}", typescript_repair_single_line(plain))
        }));
    }
    lines.push(String::new());
    let verify_cwd = string_at(packet, &["verify_cwd"]).map(typescript_repair_single_line);
    let verify =
        typescript_repair_single_line(&crate::output::python_repair_card::rooted_verify_display(
            verify_cwd.as_deref(),
            &typescript_repair_single_line(verify_command),
        ));
    lines.push("Run from the workspace directory.".to_string());
    lines.push(format!("Verify: {verify}"));
    if let Some(receipt) = string_at(packet, &["receipt_command"]) {
        lines.push(format!(
            "Receipt: {}",
            typescript_repair_single_line(receipt)
        ));
    }
    lines.push(
        "For a tracked repair attempt, commit the change, run `ripr check` in the workspace \
         and use the `ripr agent repair` command it prints."
            .to_string(),
    );
    lines.push(
        "This is static preview evidence, not a test result or proof of correctness.".to_string(),
    );
    lines.join("\n")
}

/// Build the LSP action target for "Copy Python repair instructions for an AI
/// agent (advisory)" (#21064). Returns `None` unless the producer published a
/// `python_repair_card` on this diagnostic, which it does only when the shared
/// validator accepts the finding's record. This function renders that card; it
/// makes no readiness decision of its own.
fn python_repair_instructions_target(
    params: &CodeActionParams,
    root: &Path,
    diagnostic: &Diagnostic,
    data: &Value,
) -> Option<LSPAny> {
    if string_at(data, &["language"]) != Some("python") {
        return None;
    }
    let card = data.get("python_repair_card")?;
    let verify_command = string_at(card, &["verify", "command"])?;
    let test_file = string_at(card, &["suggested_location", "test_file"])?;
    // A command that spans lines cannot be copied as the one line it is
    // shown on, and escaping it would change what it runs.
    if !workspace_path_is_safe(root, test_file) || verify_command.chars().any(char::is_control) {
        return None;
    }

    let mut target = copy_context_target(params, diagnostic);
    let object = target.as_object_mut()?;
    for (key, value) in [
        ("label", "python_repair_instructions"),
        ("authority_boundary", "preview_advisory_only"),
        ("verify_command", verify_command),
    ] {
        object.insert(key.to_string(), Value::String(value.to_string()));
    }
    copy_optional_value(object, card, "canonical_gap_id");
    object.insert(
        "packet".to_string(),
        Value::String(python_repair_instructions(
            root,
            card,
            test_file,
            verify_command,
        )),
    );
    Some(target)
}

/// The clipboard text of the Python repair-instructions action, worded from
/// the card's own fields. Each entry is one line: source text that spans lines
/// is joined, so no file or test name can add an instruction of its own.
pub(super) fn python_repair_instructions(
    root: &Path,
    card: &Value,
    test_file: &str,
    verify_command: &str,
) -> String {
    let mut lines = vec![
        "# ripr Python repair instructions (preview, advisory)".to_string(),
        format!("Workspace: {}", root.display()),
    ];
    if let Some(behavior) = string_at(card, &["changed_behavior"]) {
        let owner = string_at(card, &["changed_owner"])
            .map(|owner| format!(" (in `{owner}`)"))
            .unwrap_or_default();
        lines.push(format!("Changed code: {behavior}{owner}"));
    }
    for (label, key) in [
        ("Missing check", "missing_discriminator"),
        ("Current test", "current_test_evidence"),
    ] {
        if let Some(value) = string_at(card, &[key]) {
            lines.push(format!("{label}: {value}"));
        }
    }
    lines.push(format!("Edit only: {test_file}"));
    if let Some(test) = string_at(card, &["suggested_location", "pytest_node_id"])
        .or_else(|| string_at(card, &["suggested_location", "test_name"]))
    {
        lines.push(format!("Suggested test: {test}"));
    }
    if let Some(shape) = string_at(card, &["recommended_test_shape"]) {
        lines.push(format!("Test shape: {shape}"));
    }
    if let Some(assertion) = string_at(card, &["suggested_assertion"]) {
        lines.push(format!("Suggested assertion: {assertion}"));
        lines.push(
            "Use the value the code is meant to produce for that input, not the value it \
             returns now."
                .to_string(),
        );
    }
    let stop_conditions: Vec<&str> = card
        .get("stop_conditions")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(non_empty_string).collect())
        .unwrap_or_default();
    if !stop_conditions.is_empty() {
        lines.push(String::new());
        lines.extend(stop_conditions.iter().map(|item| format!("- {item}")));
    }
    let verify = crate::output::python_repair_card::rooted_verify_display(
        string_at(card, &["verify", "cwd"]),
        verify_command,
    );
    lines.push(String::new());
    lines.push("Run from the workspace directory.".to_string());
    lines.push(format!("Verify: {verify}"));
    lines.push(
        "For a tracked repair attempt, commit the change, run `ripr check` in the workspace \
         and use the `ripr agent repair` command it prints."
            .to_string(),
    );
    lines.push(
        "This is static preview evidence, not a test result or proof of correctness.".to_string(),
    );
    lines
        .iter()
        .map(|line| {
            crate::terminal_text::single_line(
                &crate::output::related_test_miss::single_line_evidence_text(line),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn python_test_name_for_skeleton(data: &Value, route: &Value, verify_command: &str) -> String {
    route
        .get("related_test")
        .and_then(non_empty_string)
        .map(related_test_name_or_raw)
        .or_else(|| pytest_node_id_test_name(verify_command))
        .map(sanitize_python_test_name)
        .filter(|name| name.starts_with("test_"))
        .unwrap_or_else(|| {
            let identity = first_gap_identity(data).unwrap_or("python_gap");
            format!("test_{}", slug_identifier(identity))
        })
}

fn related_test_name_or_raw(raw: &str) -> &str {
    let name = related_test_name(raw);
    if name.is_empty() { raw.trim() } else { name }
}

fn pytest_node_id_test_name(command: &str) -> Option<&str> {
    command
        .split_whitespace()
        .find_map(|token| token.split_once("::").map(|(_, name)| name))
        .map(|name| name.rsplit("::").next().unwrap_or(name).trim())
        .filter(|name| !name.is_empty())
}

fn sanitize_python_test_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    let sanitized = out.trim_matches('_');
    if sanitized.is_empty() {
        "test_ripr_gap".to_string()
    } else if sanitized.starts_with("test_") {
        sanitized.to_string()
    } else {
        format!("test_{sanitized}")
    }
}

fn slug_identifier(value: &str) -> String {
    sanitize_python_test_name(value)
        .trim_start_matches("test_")
        .chars()
        .take(80)
        .collect::<String>()
}

fn missing_discriminator_for_packet(data: &Value, repair_route: &Value) -> Option<String> {
    string_at(data, &["missing_discriminator"])
        .or_else(|| {
            repair_route
                .get("missing_discriminator")
                .and_then(non_empty_string)
        })
        .map(ToOwned::to_owned)
}

fn focused_proof_intent_for_packet(repair_route: &Value) -> Option<String> {
    let assertion_shape = repair_route
        .get("assertion_shape")
        .and_then(non_empty_string)?;
    let target = repair_route
        .get("related_test")
        .and_then(non_empty_string)
        .or_else(|| repair_route.get("target_file").and_then(non_empty_string))
        .unwrap_or("the related test or proof target");
    Some(format!(
        "Add one focused assertion or output proof in {target} for {assertion_shape}."
    ))
}

fn repair_packet_artifacts(data: &Value) -> Vec<String> {
    let mut artifacts = Vec::new();
    for key in ["source_artifact", "gap_ledger", "first_pr_packet"] {
        if let Some(artifact) = string_at(data, &[key])
            && !artifacts.iter().any(|item| item == artifact)
        {
            artifacts.push(artifact.to_string());
        }
    }
    artifacts
}

fn copy_optional_string(object: &mut serde_json::Map<String, Value>, data: &Value, key: &str) {
    if let Some(value) = data.get(key).and_then(non_empty_string) {
        object.insert(key.to_string(), Value::String(value.to_string()));
    }
}

fn copy_optional_value(object: &mut serde_json::Map<String, Value>, data: &Value, key: &str) {
    if let Some(value) = data.get(key) {
        object.insert(key.to_string(), value.clone());
    }
}

fn gap_command_target(
    params: &CodeActionParams,
    diagnostic: &Diagnostic,
    label: &str,
    command: &str,
) -> LSPAny {
    let mut target = copy_context_target(params, diagnostic);
    if let Some(object) = target.as_object_mut() {
        object.insert("label".to_string(), Value::String(label.to_string()));
        object.insert("command".to_string(), Value::String(command.to_string()));
        object.insert("root".to_string(), Value::String(COMMAND_ROOT.to_string()));
        let Some(data) = diagnostic.data.as_ref() else {
            return target;
        };
        for key in [
            "gap_id",
            "canonical_gap_id",
            "gap_kind",
            "language",
            "language_status",
            "gap_state",
            "policy_state",
            "repairability",
        ] {
            copy_optional_string(object, data, key);
        }
    }
    target
}

/// The verify command a copied gap packet, card or skeleton shows. A nested
/// Python record (`verify_cwd`, #15500) spells its command relative to that
/// directory, so only the rooted clipboard form the diagnostic carries is
/// shown; without one (the directory is not confined under the root) the
/// command is withheld rather than copied bare.
fn gap_verify_command(root: &Path, data: &Value) -> Option<String> {
    if data.get("verify_cwd").is_some() {
        return string_at(data, &["verify_command_clipboard"]).map(str::to_string);
    }
    first_safe_command_at(root, data, &["verification_commands"])
}

fn first_safe_command_at(root: &Path, data: &Value, path: &[&str]) -> Option<String> {
    safe_commands_at(root, data, path).into_iter().next()
}

fn safe_commands_at(root: &Path, data: &Value, path: &[&str]) -> Vec<String> {
    value_at(data, path)
        .and_then(Value::as_array)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|command| editor_command_is_safe(root, command))
        .filter_map(|command| bind_portable_command(root, command))
        .collect()
}

fn first_safe_receipt_command(root: &Path, data: &Value) -> Option<String> {
    [
        &["receipt_command"][..],
        &["commands", "receipt"][..],
        &["receipt", "command"][..],
    ]
    .iter()
    .filter_map(|path| string_at(data, path))
    .filter(|command| editor_command_is_safe(root, command))
    .find_map(|command| bind_portable_command(root, command))
}

fn gap_related_test_target(snapshot: &AnalysisSnapshot, data: &Value) -> Option<LSPAny> {
    let route = data.get("repair_route")?;
    let related_test = route.get("related_test").and_then(non_empty_string);
    let target_file = route.get("target_file").and_then(non_empty_string);
    let repair_target = related_test
        .filter(|raw| path_matches_diagnostic_language(data, related_test_path_part(raw)))
        .or(target_file)?;
    if !workspace_path_is_safe(snapshot.root.as_path(), repair_target) {
        return None;
    }
    let file = related_test_path_part(repair_target);
    if !path_matches_diagnostic_language(data, file) {
        return None;
    }
    let absolute = if Path::new(file).is_absolute() {
        PathBuf::from(file)
    } else {
        snapshot.root.join(file)
    };
    if !absolute.is_file() {
        return None;
    }
    let uri = file_uri_for_path(&absolute).ok()?;
    // #7460: do not invent line 1 when the ledger omits `target_line`.
    // Prefer the gap diagnostic's producer-owned anchor line, then drop
    // the action when no navigation line is available.
    let line = route
        .get("target_line")
        .and_then(Value::as_u64)
        .or_else(|| value_at(data, &["anchor", "line"]).and_then(Value::as_u64))?;
    Some(serde_json::json!({
        "uri": uri.as_str(),
        "line": line,
        "test_name": related_test.map(related_test_name_or_raw).unwrap_or(""),
    }))
}

fn related_test_path_part(raw: &str) -> &str {
    raw.split_once("::").map_or(raw, |(path, _)| path).trim()
}

fn related_test_name(raw: &str) -> &str {
    raw.split_once("::").map_or("", |(_, name)| name).trim()
}

fn path_matches_diagnostic_language(data: &Value, path: &str) -> bool {
    match string_at(data, &["language"]) {
        Some("rust") => path.ends_with(".rs"),
        Some("python") => path.ends_with(".py"),
        Some("typescript") => {
            path_matches_ts_js_language(path, crate::analysis::TsJsSourceKind::TypeScript)
        }
        Some("javascript") => {
            path_matches_ts_js_language(path, crate::analysis::TsJsSourceKind::JavaScript)
        }
        _ => false,
    }
}

// #4116: diagnostics and related-test paths on .mts/.cts/.mjs/.cjs must
// match their producer-owned language; the check consumes the shared
// extension authority instead of a private `.ts`/`.tsx` suffix list.
fn path_matches_ts_js_language(path: &str, kind: crate::analysis::TsJsSourceKind) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| crate::analysis::ts_js_source_kind(extension) == Some(kind))
}

fn static_limit_note_target(params: &CodeActionParams, diagnostic: &Diagnostic) -> Option<LSPAny> {
    let data = diagnostic.data.as_ref()?;
    let note = static_limit_note(data)?;
    let mut target = copy_context_target(params, diagnostic);
    let object = target.as_object_mut()?;
    object.insert(
        "label".to_string(),
        Value::String("static_limit_note".to_string()),
    );
    object.insert("note".to_string(), Value::String(note));
    object.insert(
        "limits_note".to_string(),
        Value::String("Static evidence only; no runtime adequacy claim.".to_string()),
    );
    if let Some(navigation_target) = value_at(data, &["navigation_only_target"]).cloned() {
        object.insert("navigation_only_target".to_string(), navigation_target);
    }
    Some(target)
}

/// Whether a gap diagnostic carries the producer-owned cross-language
/// test-target limitation. The category string is emitted by the producer
/// authority (`analysis::repair_route::cross_language_test_target_unresolved`
/// via `output::evidence_record` / ledger adapters); the LSP consumes the
/// emitted category across the artifact shapes it ingests and does not
/// re-derive the predicate — no `ClassifiedSeam` exists for ledger gaps.
fn gap_cross_language_target_unresolved(data: &Value) -> bool {
    const CATEGORY: &str = CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY;
    string_at(data, &["static_limit_kind"]) == Some(CATEGORY)
        || string_at(data, &["static_limit_category"]) == Some(CATEGORY)
        || value_at(data, &["projection_exclusion_reasons"])
            .and_then(Value::as_array)
            .is_some_and(|reasons| {
                reasons
                    .iter()
                    .any(|reason| reason.as_str() == Some(CATEGORY))
            })
        || limitation_array_contains_category(data, &["static_limits"], CATEGORY)
        || limitation_array_contains_category(data, &["static_limitations"], CATEGORY)
}

fn limitation_array_contains_category(data: &Value, path: &[&str], category: &str) -> bool {
    value_at(data, path)
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| {
                string_at(item, &["static_limit_kind"]) == Some(category)
                    || string_at(item, &["static_limit_category"]) == Some(category)
                    || string_at(item, &["category"]) == Some(category)
            })
        })
}

pub(super) fn static_limit_note(data: &Value) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(kind) = string_at(data, &["static_limit_kind"]) {
        lines.push(format!("Static limit: {kind}"));
    }
    if let Some(detail) = string_at(data, &["static_limit_detail"]) {
        lines.push(format!("Detail: {detail}"));
    }
    if let Some(items) = value_at(data, &["static_limits"]).and_then(Value::as_array) {
        for item in items {
            if let Some(kind) = string_at(item, &["static_limit_kind"]) {
                lines.push(format!("Static limit: {kind}"));
            }
            if let Some(detail) = string_at(item, &["static_limit_detail"]) {
                lines.push(format!("Detail: {detail}"));
            }
        }
    }
    if let Some(target_lines) = navigation_only_target_lines(data) {
        lines.extend(target_lines);
    }
    if lines.is_empty() {
        None
    } else {
        lines.push("Boundary: static evidence only; advisory action.".to_string());
        Some(lines.join("\n"))
    }
}

fn navigation_only_target_lines(data: &Value) -> Option<Vec<String>> {
    let target = value_at(data, &["navigation_only_target"])?;
    let file = string_at(target, &["file"])?;
    let line = target
        .get("line")
        .and_then(Value::as_u64)
        .map(|line| line.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let mut lines = vec![format!("Navigation-only target: {file}:{line}")];
    if let Some(test_name) = string_at(target, &["test_name"]) {
        lines.push(format!("External observer: {test_name}"));
    }
    if let Some(language) = string_at(target, &["language"]) {
        lines.push(format!("External language: {language}"));
    }
    if let Some(route) = string_at(target, &["limitation_route"]) {
        lines.push(format!("Limitation route: {route}"));
    }
    let ready = target
        .get("repair_packet_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    lines.push(format!("Repair packet ready: {ready}"));
    Some(lines)
}

fn string_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    value_at(value, path).and_then(non_empty_string)
}

fn value_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn non_empty_string(value: &Value) -> Option<&str> {
    let text = value.as_str()?.trim();
    if text.is_empty() { None } else { Some(text) }
}

fn copy_targeted_test_brief_action(
    seam: &ClassifiedSeam,
    brief: String,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: TARGETED_TEST_BRIEF_TITLE.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: TARGETED_TEST_BRIEF_TITLE.to_string(),
            command: COPY_TARGETED_TEST_BRIEF_COMMAND.to_string(),
            arguments: Some(vec![serde_json::json!({
                "seam_id": seam.seam.id().as_str(),
                "brief": brief,
            })]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            "copy_targeted_test_brief",
            COPY_TARGETED_TEST_BRIEF_COMMAND,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

fn copy_python_pytest_skeleton_action(
    target: LSPAny,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: COPY_PYTHON_PYTEST_SKELETON_TITLE.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: COPY_PYTHON_PYTEST_SKELETON_TITLE.to_string(),
            command: COPY_TARGETED_TEST_BRIEF_COMMAND.to_string(),
            arguments: Some(vec![target]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            "copy_python_pytest_skeleton",
            COPY_TARGETED_TEST_BRIEF_COMMAND,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

fn copy_python_repair_card_action(
    target: LSPAny,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: COPY_PYTHON_REPAIR_CARD_TITLE.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: COPY_PYTHON_REPAIR_CARD_TITLE.to_string(),
            command: COPY_TARGETED_TEST_BRIEF_COMMAND.to_string(),
            arguments: Some(vec![target]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            "copy_python_repair_card",
            COPY_TARGETED_TEST_BRIEF_COMMAND,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

fn copy_suggested_assertion_action(
    seam: &ClassifiedSeam,
    assertion: String,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: SUGGESTED_ASSERTION_TITLE.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.inspect")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: SUGGESTED_ASSERTION_TITLE.to_string(),
            command: COPY_SUGGESTED_ASSERTION_COMMAND.to_string(),
            arguments: Some(vec![serde_json::json!({
                "seam_id": seam.seam.id().as_str(),
                "assertion": assertion,
            })]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.inspect",
            "copy_suggested_assertion",
            COPY_SUGGESTED_ASSERTION_COMMAND,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    })
}

/// The one owner of related-test navigation routing (RIPR-SPEC-0129), shared
/// by the `quickfix.ripr.navigate` code action and the code lens click:
/// the client-side `ripr.openRelatedTest` when the client advertised it; else,
/// for a `window/showDocument` client, the server-executed
/// `ripr.showRelatedTest` bound to the snapshot input identity (the server
/// answers with `window/showDocument`; it never edits or runs a test); else
/// no route. A snapshot without an input identity cannot bind the server
/// command, so no route is offered. Returns `(command id, action name, args)`.
pub(super) fn related_test_navigation_route(
    target: LSPAny,
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> Option<(&'static str, &'static str, LSPAny)> {
    if client_features.supports_client_command(OPEN_RELATED_TEST_COMMAND) {
        return Some((OPEN_RELATED_TEST_COMMAND, "open_related_test", target));
    }
    if !client_features.show_document {
        return None;
    }
    let identity = snapshot.and_then(AnalysisSnapshot::input_identity_id)?;
    let mut target = target;
    target
        .as_object_mut()?
        .insert("input_identity".to_string(), Value::String(identity));
    Some((SHOW_RELATED_TEST_COMMAND, "show_related_test", target))
}

fn open_related_test_action(
    target: LSPAny,
    diagnostic: &Diagnostic,
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> Option<CodeActionOrCommand> {
    // A code action keeps offering the client-side command to a client that
    // advertised neither route (the integration may register it without
    // advertising it). A showDocument client whose snapshot cannot bind the
    // server command keeps a visible inert action instead of silently
    // losing the navigation route: the disabled form names the stale
    // snapshot as the reason and executes nothing.
    let (command_id, action_name, arguments) =
        match related_test_navigation_route(target.clone(), snapshot, client_features) {
            Some(route) => route,
            None if !client_features.show_document => {
                (OPEN_RELATED_TEST_COMMAND, "open_related_test", target)
            }
            None => {
                // The inert form is only for clients that advertised
                // disabled-code-action support; other clients keep the
                // fail-closed omission, matching the #1892 pattern.
                if !client_features.code_action_disabled {
                    return None;
                }
                let mut action = CodeAction {
                    title: OPEN_RELATED_TEST_TITLE.to_string(),
                    kind: Some(CodeActionKind::new("quickfix.ripr.navigate")),
                    diagnostics: Some(vec![diagnostic.clone()]),
                    command: Some(Command {
                        title: OPEN_RELATED_TEST_TITLE.to_string(),
                        command: SHOW_RELATED_TEST_COMMAND.to_string(),
                        arguments: Some(vec![target]),
                    }),
                    data: Some(action_data_payload(
                        "quickfix.ripr.navigate",
                        "show_related_test",
                        SHOW_RELATED_TEST_COMMAND,
                        Some(diagnostic),
                        snapshot,
                    )),
                    ..CodeAction::default()
                };
                disable_action_in_place(&mut action, ActionDisabledReason::StaleSnapshot);
                return Some(CodeActionOrCommand::CodeAction(action));
            }
        };
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: OPEN_RELATED_TEST_TITLE.to_string(),
        kind: Some(CodeActionKind::new("quickfix.ripr.navigate")),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title: OPEN_RELATED_TEST_TITLE.to_string(),
            command: command_id.to_string(),
            arguments: Some(vec![arguments]),
        }),
        data: Some(action_data_payload(
            "quickfix.ripr.navigate",
            action_name,
            command_id,
            Some(diagnostic),
            snapshot,
        )),
        ..CodeAction::default()
    }))
}

/// Validates a `ripr.showRelatedTest` request and builds the
/// `window/showDocument` parameters (RIPR-SPEC-0129). Fail closed: the
/// client must have advertised `window/showDocument`, a current analysis
/// snapshot must exist, the action's input identity must still match it
/// (a stale action never navigates to an old line), and the target must be
/// an existing file inside the workspace root. Navigation only: no edit and
/// no test execution.
pub(super) fn show_related_test_params(
    arguments: &[LSPAny],
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> Result<tower_lsp_server::ls_types::ShowDocumentParams, String> {
    use tower_lsp_server::ls_types::{Position, Range, ShowDocumentParams, Uri};
    if !client_features.show_document {
        return Err(format!(
            "`{SHOW_RELATED_TEST_COMMAND}` needs a client that advertises window/showDocument"
        ));
    }
    let Some(snapshot) = snapshot else {
        return Err(format!(
            "`{SHOW_RELATED_TEST_COMMAND}` needs a current analysis snapshot; run `{REFRESH_COMMAND}`"
        ));
    };
    let target = arguments
        .first()
        .and_then(Value::as_object)
        .ok_or_else(|| {
            format!("`{SHOW_RELATED_TEST_COMMAND}` expects one object: {{\"uri\", \"line\", \"input_identity\"}}")
        })?;
    let uri = target
        .get("uri")
        .and_then(Value::as_str)
        .and_then(|raw| raw.parse::<Uri>().ok())
        .ok_or_else(|| format!("`{SHOW_RELATED_TEST_COMMAND}` needs a file `uri`"))?;
    let line = target
        .get("line")
        .and_then(Value::as_u64)
        .filter(|line| *line >= 1)
        .and_then(|line| u32::try_from(line - 1).ok())
        .ok_or_else(|| format!("`{SHOW_RELATED_TEST_COMMAND}` needs a 1-based `line`"))?;
    // Both sides must carry an identity: an absent identity is a refusal,
    // never a match (`None == None` would fail open).
    match (
        target.get("input_identity").and_then(Value::as_str),
        snapshot.input_identity_id(),
    ) {
        (Some(supplied), Some(current)) if supplied == current => {}
        (Some(_), Some(_)) => {
            return Err(format!(
                "stale `{SHOW_RELATED_TEST_COMMAND}` target: the analysis input changed; run `{REFRESH_COMMAND}`"
            ));
        }
        _ => {
            return Err(format!(
                "`{SHOW_RELATED_TEST_COMMAND}` target carries no `input_identity` bound to the current snapshot; run `{REFRESH_COMMAND}`"
            ));
        }
    }
    let inside_root = super::uri::path_from_file_uri(&uri).is_some_and(|path| {
        super::uri::path_is_within_root(snapshot.root.as_path(), &path) && path.is_file()
    });
    if !inside_root {
        return Err(format!(
            "`{SHOW_RELATED_TEST_COMMAND}` target is not an existing file inside the workspace; pass a file path or URI under the workspace root"
        ));
    }
    let position = Position::new(line, 0);
    Ok(ShowDocumentParams {
        uri,
        external: Some(false),
        take_focus: Some(true),
        selection: Some(Range::new(position, position)),
    })
}

fn is_ripr_diagnostic(diagnostic: &Diagnostic) -> bool {
    diagnostic.source.as_deref() == Some("ripr")
}

fn is_delivery_limitation(diagnostic: &Diagnostic) -> bool {
    matches!(
        diagnostic.code.as_ref(),
        Some(tower_lsp_server::ls_types::NumberOrString::String(code))
            if code == super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_ANALYSIS_PENDING_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_ANALYSIS_FAILED_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_QUARANTINE_WITHDRAWN_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_EMPTY_SCOPE_CODE
                || code == super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE
    )
}

fn is_seam_diagnostic(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("seam_id"))
        .and_then(|value| value.as_str())
        .is_some()
}

fn is_gap_diagnostic(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("gap_id"))
        .and_then(|value| value.as_str())
        .is_some()
}

fn copy_context_target(params: &CodeActionParams, diagnostic: &Diagnostic) -> LSPAny {
    let mut target = serde_json::Map::new();
    target.insert(
        "uri".to_string(),
        serde_json::Value::String(params.text_document.uri.as_str().to_string()),
    );
    target.insert(
        "line".to_string(),
        serde_json::Value::Number(serde_json::Number::from(
            params.range.start.line.saturating_add(1),
        )),
    );
    if let Some(data) = &diagnostic.data
        && let Some(obj) = data.as_object()
    {
        if let Some(finding_id) = obj.get("finding_id").and_then(|v| v.as_str()) {
            target.insert(
                "finding_id".to_string(),
                serde_json::Value::String(finding_id.to_string()),
            );
        }
        if let Some(probe_id) = obj.get("probe_id").and_then(|v| v.as_str()) {
            target.insert(
                "probe_id".to_string(),
                serde_json::Value::String(probe_id.to_string()),
            );
        }
        if let Some(seam_id) = obj.get("seam_id").and_then(|v| v.as_str()) {
            target.insert(
                "seam_id".to_string(),
                serde_json::Value::String(seam_id.to_string()),
            );
        }
        if let Some(seam_kind) = obj.get("seam_kind").and_then(|v| v.as_str()) {
            target.insert(
                "seam_kind".to_string(),
                serde_json::Value::String(seam_kind.to_string()),
            );
        }
        for key in [
            "gap_id",
            "canonical_gap_id",
            "gap_kind",
            "gap_ledger",
            "language",
            "language_status",
            "owner_kind",
            "static_limit_kind",
            "explain_command",
        ] {
            if let Some(value) = obj.get(key).and_then(|v| v.as_str()) {
                target.insert(
                    key.to_string(),
                    serde_json::Value::String(value.to_string()),
                );
            }
        }
        copy_optional_value(&mut target, data, "preview_actionability");
        copy_optional_value(&mut target, data, "witness");
        copy_optional_value(&mut target, data, "evidence_identity");
    }
    serde_json::Value::Object(target)
}

fn copy_seam_packet_target(
    params: &CodeActionParams,
    diagnostic: &Diagnostic,
    seam: &ClassifiedSeam,
) -> LSPAny {
    let mut target = copy_context_target(params, diagnostic);
    if let Some(obj) = target.as_object_mut() {
        obj.insert(
            "line".to_string(),
            serde_json::Value::Number(serde_json::Number::from(seam.seam.display_line())),
        );
        obj.insert(
            "seam_id".to_string(),
            serde_json::Value::String(seam.seam.id().as_str().to_string()),
        );
        obj.insert(
            "seam_kind".to_string(),
            serde_json::Value::String(seam.seam.kind().as_str().to_string()),
        );
    }
    target
}

/// The related test the editor opens for a seam. A test linked only by
/// proximity (same file, same module, a token substring) never runs the
/// seam, so its oracle belongs to other code, and it is never offered: with
/// no other related test there is no navigation, matching the witness fix
/// site (#5354). An assertion-target affinity is token coincidence unless the
/// evidence pass confirmed the owner is not a function: a doctest asserting
/// `LevelFilter::Warn` shares the `LevelFilter` token with a changed
/// `LevelFilter::max` body but never calls it, so it is not offered either
/// (#18052). Tests whose relation runs the owner
/// (`RelationReason::establishes_reach`, read with the same owner rule as the
/// review cards, #15805) are tried before name, import or fixture
/// affinities, so a strong name-matched test never wins over a test that
/// calls the change; within each group a strong oracle comes first, then the
/// lowest relation-confidence rank.
fn best_related_test_for_editor(seam: &ClassifiedSeam) -> Option<&RelatedTestGrip> {
    let tests = &seam.evidence.related_tests;
    let pick = |reaches: bool| {
        let group = || {
            tests.iter().filter(move |test| {
                let owner_is_function = test.assertion_targets_non_function != Some(true);
                let token_coincidence = owner_is_function
                    && test.relation_reason == RelationReason::AssertionTargetAffinity;
                !test.relation_reason.is_proximity_only()
                    && !token_coincidence
                    && test.relation_reason.establishes_reach(owner_is_function) == reaches
            })
        };
        group()
            .find(|test| test.oracle_strength == OracleStrength::Strong)
            .or_else(|| {
                group().min_by_key(|test| relation_confidence_rank(test.relation_confidence))
            })
    };
    pick(true).or_else(|| pick(false)).map(Arc::as_ref)
}

fn relation_confidence_rank(confidence: RelationConfidence) -> u8 {
    match confidence {
        RelationConfidence::High => 0,
        RelationConfidence::Medium => 1,
        RelationConfidence::Low => 2,
        RelationConfidence::Opaque => 3,
    }
}

fn related_test_target(snapshot: &AnalysisSnapshot, related: &RelatedTestGrip) -> Option<LSPAny> {
    let path = absolute_related_test_path(snapshot, related);
    if !super::uri::path_is_within_root(snapshot.root.as_path(), &path) {
        return None;
    }
    let uri = file_uri_for_path(&path).ok()?;
    Some(serde_json::json!({
        "uri": uri.as_str(),
        "line": related.line,
        "test_name": related.test_name.as_str(),
    }))
}

fn absolute_related_test_path(snapshot: &AnalysisSnapshot, related: &RelatedTestGrip) -> PathBuf {
    if related.file.is_absolute() {
        related.file.clone()
    } else {
        snapshot.root.join(&related.file)
    }
}

#[cfg(test)]
mod tests;
