use crate::workspace_status::{WorkspaceState, WorkspaceStatus};
use serde::Serialize;
use serde_json::{Value, json};

use super::gaps::{GAP_SCHEMA_VERSION, LIMITATION_SCHEMA_VERSION};
use super::repair::{
    CODE_ATTEMPT_INVALID, CODE_ATTEMPT_NOT_FOUND, RECEIPT_STATUS_SCHEMA_VERSION, RECEIPT_TEMPLATE,
    REPAIR_ATTEMPT_SCHEMA_VERSION, REPAIR_ATTEMPT_TEMPLATE, REPAIR_PACKET_SCHEMA_VERSION,
};
use super::repair_card::{
    CODE_BUDGET_OVERFLOW, CODE_IDENTITY_UNNAMEABLE, CODE_INCOMPLETE_INVENTORY, CODE_POLICY_OMITTED,
    CODE_SEAM_NOT_FOUND, CODE_WITNESS_UNAVAILABLE, GET_REPAIR_CARD_TOOL_NAME,
    REPAIR_CARD_SCHEMA_VERSION, REPAIR_CARD_TEMPLATE,
};
use super::workspace::{
    AttemptFailure, CODE_NO_SNAPSHOT, REFRESH_SCHEMA_VERSION, RESERVED_FAILURE_CODES,
    SESSION_SCHEMA_VERSION, SessionProfile, WorkspaceSession,
};

pub(super) const STATUS_TOOL_NAME: &str = "ripr_workspace_status";
pub(super) const REFRESH_TOOL_NAME: &str = "ripr_refresh";
pub(super) const LIST_GAPS_TOOL_NAME: &str = "ripr_list_gaps";
pub(super) const GET_GAP_TOOL_NAME: &str = "ripr_get_gap";
pub(super) const GET_TOP_LIMITATION_TOOL_NAME: &str = "ripr_get_top_limitation";
pub(super) const PREPARE_REPAIR_TOOL_NAME: &str = "ripr_prepare_repair";
pub(super) const GET_REPAIR_ATTEMPT_TOOL_NAME: &str = "ripr_get_repair_attempt";
pub(super) const GET_RECEIPT_STATUS_TOOL_NAME: &str = "ripr_get_receipt_status";
/// One short line per argument the tools share. An argument with no
/// description leaves the agent to guess: `snapshot_id` is best omitted (each
/// tool description already names `stale_snapshot`), and when sent it has the
/// one form the server issues (any other form is `invalid_argument`); a
/// `canonical_id` only ever comes from the listing. The `invalid_argument`
/// refusal names that form, so the budgeted description does not repeat it.
const SNAPSHOT_ID_ARGUMENT: &str = "Omit for the current snapshot.";
const CANONICAL_ID_ARGUMENT: &str = "From ripr_list_gaps.";
pub(super) const STATUS_RESOURCE_URI: &str = "ripr://workspace/status";
pub(super) const SNAPSHOT_RESOURCE_TEMPLATE: &str = "ripr://snapshot/{snapshot_id}";
pub(super) const GAP_RESOURCE_TEMPLATE: &str = "ripr://gap/{canonical_id}";
pub(super) const LIMITATION_RESOURCE_TEMPLATE: &str = "ripr://gap/{canonical_id}/limitation";
/// The typed-failure vocabulary every evidence tool can return. Codes a
/// tool cannot reach in this slice stay named (reserved) so the wire
/// contract is stable when the owning slice lands; each tool description
/// says which codes it can actually return.
pub(super) fn failure_vocabulary() -> Vec<&'static str> {
    let mut codes = vec![
        "workspace_unavailable",
        "analysis_failed",
        "unsupported_profile",
        super::workspace::CODE_CONFIG_INVALID,
        CODE_NO_SNAPSHOT,
        "analysis_in_flight",
        "stale_snapshot",
        "item_not_found",
        super::workspace::CODE_OWNER_OPT_OUT,
        super::workspace::CODE_INVALID_ARGUMENT,
        "result_too_large",
        CODE_ATTEMPT_NOT_FOUND,
        CODE_ATTEMPT_INVALID,
        super::attempt_inventory::CODE_STALE_INVENTORY,
    ];
    codes.extend(RESERVED_FAILURE_CODES.iter().copied());
    codes.extend([
        CODE_SEAM_NOT_FOUND,
        CODE_POLICY_OMITTED,
        CODE_WITNESS_UNAVAILABLE,
        CODE_IDENTITY_UNNAMEABLE,
        CODE_BUDGET_OVERFLOW,
        CODE_INCOMPLETE_INVENTORY,
    ]);
    codes
}

/// What a host shows a model before any call. Name what RIPR answers, what
/// this server does not, and the CLI route that runs analysis outside this
/// session. Naming a route is not invoking it: the server still edits
/// nothing and executes nothing (ADR 0022).
pub(super) const INSTRUCTIONS: &str = "Flow: call `ripr_workspace_status`, then `ripr_refresh` (analyzes the default-branch diff into a session snapshot), then `ripr_list_gaps`; read one item with `ripr_get_gap` (ripr://gap/{canonical_id}), or `ripr_get_repair_card` (ripr://repair-card/{canonical_id}) to repair. Repair transactions: `ripr_prepare_repair`, `ripr_get_repair_attempt` (ripr://repair-attempt/{attempt_id}), `ripr_get_receipt_status` (ripr://receipt/{receipt_id}), `ripr_list_repair_attempts`. RIPR is a static analyzer: would current tests notice wrong behavior in this diff? Gap evidence reads the changed code: a new test asserts what it does now. This read-only session never edits source, executes nothing, runs no tests or mutation, and launches no processes; it only names CLI routes. No document this server returns is a repair authorization: the client's approval and sandbox policy remain authoritative. By default, like `ripr check`, input is saved staged and unstaged tracked edits when any exist, else committed (`requested_source` and `captured_source` say which ran); `source: \"committed\"` or `source: \"worktree\"` forces one; unsaved buffers and untracked files remain outside. Refresh after edits. Worktree cards require established producer custody; otherwise withheld with the cause. Readiness depends on per-item gates. CLI: `ripr check --committed`, or `ripr check --worktree --format json` for staged and unstaged tracked edits only. Untracked files need staging/intent-to-add (`git add -N <paths>`) before `--worktree`, or explicit `--diff`.";

const STATUS_TOOL_DESCRIPTION: &str = "Call this first. Reports repository-root discovery (ready or unavailable, with why), authority facts (source edit, verification, mutation and model provider are all none) and session state: attempt (no_snapshot, in_flight, completed, failed), last completed snapshot, last-known-good, freshness and config profile. `workspace_state: ready` means only that a root was found, not that analysis ran or found nothing. No gap evidence: call ripr_refresh to analyze. It never edits source, runs tests or mutation, or executes verification commands.";

const REFRESH_TOOL_DESCRIPTION: &str = "Analyze the diff against the default branch (or `base`) through shared check authority and store the completed snapshot. By default, like `ripr check`: saved tracked edits if any, else committed; `source: \"committed\"`/`source: \"worktree\"` forces one (see INSTRUCTIONS). Cards require established producer custody; otherwise withheld with the cause. Readiness depends on per-item gates. Call before reading evidence and again after edits. Blocks until completed (snapshot identity), failed (isError with code and recovery; last-known-good kept), in_flight (poll status), workspace_unavailable (restart with `--root <repository>`) or unsupported_profile. Can take minutes; ripr_workspace_status still answers. After a timeout do not re-send: poll status. An unresolvable default branch fails with analysis_failed naming candidate branches: retry with `base`. A `base` starting with `-` or naming no commit fails closed; omitting `base` returns to the default branch. A cancelled attempt still commits as a completed snapshot when it finishes; a superseded attempt is never committed. It never edits source, executes verification or mutation commands, or prepares a repair.";

const LIST_GAPS_TOOL_DESCRIPTION: &str = "After ripr_refresh, return the deterministic bounded working set: counts, omitted identities with reasons, one summary per item. Same selection as the CLI and editor; never truncates silently, infers no business risk. Without class, already-gripped exposed items are omitted and counted in exposed_omitted. Filters narrow before paging; follow page.next_offset. Failures: no_snapshot, stale_snapshot, workspace_unavailable, invalid_argument, result_too_large. Detail: ripr_get_gap, or ripr_get_repair_card to repair.";

const GET_GAP_TOOL_DESCRIPTION: &str = "Return one item's complete bounded analysis evidence from the snapshot. Prefer ripr_get_repair_card when the intent is to repair; this evidence never authorizes an edit. result_too_large means the item exceeds the response bound: follow the failure's CLI recovery (a bounded summary, not snapshot replay), because retrying ripr_get_gap cannot shrink the item. Failures: item_not_found, stale_snapshot, no_snapshot, workspace_unavailable. Same document: ripr://gap/{canonical_id}.";

const GET_TOP_LIMITATION_TOOL_DESCRIPTION: &str = "Return the earliest committed producer limitation blocking a safe repair route for one item: kind, stage, reason, recovery, retryable and the stronger claim that stays prohibited. An item with none returns kind no_limitation_established, never null. Reads stored facts, with no analysis rerun. Failures: item_not_found, stale_snapshot, no_snapshot, workspace_unavailable. Same document: ripr://gap/{canonical_id}/limitation.";

const PREPARE_REPAIR_TOOL_DESCRIPTION: &str = "When the agent intends to repair an item from ripr_list_gaps and its readiness gates are established, create (or replay, for the same snapshot, item and root) one bounded in-memory repair transaction. A gate that is not established returns isError with repair_packet_ready: false, the reason, a next step and attempt: null; it never guesses a missing field. It never edits source, never launches a process, and never executes verification or mutation commands; the external client's approval and sandbox policy remains authoritative. Failures: item_not_found, stale_snapshot, no_snapshot, workspace_unavailable.";

const GET_REPAIR_ATTEMPT_TOOL_DESCRIPTION: &str = "Read one repair attempt by its attempt identity (from ripr_prepare_repair or the durable store) before acting on it: state, snapshot and seam binding, artifact digests, and typed command routes when the retained packet carries valid ones. A display string is never execution authority. Failures: attempt_not_found (also for superseded entries past the 64-entry session bound), attempt_invalid, and the superseded state with the current snapshot identity for a stale binding. Same document: ripr://repair-attempt/{attempt_id}.";

const GET_RECEIPT_STATUS_TOOL_DESCRIPTION: &str = "After external verification, read one attempt's receipt state (receipt ids are attempt-bound): awaiting_edit, after_pending, verification_pending, improved, closed, unchanged, regressed, limited, stale, or invalid, mapped by the same reading as CLI status. For a session transaction RIPR performs no verification and issues no receipt; receipt presence alone never reports closed. Status binds exact before/after/verify bytes and is re-validated on every read. Static receipt state only, not runtime proof. Failures: attempt_not_found, attempt_invalid, superseded. Same document: ripr://receipt/{receipt_id}.";

const LIMITATION_RESOURCE_TEMPLATE_DESCRIPTION: &str = "One canonical item's earliest producer limitation, the same document ripr_get_top_limitation returns: typed kind, stage, reason, recovery, retryable, restart identity, and the prohibited stronger claim. The item must exist in the current completed snapshot (else item_not_found).";

const STATUS_RESOURCE_DESCRIPTION: &str = "Bounded, read-only workspace discovery, authority, and session status: repository-root discovery state, configuration presence, launch-trust and authority facts, and the current analysis session (attempt state, last completed snapshot identity, typed AnalysisOutcome, profile facts). No gap evidence detail is exposed here; run ripr_refresh, then read items through ripr_get_gap. On an unavailable root the payload carries the same recovery sentence as the ripr_workspace_status tool result as a second text content entry, naming the cause and the restart route (`ripr mcp --stdio --root <repository>`).";

const SNAPSHOT_RESOURCE_TEMPLATE_DESCRIPTION: &str = "Bounded evidence for one completed snapshot: snapshot identity, typed AnalysisOutcome, the canonical item index (identities and locations, not evidence), and the stored selection summary. One item's complete evidence: ripr_get_gap or ripr://gap/{canonical_id}. Unknown or superseded ids fail closed with no_snapshot or stale_snapshot; an unavailable root fails closed with workspace_unavailable — restart the server with `ripr mcp --stdio --root <repository>`.";

const GAP_RESOURCE_TEMPLATE_DESCRIPTION: &str = "One canonical item's complete evidence — changed behavior, causal attribution, discriminator availability, related tests, and the committed producer repair-readiness block; the same document ripr_get_gap returns. The item must exist in the current completed snapshot (else item_not_found). A document over the response bound fails with result_too_large — follow the failure's captured-root/base/source CLI recovery outside MCP; retrying this resource cannot shrink the item.";

const REPAIR_ATTEMPT_TEMPLATE_DESCRIPTION: &str = "One repair transaction, as returned by ripr_get_repair_attempt: a session transaction from ripr_prepare_repair or a durable manifest with digest bindings and typed CommandSpec routes when valid. Unknown identities fail closed (attempt_not_found), invalid manifests (attempt_invalid), superseded-snapshot bindings (superseded), and tombstones past the 64-entry bound (attempt_not_found). The read never edits source or executes anything the attempt names.";

const RECEIPT_TEMPLATE_DESCRIPTION: &str = "The receipt status document for one attempt identity, identical to the ripr_get_receipt_status tool result: the status vocabulary (awaiting_edit, after_pending, verification_pending, improved, closed, unchanged, regressed, limited, stale, invalid), the digest-bound receipt document when a durable attempt retained one, and the currentness basis. Receipt issuance is external authority — RIPR performs no verification and executes nothing on this read.";

const REPAIR_CARD_TEMPLATE_DESCRIPTION: &str = "One canonical item's bounded repair card, the same document ripr_get_repair_card returns: the repair_card.v1 document `ripr agent card` and the language server project assemble from a completed session snapshot by shared authority. The card names the seam, witness, fix instruction, edit cage, attempt state, and typed next action. The item must exist in the current snapshot with an owner-discriminated seam binding (else item_not_found, seam_not_found, or policy_omitted).";

const GET_REPAIR_CARD_TOOL_DESCRIPTION: &str = "When the agent intends to repair, read one item's repair card (prefer it over ripr_get_gap, the lighter read when only analysis evidence is wanted): the same repair_card.v1 document as `ripr agent card` and the editor, naming seam, witness, fix instruction, edit cage, attempt state and next action. The attempt block is re-read from the durable store at read time; in-memory session transactions never ride a card. Never a repair authorization: the external client's approval and sandbox policy remains authoritative. Failures include seam_not_found, policy_omitted, item_not_found, stale_snapshot, no_snapshot, workspace_unavailable, and incomplete_inventory (refresh again once edits settle). Same document: ripr://repair-card/{canonical_id}.";

/// Environment variable that selects [`ToolsListMode`] for one server process.
pub(super) const TOOLS_LIST_ENV: &str = "RIPR_MCP_TOOLS_LIST";

/// Whether `tools/list` advertises each tool's `outputSchema` (#11621).
///
/// `Slim` (the default since #13803) omits every `outputSchema`: they were
/// about two thirds of the payload every session pays at start, and coding
/// agents do not read them. `structuredContent` is unchanged and still
/// carries `schema_version`, and the document shapes stay in
/// `docs/interop/mcp.md`; MCP makes `outputSchema` optional, so a host
/// without one accepts the result unvalidated. `Full` is the opt-in
/// (`RIPR_MCP_TOOLS_LIST=full`) for a host that validates results against the
/// advertised schemas. Any other value keeps the slim default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ToolsListMode {
    Full,
    #[default]
    Slim,
}

impl ToolsListMode {
    pub(super) fn from_env_value(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(value) if value.eq_ignore_ascii_case("full") => Self::Full,
            _ => Self::Slim,
        }
    }

    pub(super) fn from_env() -> Self {
        Self::from_env_value(std::env::var(TOOLS_LIST_ENV).ok().as_deref())
    }
}

/// The full listing, `outputSchema` documents included: the contract the
/// descriptor unit tests below inspect, and what `RIPR_MCP_TOOLS_LIST=full`
/// serves.
#[cfg(test)]
pub(super) fn tools_list_result() -> Value {
    tools_list_result_for(ToolsListMode::Full)
}

pub(super) fn tools_list_result_for(mode: ToolsListMode) -> Value {
    let mut list = full_tools_list_result();
    if mode == ToolsListMode::Slim
        && let Some(tools) = list.get_mut("tools").and_then(Value::as_array_mut)
    {
        for tool in tools {
            if let Some(descriptor) = tool.as_object_mut() {
                descriptor.remove("outputSchema");
            }
        }
    }
    list
}

fn full_tools_list_result() -> Value {
    // #9852 context-sink budget: this payload rides every session start, so
    // it carries a pinned byte ceiling (the `tools_list_byte_budget` guard
    // below) the same way descriptions carry byte budgets (#9818/#9848).
    // The obvious next lever — factoring repeated outputSchema subschemas
    // through `$defs`/`$ref` — was evaluated and rejected on arithmetic,
    // not taste, and re-measured at the ten-tool payload (2026-11-05, whole
    // wire line 45,526 B over stdio). Every advertised `outputSchema` is a
    // standalone schema document: a host validates a tool result against
    // that value alone, so a ref may only target `#/$defs/...` inside the
    // same `outputSchema`, and the wire's big duplication is cross-document
    // — the ~870-byte typed-failure branch repeats in all ten tools
    // (~8.7 KB) with only the `schema_version` const differing. Factoring
    // that across tools would dangle for standalone validators and break
    // the "validate identically" contract. Within one document, the largest
    // repeated subschema is a 61-byte object occurring twice, so a
    // best-move-per-document `$defs`/`$ref` pass measures a net loss
    // (28,656 B of schemas -> 28,735 B). What remains honest is dropping
    // the `annotations.title` duplicate of each top-level `title` (done in
    // the descriptors below) and pinning the ceiling so the sink cannot
    // grow back unnoticed.
    json!({"tools": [
        status_tool_descriptor(),
        refresh_tool_descriptor(),
        list_gaps_tool_descriptor(),
        get_gap_tool_descriptor(),
        get_top_limitation_tool_descriptor(),
        prepare_repair_tool_descriptor(),
        get_repair_attempt_tool_descriptor(),
        get_receipt_status_tool_descriptor(),
        get_repair_card_tool_descriptor(),
        super::attempt_inventory::tool_descriptor(),
    ]})
}

pub(super) fn resources_list_result() -> Value {
    json!({"resources": [status_resource_descriptor()]})
}

pub(super) fn resource_templates_list_result() -> Value {
    json!({"resourceTemplates": [
        {
            "uriTemplate": SNAPSHOT_RESOURCE_TEMPLATE,
            "name": "ripr-snapshot-evidence",
            "title": "RIPR snapshot evidence",
            "description": SNAPSHOT_RESOURCE_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
        {
            "uriTemplate": GAP_RESOURCE_TEMPLATE,
            "name": "ripr-gap-evidence",
            "title": "RIPR gap evidence",
            "description": GAP_RESOURCE_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
        {
            "uriTemplate": LIMITATION_RESOURCE_TEMPLATE,
            "name": "ripr-gap-limitation",
            "title": "RIPR gap limitation",
            "description": LIMITATION_RESOURCE_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
        {
            "uriTemplate": REPAIR_ATTEMPT_TEMPLATE,
            "name": "ripr-repair-attempt",
            "title": "RIPR repair attempt",
            "description": REPAIR_ATTEMPT_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
        {
            "uriTemplate": RECEIPT_TEMPLATE,
            "name": "ripr-receipt-status",
            "title": "RIPR receipt status",
            "description": RECEIPT_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
        {
            "uriTemplate": REPAIR_CARD_TEMPLATE,
            "name": "ripr-repair-card",
            "title": "RIPR repair card",
            "description": REPAIR_CARD_TEMPLATE_DESCRIPTION,
            "mimeType": "application/json",
        },
    ]})
}

#[derive(Serialize)]
struct McpStatusDocument<'a> {
    schema_version: &'static str,
    workspace: &'a WorkspaceStatus,
    session: Value,
    mcp: McpSurfaceStatus,
}

#[derive(Serialize)]
struct McpSurfaceStatus {
    transport: &'static str,
    tools: [&'static str; 10],
    resources: [&'static str; 1],
    resource_templates: [&'static str; 6],
    bounds: McpBoundsStatus,
}

#[derive(Serialize)]
struct McpBoundsStatus {
    max_message_bytes: usize,
    max_response_bytes: usize,
}

/// Build the status document for the tool result and the status resource.
pub(super) fn status_document(
    status: &WorkspaceStatus,
    session: &WorkspaceSession,
    profile: &SessionProfile,
    max_message_bytes: usize,
    max_response_bytes: usize,
) -> Value {
    serde_json::to_value(McpStatusDocument {
        schema_version: "ripr-mcp-workspace-status-v1",
        workspace: status,
        session: session.session_document(profile),
        mcp: McpSurfaceStatus {
            transport: "stdio",
            tools: [
                STATUS_TOOL_NAME,
                REFRESH_TOOL_NAME,
                LIST_GAPS_TOOL_NAME,
                GET_GAP_TOOL_NAME,
                GET_TOP_LIMITATION_TOOL_NAME,
                PREPARE_REPAIR_TOOL_NAME,
                GET_REPAIR_ATTEMPT_TOOL_NAME,
                GET_RECEIPT_STATUS_TOOL_NAME,
                GET_REPAIR_CARD_TOOL_NAME,
                super::attempt_inventory::TOOL_NAME,
            ],
            resources: [STATUS_RESOURCE_URI],
            resource_templates: [
                SNAPSHOT_RESOURCE_TEMPLATE,
                GAP_RESOURCE_TEMPLATE,
                LIMITATION_RESOURCE_TEMPLATE,
                REPAIR_ATTEMPT_TEMPLATE,
                RECEIPT_TEMPLATE,
                REPAIR_CARD_TEMPLATE,
            ],
            bounds: McpBoundsStatus {
                max_message_bytes,
                max_response_bytes,
            },
        },
    })
    .unwrap_or_else(|_| {
        // Every field is producer-serializable by contract; a serialization
        // failure here is an instrument problem, and the status surface must
        // never panic (ADR 0022 bounded adapter). A minimal honest document
        // keeps the wire alive without fabricating facts.
        json!({
            "schema_version": "ripr-mcp-workspace-status-v1",
            "workspace": Value::Null,
            "session": Value::Null,
            "mcp": Value::Null,
        })
    })
}

/// The `ripr_workspace_status` tool envelope: the status document plus, when
/// the root is unavailable, one recovery sentence a host can show a model.
/// The document itself carries only `root.error_code`; the text content names
/// the cause and the restart route (the pinned single-tool behavior).
pub(super) fn status_tool_result(
    status: &WorkspaceStatus,
    session: &WorkspaceSession,
    profile: &SessionProfile,
    max_message_bytes: usize,
    max_response_bytes: usize,
    max_envelope_bytes: usize,
    text_mode: TextContentMode,
) -> Result<Value, String> {
    let document = status_document(
        status,
        session,
        profile,
        max_message_bytes,
        max_response_bytes,
    );
    let mut envelope = tool_result_with(document, max_envelope_bytes, text_mode)?;
    if let Some(recovery) = unavailable_recovery(status)
        && let Some(content) = envelope.get_mut("content").and_then(Value::as_array_mut)
    {
        content.push(json!({
            "type": "text",
            "text": recovery
        }));
    }
    Ok(envelope)
}

/// A successful tool result envelope. The document is carried once at full
/// fidelity (#6021): `content[0].text` is the compact JSON serialization —
/// hosts parse it as JSON — and `structuredContent` repeats the same
/// document. Every tool here advertises an `outputSchema`, so a success
/// without its structured copy is an undeclared contract break (#7768):
/// when the complete double-carry envelope does not measure under
/// `max_envelope_bytes`, the caller's id-aware response budget
/// ([`super::outer_envelope_budget`]), this fails closed and the caller
/// answers with the typed `result_too_large` failure carrying its recovery
/// route. The former text-only fallback — ship the compact text, silently
/// drop `structuredContent` past the budget — made that loss
/// undetectable on the wire exactly where a document fit only as compact
/// text, so it was removed rather than marked (#7768). Paging callers
/// pre-shrink their pages against the same budget
/// ([`structured_envelope_overflows`]); single-item producers refuse
/// through their document guard and this envelope guard.
#[cfg(test)]
pub(super) fn tool_result(document: Value, max_envelope_bytes: usize) -> Result<Value, String> {
    tool_result_with(document, max_envelope_bytes, TextContentMode::Full)
}

/// Environment variable that selects [`TextContentMode`] for one server
/// process (set it in the MCP host's server `env`).
pub(super) const TEXT_CONTENT_ENV: &str = "RIPR_MCP_TEXT_CONTENT";

/// What `content[0].text` carries on a successful tool result. The complete
/// document is always in `structuredContent`; this only selects the text
/// companion the MCP specification asks for on behalf of hosts that do not
/// read structured results (#9360).
///
/// `Full` (the default) is the compact JSON serialization of the document, so
/// a host that reads only text content loses nothing. `Summary` is an opt-in
/// token saver for hosts known to read `structuredContent`: a short digest
/// that states plainly it is not a copy and how to get the full text. The
/// default is not flipped because a host that feeds only text content to its
/// model would silently lose the result, which is a worse failure than the
/// duplicated tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TextContentMode {
    #[default]
    Full,
    Summary,
    /// Opt-in like `Summary`, but useful on its own for a gap list: one line
    /// per item (`class file:line canonical_id repair_ready=...`) so a host
    /// that surfaces only text still sees which gap is which. Documents that
    /// are not gap lists fall back to the `Summary` digest (#11621).
    Brief,
}

impl TextContentMode {
    /// `summary` or `brief` (ASCII case-insensitive, surrounding whitespace
    /// ignored) select [`TextContentMode::Summary`] or
    /// [`TextContentMode::Brief`]. Every other value, including a
    /// typo, keeps the lossless default: an unrecognized spelling must never
    /// shrink what a text-only host receives.
    pub(super) fn from_env_value(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(value) if value.eq_ignore_ascii_case("summary") => Self::Summary,
            Some(value) if value.eq_ignore_ascii_case("brief") => Self::Brief,
            _ => Self::Full,
        }
    }

    pub(super) fn from_env() -> Self {
        Self::from_env_value(std::env::var(TEXT_CONTENT_ENV).ok().as_deref())
    }
}

/// [`tool_result`] with an explicit text companion. The size guard always
/// measures the complete double-carry envelope, so a document is admitted or
/// refused identically in both modes (paging and `result_too_large` do not
/// depend on the mode); `Summary` only replaces `content[0].text` afterward.
pub(super) fn tool_result_with(
    document: Value,
    max_envelope_bytes: usize,
    mode: TextContentMode,
) -> Result<Value, String> {
    tool_result_flagged(document, max_envelope_bytes, mode, false)
}

/// [`tool_result_with`] with an explicit `isError`. A refusal or a failed
/// attempt keeps its typed document in `structuredContent` (the advertised
/// output schema still describes it) but must not read as a success to a
/// host that keys on `isError` (agent-experience MCP audit findings 4a, 6).
pub(super) fn tool_result_flagged(
    document: Value,
    max_envelope_bytes: usize,
    mode: TextContentMode,
    is_error: bool,
) -> Result<Value, String> {
    let text = serde_json::to_string(&document)
        .map_err(|error| format!("render tool document: {error}"))?;
    let mut structured = json!({
        "content": [{ "type": "text", "text": text.clone() }],
        "structuredContent": document,
        "isError": is_error,
    });
    let bytes = envelope_bytes(&structured)?;
    if bytes > max_envelope_bytes {
        return Err(format!(
            "tool document's complete envelope renders {bytes} bytes against the {max_envelope_bytes}-byte envelope budget ({}-byte response bound minus the request id and outer reserve); a success without structuredContent would break the advertised output schema",
            super::MAX_RESPONSE_BYTES
        ));
    }
    if mode != TextContentMode::Full {
        let summary = structured
            .get("structuredContent")
            .map(|document| match mode {
                TextContentMode::Brief => brief_text(document),
                _ => summary_text(document),
            })
            .ok_or_else(|| "tool envelope lost structuredContent".to_string())?;
        if let Some(slot) = structured.pointer_mut("/content/0/text") {
            *slot = Value::String(summary);
        }
        // An unusually small JSON document can have a longer digest. Keep
        // the already-admitted copy if the projected envelope exceeds the cap.
        if envelope_bytes(&structured)? > max_envelope_bytes
            && let Some(slot) = structured.pointer_mut("/content/0/text")
        {
            *slot = Value::String(text);
        }
    }
    Ok(structured)
}

/// The opt-in `brief` text: for a gap list, a header with the paging facts
/// and one line per item; for every other document, the `Summary` digest.
/// Every value is a projection of `structuredContent`, with control
/// characters escaped so a document string cannot forge a line.
fn brief_text(document: &Value) -> String {
    let schema = document.get("schema_version").and_then(Value::as_str);
    if schema == Some(super::gaps::GAP_SCHEMA_VERSION)
        && let Some(item) = document.get("item").filter(|item| item.is_object())
    {
        return gap_brief_text(document, item);
    }
    let is_gap_list = schema == Some(super::gaps::GAP_LIST_SCHEMA_VERSION);
    let Some(items) = document
        .get("items")
        .and_then(Value::as_array)
        .filter(|_| is_gap_list)
    else {
        return summary_text(document);
    };
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map_or_else(|| "?".to_string(), escape_summary)
    };
    let count = |key: &str| {
        document
            .get(key)
            .and_then(Value::as_u64)
            .map_or_else(|| "?".to_string(), |number| number.to_string())
    };
    let mut lines = vec![format!(
        "ripr gaps: {} shown, {} eligible, {} omitted. This text is a brief, not a copy: the complete result is `structuredContent`; start the server with {TEXT_CONTENT_ENV}=full for the full JSON here.",
        items.len(),
        count("eligible"),
        count("omitted"),
    )];
    lines.push(format!(
        "snapshot_id: {}; outcome: {}; filtered: {}; page offset: {}",
        text(document, "snapshot_id"),
        outcome_digest(document.get("outcome")),
        count("filtered"),
        document
            .pointer("/page/offset")
            .and_then(Value::as_u64)
            .map_or_else(|| "?".to_string(), |number| number.to_string()),
    ));
    for item in items {
        let line = item
            .get("line")
            .and_then(Value::as_u64)
            .map_or_else(|| "?".to_string(), |number| number.to_string());
        let readiness = if item.get("repair_packet_ready").and_then(Value::as_bool) == Some(true) {
            "true".to_string()
        } else {
            format!("false:{}", text(item, "repair_ineligibility"))
        };
        lines.push(format!(
            "{} {}:{} {} repair_ready={}",
            text(item, "class"),
            text(item, "file"),
            line,
            text(item, "canonical_id"),
            readiness
        ));
    }
    if let Some(hidden) = document.get("exposed_omitted").and_then(Value::as_u64) {
        lines.push(format!(
            "exposed_omitted: {hidden} (seam already gripped by existing tests); call ripr_list_gaps with class: \"exposed\" to list them"
        ));
    }
    // #14138: findings `ripr check` withholds for an owner opt-out are not
    // items. A text-only host must still see that zero items means withheld,
    // not "no gaps".
    if let Some(opt_outs) = document
        .get("owner_opt_outs")
        .filter(|value| value.is_object())
    {
        let all = if opt_outs.get("all_withheld").and_then(Value::as_bool) == Some(true) {
            "; every finding is withheld, so this is not a clean result"
        } else {
            ""
        };
        lines.push(format!(
            "owner_opt_outs: {} withheld ({}: the changed owner carries #[mutants::skip]); not repair targets{all}",
            opt_outs
                .get("withheld")
                .and_then(Value::as_u64)
                .map_or_else(|| "?".to_string(), |number| number.to_string()),
            text(opt_outs, "reason"),
        ));
    }
    if let Some(next) = document
        .pointer("/page/next_offset")
        .and_then(Value::as_u64)
    {
        lines.push(format!(
            "more: call ripr_list_gaps with offset={next} (and the same snapshot and filters)"
        ));
    }
    if let Some(next) = document
        .pointer("/omitted_page/next_offset")
        .and_then(Value::as_u64)
    {
        lines.push(format!(
            "more omissions: call ripr_list_gaps with omitted_offset={next} (and the same snapshot and filters)"
        ));
    }
    lines.join("\n")
}

/// Most missing discriminators and related tests one gap brief lists; the
/// rest stay in `structuredContent` and the brief says how many.
const GAP_BRIEF_LISTED: usize = 3;

/// The opt-in `brief` text for one `ripr_get_gap` document (#14327): the
/// facts a test author acts on, in the order the agent-format gap row gives
/// them (class, location, owner, changed expression, what no test pins, the
/// related tests and the next step), one line each. Like the list brief,
/// every value is read from `structuredContent` and escaped, absent fields
/// are marked `?` or `none listed` rather than inferred (an explicit `null`
/// reads `none`), identities are never clipped, and bulk evidence is left to
/// the structured copy.
fn gap_brief_text(document: &Value, item: &Value) -> String {
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map_or_else(|| "?".to_string(), clip_summary_string)
    };
    // Identities an agent passes back to a tool are escaped but never
    // clipped: a truncated id would only fail as `item_not_found`.
    let identity = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map_or_else(|| "?".to_string(), escape_summary)
    };
    let number = |value: Option<&Value>| {
        value
            .and_then(Value::as_u64)
            .map_or_else(|| "?".to_string(), |number| number.to_string())
    };
    // An explicit `null` is the producer saying "none"; a missing key says
    // nothing and stays `?`.
    let nullable = |value: Option<&Value>| match value {
        None => "?".to_string(),
        Some(Value::Null) => "none".to_string(),
        Some(Value::String(text)) => clip_summary_string(text),
        Some(other) => clip_summary_string(&other.to_string()),
    };
    let mut lines = vec![format!(
        "ripr gap: {} {}:{} owner={}. This text is a brief, not a copy: the complete result is `structuredContent`; start the server with {TEXT_CONTENT_ENV}=full for the full JSON here.",
        text(item.get("class")),
        identity(item.pointer("/location/file")),
        number(item.pointer("/location/line")),
        text(item.pointer("/causal_attribution/owner")),
    )];
    lines.push(format!(
        "canonical_id: {}; snapshot_id: {}",
        identity(item.get("canonical_id")),
        identity(document.get("snapshot_id")),
    ));
    let changed = item.get("changed_behavior");
    // #15420: the brief pairs the old condition with the new one when the
    // producer read it; `before` (the whole old line) stays in the full JSON.
    let before = changed
        .and_then(|changed| changed.get("before_condition"))
        .filter(|condition| condition.is_string())
        .or_else(|| changed.and_then(|changed| changed.get("before")));
    let after = changed.and_then(|changed| changed.get("after"));
    let mut changed_line = match (
        before.and_then(Value::as_str),
        after.and_then(Value::as_str),
    ) {
        (Some(_), Some(_)) => format!("changed: {} -> {}", text(before), text(after)),
        _ => format!(
            "changed: {}",
            text(changed.and_then(|changed| changed.get("expression")))
        ),
    };
    // Any present, non-null result is shown (a non-string as its compact
    // JSON) rather than silently dropped; the projection never fails a read.
    if let Some(result) = changed
        .and_then(|changed| changed.get("arm_result"))
        .filter(|result| !result.is_null())
    {
        changed_line.push_str(&format!("; arm result: {}", nullable(Some(result))));
    }
    changed_line.push_str(&format!(
        "; probe: {}",
        text(changed.and_then(|changed| changed.get("probe_family")))
    ));
    lines.push(changed_line);
    let discriminators = item
        .pointer("/discriminator_availability/missing_discriminators")
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty());
    let missing_prose = item
        .get("missing")
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty());
    match (discriminators, missing_prose) {
        (Some(entries), _) => {
            for entry in entries.iter().take(GAP_BRIEF_LISTED) {
                let mut line = format!("missing: {}", text(entry.get("value")));
                if let Some(reason) = entry.get("reason").filter(|reason| reason.is_string()) {
                    line.push_str(&format!(" ({})", text(Some(reason))));
                }
                lines.push(line);
            }
            push_more(
                &mut lines,
                "missing",
                entries.len().min(GAP_BRIEF_LISTED),
                entries.len(),
            );
        }
        (None, Some(entries)) => {
            for entry in entries.iter().take(GAP_BRIEF_LISTED) {
                lines.push(format!("missing: {}", text(Some(entry))));
            }
            push_more(
                &mut lines,
                "missing",
                entries.len().min(GAP_BRIEF_LISTED),
                entries.len(),
            );
        }
        (None, None) => lines.push("missing: none listed".to_string()),
    }
    let tests = item
        .get("related_tests")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for test in tests.iter().take(GAP_BRIEF_LISTED) {
        lines.push(format!(
            "test: {} {}:{} oracle={} miss={}: {}",
            text(test.get("name")),
            identity(test.get("file")),
            number(test.get("line")),
            text(test.get("oracle_strength")),
            nullable(test.get("miss")),
            nullable(test.get("oracle")),
        ));
    }
    let stated_total = item
        .get("related_tests_total")
        .and_then(Value::as_u64)
        .and_then(|total| usize::try_from(total).ok());
    let tests_total = stated_total.unwrap_or(0).max(tests.len());
    if tests_total == 0 {
        // "none related" only when the producer said so; a document with
        // neither the array nor the count says nothing about tests.
        lines.push(
            if stated_total == Some(0) || item.get("related_tests").is_some_and(Value::is_array) {
                "test: none related".to_string()
            } else {
                "test: ?".to_string()
            },
        );
    }
    push_more(
        &mut lines,
        "test",
        tests.len().min(GAP_BRIEF_LISTED),
        tests.len(),
    );
    // The producer's count can exceed the retained rows; those matches are
    // not in `structuredContent` either, so say so instead of pointing there.
    if tests_total > tests.len() {
        lines.push(format!(
            "+{} more related tests matched but not retained in this document",
            tests_total - tests.len()
        ));
    }
    let readiness = item.get("readiness");
    let ready = match readiness
        .and_then(|readiness| readiness.get("repair_packet_ready"))
        .and_then(Value::as_bool)
    {
        Some(flag) => flag.to_string(),
        None => "?".to_string(),
    };
    let static_limitation = nullable(item.get("static_limitation"));
    // #15335: a finding on removed code names its old-file line here too;
    // the location line above is a current-file position.
    let old_line = item
        .get("base_line")
        .and_then(Value::as_u64)
        .map(|line| format!(" (old line {line})"))
        .unwrap_or_default();
    lines.push(format!(
        "readiness: repair_ready={ready} ({}); static_limitation: {static_limitation}; source: {}{old_line}",
        text(readiness.and_then(|readiness| readiness.get("reason"))),
        text(item.get("source_currentness")),
    ));
    if let Some(step) = item
        .get("recommended_next_step")
        .filter(|step| step.is_string())
    {
        lines.push(format!("next: {}", text(Some(step))));
    }
    lines.join("\n")
}

/// `+N more <what> entries in structuredContent` when a gap brief listed
/// fewer than the producer's `total`.
fn push_more(lines: &mut Vec<String>, what: &str, shown: usize, total: usize) {
    if total > shown {
        lines.push(format!(
            "+{} more {what} entries in structuredContent",
            total - shown
        ));
    }
}

/// Keep the semantic state of an outcome visible without reproducing its
/// potentially large nested evidence. Missing fields remain explicitly absent.
fn outcome_digest(outcome: Option<&Value>) -> String {
    let Some(outcome) = outcome.and_then(Value::as_object) else {
        return "unavailable".to_string();
    };
    let scalar = |key: &str| match outcome.get(key) {
        Some(Value::String(value)) => clip_summary_string(value),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Null) => "null".to_string(),
        _ => "absent".to_string(),
    };
    let limitations = match outcome.get("limitations").and_then(Value::as_array) {
        Some(values) => {
            let names: Vec<String> = values
                .iter()
                .take(SUMMARY_LISTED_IDS)
                .map(|value| {
                    value
                        .as_str()
                        .map_or_else(|| "?".to_string(), clip_summary_string)
                })
                .collect();
            format!("{} entries [{}]", values.len(), names.join(", "))
        }
        None => "absent".to_string(),
    };
    format!(
        "kind={}, analysis_status={}, clean={}, limitations={}",
        scalar("kind"),
        scalar("analysis_status"),
        scalar("clean"),
        limitations
    )
}

const SUMMARY_STRING_CHARS: usize = 200;
const SUMMARY_LISTED_IDS: usize = 5;
const SUMMARY_LISTED_FIELDS: usize = 12;

/// The opt-in text digest of a document: a header that says this is not the
/// full result, then one line per top-level field — scalars verbatim (long
/// strings truncated with a marker), arrays as counts (plus the first few
/// `canonical_id`s so a text-only agent can still call `ripr_get_gap`), and
/// objects as their field names, except gap-list outcome state values. No fact
/// is invented or reworded; every line is a projection of the structured
/// document.
fn summary_text(document: &Value) -> String {
    let mut lines = Vec::new();
    let schema = document
        .get("schema_version")
        .and_then(Value::as_str)
        .map_or_else(|| "unknown schema".to_string(), escape_summary);
    lines.push(format!(
        "ripr summary ({schema}). This text is a digest, not a copy: the complete result is `structuredContent`. A host that reads only text content should start the server with {TEXT_CONTENT_ENV}=full to receive the full JSON here."
    ));
    let Some(object) = document.as_object() else {
        return lines.join("\n");
    };
    for (raw_key, value) in object {
        if raw_key == "schema_version" {
            continue;
        }
        let key = escape_summary(raw_key);
        if raw_key == "outcome"
            && schema == super::gaps::GAP_LIST_SCHEMA_VERSION
            && value.is_object()
        {
            lines.push(format!("{key}: {}", outcome_digest(Some(value))));
            continue;
        }
        lines.push(match value {
            Value::Null => format!("{key}: null"),
            Value::Bool(flag) => format!("{key}: {flag}"),
            Value::Number(number) => format!("{key}: {number}"),
            Value::String(text) => format!("{key}: {}", clip_summary_string(text)),
            Value::Array(entries) => {
                let ids: Vec<String> = entries
                    .iter()
                    .filter_map(|entry| entry.get("canonical_id").and_then(Value::as_str))
                    .take(SUMMARY_LISTED_IDS)
                    .map(escape_summary)
                    .collect();
                if ids.is_empty() {
                    format!("{key}: {} entries", entries.len())
                } else {
                    format!(
                        "{key}: {} entries; first canonical_id values: {}",
                        entries.len(),
                        ids.join(", ")
                    )
                }
            }
            Value::Object(fields) => {
                let names: Vec<String> = fields
                    .keys()
                    .map(|name| escape_summary(name))
                    .take(SUMMARY_LISTED_FIELDS)
                    .collect();
                let more = fields.len().saturating_sub(names.len());
                if more == 0 {
                    format!("{key}: object with fields {}", names.join(", "))
                } else {
                    format!(
                        "{key}: object with fields {} and {more} more",
                        names.join(", ")
                    )
                }
            }
        });
    }
    lines.join("\n")
}

/// Control characters (newlines above all) are escaped so a document string
/// can never start a new digest line and forge a `key: value` entry.
fn escape_summary(text: &str) -> String {
    text.chars()
        .flat_map(|character| {
            let escaped: Vec<char> = if character.is_control() {
                character.escape_default().collect()
            } else {
                vec![character]
            };
            escaped
        })
        .collect()
}

fn clip_summary_string(text: &str) -> String {
    if text.chars().count() <= SUMMARY_STRING_CHARS {
        return escape_summary(text);
    }
    let clipped: String = text.chars().take(SUMMARY_STRING_CHARS).collect();
    format!(
        "{}... (truncated; full text in structuredContent)",
        escape_summary(&clipped)
    )
}

fn envelope_bytes(envelope: &Value) -> Result<usize, String> {
    struct LengthWriter(usize);

    impl std::io::Write for LengthWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0 += buffer.len();
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut writer = LengthWriter(0);
    serde_json::to_writer(&mut writer, envelope)
        .map_err(|error| format!("measure tool envelope: {error}"))?;
    Ok(writer.0)
}

/// Whether the complete double-carry envelope for `document` measures over
/// `max_envelope_bytes`, the caller's id-aware response budget
/// ([`super::outer_envelope_budget`]) — the point where `tool_result`
/// fails closed instead of shipping a success. Paging callers shrink their
/// page until this is `false`, so a tool that advertises an `outputSchema`
/// always returns a structured result on the wire whatever request id the
/// client sent (#6021 review, #7768).
pub(super) fn structured_envelope_overflows(
    document: &Value,
    max_envelope_bytes: usize,
) -> Result<bool, String> {
    structured_envelope_bytes(document).map(|bytes| bytes > max_envelope_bytes)
}

/// Measure the shared full tool envelope. Callers compare these bytes
/// against the id-aware envelope budget, which reserves the actual request
/// ID and the fixed SDK/JSON-RPC wrapper (#7768).
pub(super) fn structured_envelope_bytes(document: &Value) -> Result<usize, String> {
    let text = serde_json::to_string(document)
        .map_err(|error| format!("render tool document: {error}"))?;
    let structured = json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": document,
        "isError": false,
    });
    envelope_bytes(&structured)
}

/// A typed tool failure envelope: standard `isError` semantics with the
/// failure as structured content and one recovery sentence in text form.
pub(super) fn tool_failure(
    failure: &AttemptFailure,
    schema_version: &str,
) -> Result<Value, String> {
    let document = failure.document(schema_version);
    Ok(json!({
        "content": [{
            "type": "text",
            "text": format!("{}: {} Recovery: {}", failure.code, failure.detail, failure.recovery),
        }],
        "structuredContent": document,
        "isError": true,
    }))
}

/// One sentence a model can act on when the root is unusable. The status
/// document carries only `root.error_code`; a host shows the text content, so
/// name the cause and the recovery there. The cause is the root owner's own
/// wording (`RootErrorCode::cause`). The server resolves its root once at
/// startup (ADR 0022), so every recovery is a restart with a different root.
pub(super) fn unavailable_recovery(status: &WorkspaceStatus) -> Option<String> {
    if status.workspace_state != WorkspaceState::Unavailable {
        return None;
    }
    let (code, cause) = match status.root.error_code {
        Some(code) => (code.as_str(), code.cause(status.root.source)),
        None => ("unknown", "the root could not be validated".to_string()),
    };
    Some(format!(
        "Workspace unavailable ({code}): {cause}. This server resolves its root once at startup; restart it with `ripr mcp --stdio --root <repository>` pointing at the repository to analyze."
    ))
}

/// The `ripr://workspace/status` resource payload. On an unavailable root
/// the same recovery sentence the tool result appends is carried as a
/// second text content entry (#8737): the JSON document itself stays the
/// bare status projection, but the restart route is no longer tool-only.
/// The entry rides inside `contents` because the read path round-trips the
/// payload through the SDK's typed resource result, which drops unknown
/// top-level fields. The document text is the compact serialization, like
/// every tool result and resource payload: a resource is LLM-facing text,
/// and pretty-print inflation buys nothing a JSON parser can use.
pub(super) fn status_resource_result(
    status: &WorkspaceStatus,
    session: &WorkspaceSession,
    profile: &SessionProfile,
    max_message_bytes: usize,
    max_response_bytes: usize,
) -> Result<Value, String> {
    let document = status_document(
        status,
        session,
        profile,
        max_message_bytes,
        max_response_bytes,
    );
    let text = serde_json::to_string(&document)
        .map_err(|error| format!("render workspace status: {error}"))?;
    let mut contents = vec![json!({
        "uri": STATUS_RESOURCE_URI,
        "mimeType": "application/json",
        "text": text
    })];
    if let Some(recovery) = unavailable_recovery(status) {
        contents.push(json!({
            "uri": STATUS_RESOURCE_URI,
            "mimeType": "text/plain",
            "text": recovery
        }));
    }
    Ok(json!({ "contents": contents }))
}

fn status_tool_descriptor() -> Value {
    json!({
        "name": STATUS_TOOL_NAME,
        "title": "RIPR workspace status",
        "description": STATUS_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        },
        "outputSchema": status_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn refresh_tool_descriptor() -> Value {
    json!({
        "name": REFRESH_TOOL_NAME,
        "title": "RIPR refresh",
        "description": REFRESH_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "base": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 256,
                    "description": "Git revision (branch, tag or commit) to diff against. Omit for the default branch; set it when refresh fails with analysis_failed naming candidate branches."
                },
                "source": {
                    "type": "string",
                    "enum": ["committed", "worktree"],
                    "description": "Input to analyze. Omit to read saved tracked edits if any, else the committed diff (as `ripr check`). `committed` or `worktree` forces one; cards require established producer custody; otherwise withheld with the cause. Readiness depends on per-item gates. Refresh after edits; unsaved buffers and untracked files remain outside."
                }
            },
            "additionalProperties": false
        },
        "outputSchema": refresh_output_schema(),
        "annotations": {
            // #5192: readOnlyHint is scoped to the user's world (source,
            // tests, processes, external state). Committing the completed
            // snapshot mutates only in-memory session state, so the
            // annotation stands; idempotentHint:false discloses that
            // repeat calls advance the session.
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": true
        }
    })
}

fn list_gaps_tool_descriptor() -> Value {
    json!({
        "name": LIST_GAPS_TOOL_NAME,
        "title": "RIPR bounded gap list",
        "description": LIST_GAPS_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "snapshot_id": { "type": "string", "description": SNAPSHOT_ID_ARGUMENT },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Start index within the narrowed items, in snapshot order. Default 0."
                },
                "omitted_offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Start index within the omitted identities, which page on their own axis; follow continuation.next_omitted_page. Default 0."
                },
                "independent_pages": {
                    "type": "boolean",
                    "description": "When true, generated continuations put the other axis at its past-end offset. Save and follow both routes to walk all item and omitted identities without replay. Default false."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": crate::lsp::diagnostic_budget::DEFAULT_MAX_ITEMS_PER_WORKSPACE_RESPONSE,
                    "description": "Maximum item summaries in this page; a larger value is refused as invalid_argument."
                },
                "file": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Narrow to items whose workspace-relative file equals, prefixes, or ends with this path at `/` boundaries (a leading `./` is ignored)."
                },
                "class": {
                    "type": "string",
                    "minLength": 1,
                    // The server refuses any other token (invalid_argument
                    // naming this list), so advertise it up front.
                    "enum": crate::domain::ExposureClass::ALL
                        .iter()
                        .map(crate::domain::ExposureClass::as_str)
                        .collect::<Vec<_>>(),
                    "description": "Narrow to one exposure class."
                },
                "language": {
                    "type": "string",
                    "minLength": 1,
                    "enum": crate::domain::LanguageId::ALL
                        .iter()
                        .map(crate::domain::LanguageId::as_str)
                        .collect::<Vec<_>>(),
                    "description": "Narrow to one language."
                },
                "repair_ready": {
                    "type": "boolean",
                    "description": "Narrow to repair-ready (true) or not-ready (false) items."
                }
            },
            "additionalProperties": false
        },
        "outputSchema": gap_list_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn get_gap_tool_descriptor() -> Value {
    json!({
        "name": GET_GAP_TOOL_NAME,
        "title": "RIPR gap evidence",
        "description": GET_GAP_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "canonical_id": { "type": "string", "minLength": 1, "description": CANONICAL_ID_ARGUMENT },
                "snapshot_id": { "type": "string", "description": SNAPSHOT_ID_ARGUMENT }
            },
            "required": ["canonical_id"],
            "additionalProperties": false
        },
        "outputSchema": gap_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn get_top_limitation_tool_descriptor() -> Value {
    json!({
        "name": GET_TOP_LIMITATION_TOOL_NAME,
        "title": "RIPR top limitation",
        "description": GET_TOP_LIMITATION_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "canonical_id": { "type": "string", "minLength": 1, "description": CANONICAL_ID_ARGUMENT },
                "snapshot_id": { "type": "string", "description": SNAPSHOT_ID_ARGUMENT }
            },
            "required": ["canonical_id"],
            "additionalProperties": false
        },
        "outputSchema": limitation_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn limitation_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": LIMITATION_SCHEMA_VERSION },
                    "snapshot_id": { "type": "string" },
                    "canonical_id": { "type": "string" },
                    "class": { "type": "string" },
                    "limitation": {
                        "type": "object",
                        "properties": {
                            "kind": { "type": "string" },
                            "stage": {
                                "type": "string",
                                "enum": ["producer_static_limit", "seam_admission", "repair_readiness", "none"]
                            },
                            "reason": { "type": "string" },
                            "recovery": { "type": "string" },
                            "retryable": { "type": "boolean" },
                            "prohibited_claim": { "type": "string" },
                            "restart": {
                                "type": "object",
                                "properties": {
                                    "snapshot_id": { "type": "string" },
                                    "canonical_id": { "type": "string" },
                                    "route": { "type": "string" }
                                },
                                "required": ["snapshot_id", "canonical_id", "route"]
                            }
                        },
                        "required": ["kind", "stage", "reason", "recovery", "retryable", "prohibited_claim", "restart"]
                    },
                    "links": { "type": "object" },
                    "claim_boundary": { "type": "string" },
                    "limitations": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["schema_version", "snapshot_id", "canonical_id", "limitation", "claim_boundary", "limitations"],
                "additionalProperties": false
            },
            typed_failure_document_schema(LIMITATION_SCHEMA_VERSION)
        ]
    })
}

fn prepare_repair_tool_descriptor() -> Value {
    json!({
        "name": PREPARE_REPAIR_TOOL_NAME,
        "title": "RIPR prepare repair",
        "description": PREPARE_REPAIR_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "canonical_id": { "type": "string", "minLength": 1, "description": CANONICAL_ID_ARGUMENT },
                "snapshot_id": { "type": "string", "description": SNAPSHOT_ID_ARGUMENT }
            },
            "required": ["canonical_id"],
            "additionalProperties": false
        },
        "outputSchema": repair_packet_output_schema(),
        "annotations": {
            // #5192: readOnlyHint is scoped to the user's world (source,
            // tests, processes, external state). The transaction is
            // in-memory, deterministic, and replayed identically, so the
            // annotation stands alongside idempotentHint:true.
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn get_repair_attempt_tool_descriptor() -> Value {
    json!({
        "name": GET_REPAIR_ATTEMPT_TOOL_NAME,
        "title": "RIPR repair attempt",
        "description": GET_REPAIR_ATTEMPT_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "attempt_id": { "type": "string", "minLength": 1, "description": "From ripr_prepare_repair or ripr_list_repair_attempts." }
            },
            "required": ["attempt_id"],
            "additionalProperties": false
        },
        "outputSchema": repair_attempt_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn get_receipt_status_tool_descriptor() -> Value {
    json!({
        "name": GET_RECEIPT_STATUS_TOOL_NAME,
        "title": "RIPR receipt status",
        "description": GET_RECEIPT_STATUS_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "receipt_id": { "type": "string", "minLength": 1, "description": "The attempt_id whose receipt to read." }
            },
            "required": ["receipt_id"],
            "additionalProperties": false
        },
        "outputSchema": receipt_status_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn get_repair_card_tool_descriptor() -> Value {
    json!({
        "name": GET_REPAIR_CARD_TOOL_NAME,
        "title": "RIPR repair card",
        "description": GET_REPAIR_CARD_TOOL_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "canonical_id": { "type": "string", "minLength": 1, "description": CANONICAL_ID_ARGUMENT },
                "snapshot_id": { "type": "string", "description": SNAPSHOT_ID_ARGUMENT }
            },
            "required": ["canonical_id"],
            "additionalProperties": false
        },
        "outputSchema": repair_card_output_schema(),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn repair_card_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": REPAIR_CARD_SCHEMA_VERSION },
                    "snapshot_id": { "type": "string" },
                    "requested_snapshot_id": { "type": ["string", "null"] },
                    "item": { "type": "object" },
                    "card": { "type": "object" },
                    "finding_guidance": { "type": "object" },
                    "mcp_detail_routes": { "type": "array", "items": { "type": "object" } },
                    "currentness": { "type": "object" },
                    "claim_boundary": { "type": "string" },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "links": { "type": "object" }
                },
                "required": [
                    "schema_version",
                    "snapshot_id",
                    "requested_snapshot_id",
                    "item",
                    "card",
                    "currentness",
                    "claim_boundary",
                    "limitations",
                    "links"
                ],
                "additionalProperties": false
            },
            typed_failure_document_schema(REPAIR_CARD_SCHEMA_VERSION)
        ]
    })
}

fn status_resource_descriptor() -> Value {
    json!({
        "uri": STATUS_RESOURCE_URI,
        "name": "ripr-workspace-status",
        "title": "RIPR workspace status",
        "description": STATUS_RESOURCE_DESCRIPTION,
        "mimeType": "application/json"
    })
}

fn failure_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "code": { "type": "string", "enum": failure_vocabulary() },
            "detail": { "type": "string" },
            "recovery": { "type": "string" },
            "remedy": { "type": "object" },
            "data": { "type": "object" }
        },
        "required": ["code", "detail", "recovery", "remedy", "data"],
        "additionalProperties": false
    })
}

pub(super) fn typed_failure_document_schema(schema_version: &str) -> Value {
    json!({
        "type": "object",
        "properties": {
            "schema_version": { "type": "string", "const": schema_version },
            "failure": failure_schema()
        },
        "required": ["schema_version", "failure"],
        "additionalProperties": false
    })
}

/// The additive owner opt-out disclosure (#14138): present only when a
/// finding is withheld, so `withheld` is at least one. The same closed shape
/// rides the gap list, the refresh `snapshot` summary and the status
/// `last_completed_snapshot`.
fn owner_opt_outs_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "withheld": { "type": "integer", "minimum": 1 },
            "reason": {
                "type": "string",
                "const": crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip.as_str()
            },
            "all_withheld": { "type": "boolean", "const": true }
        },
        "required": ["withheld", "reason"],
        "additionalProperties": false
    })
}

fn status_output_schema() -> Value {
    // Like every other tool schema: the success document, or the typed
    // failure the bound path returns for an oversized status (#6291).
    json!({
        "type": "object",
        "oneOf": [
            status_success_schema(),
            typed_failure_document_schema(SESSION_SCHEMA_VERSION)
        ]
    })
}

/// Scope facts emitted by `workspace::scope_disclosure` for a committed snapshot.
/// No snapshot or a clean tree emits null; untracked details are optional.
fn scope_disclosure_schema() -> Value {
    json!({
        "type": ["object", "null"],
        "properties": {
            "analyzed": {
                "type": "string",
                "pattern": "^(committed (default-branch diff|diff against base .+)|saved tracked-worktree diff against (the default branch|base .+))$"
            },
            "analyzed_base": { "type": "string", "minLength": 1 },
            "uncommitted_edits": {
                "type": "string",
                "enum": ["outside this analysis", "saved tracked edits included"]
            },
            "note": { "type": "string" },
            "consumed_source_commitment": { "type": "string", "enum": ["not_established", "established"] },
            "repair_cards": { "type": "string", "enum": ["withheld", "available"] },
            "untracked_edits": {
                "type": "object",
                "properties": {
                    "files": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 3 },
                    "total": { "type": "integer", "minimum": 1 },
                    "more": { "type": "integer", "minimum": 0 },
                    "listing_example": { "type": "string" },
                    "remedy": { "type": "string" }
                },
                "required": ["files", "total", "more", "listing_example", "remedy"],
                "additionalProperties": false
            },
            "ignored_edits": {
                "type": "object",
                "properties": {
                    "files": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 3 },
                    "total": { "type": "integer", "minimum": 1 },
                    "more": { "type": "integer", "minimum": 0 },
                    "languages_analyzed": { "type": "string" },
                    "remedy": { "type": "string" }
                },
                "required": ["files", "total", "more", "languages_analyzed", "remedy"],
                "additionalProperties": false
            }
        },
        "required": ["analyzed", "uncommitted_edits", "note"],
        "additionalProperties": false
    })
}

pub(super) fn status_success_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "schema_version": {
                "type": "string",
                "const": "ripr-mcp-workspace-status-v1"
            },
            "workspace": {
                "type": "object",
                "properties": {
                    "schema_version": {
                        "type": "string",
                        "const": "ripr-workspace-status-v1"
                    },
                    "workspace_state": {
                        "type": "string",
                        "enum": ["ready", "unavailable"]
                    },
                    "root": {
                        "type": "object",
                        "properties": {
                            "state": {
                                "type": "string",
                                "enum": ["validated", "unavailable"]
                            },
                            "source": {
                                "type": "string",
                                "enum": [
                                    "explicit",
                                    "current_directory",
                                    "ancestor_discovery",
                                    "unavailable"
                                ]
                            },
                            "identity": { "type": "string" },
                            "repository_markers": {
                                "type": "array",
                                "items": { "type": "string" }
                            },
                            "git_work_tree": {
                                "type": "string",
                                "enum": ["not_detected", "marker_invalid"]
                            },
                            "error_code": {
                                "type": "string",
                                "enum": [
                                    "current_directory_unavailable",
                                    "root_missing",
                                    "root_not_directory",
                                    "root_canonicalize_failed",
                                    "repository_marker_missing"
                                ]
                            }
                        },
                        "required": ["state", "source", "repository_markers"],
                        "additionalProperties": false
                    },
                    "configuration": {
                        "type": "object",
                        "properties": {
                            "project_config_state": {
                                "type": "string",
                                "enum": [
                                    "built_in_defaults_only",
                                    "detected_not_loaded",
                                    "loaded",
                                    "unavailable"
                                ]
                            },
                            "project_config_identity": {
                                "type": "string"
                            }
                        },
                        "required": ["project_config_state"],
                        "additionalProperties": false
                    },
                    "trust": {
                        "type": "object",
                        "properties": {
                            "project_config_trust": {
                                "type": "string",
                                "const": "not_established"
                            },
                            "effective_access": {
                                "type": "string",
                                "const": "read_only_status"
                            }
                        },
                        "required": ["project_config_trust", "effective_access"],
                        "additionalProperties": false
                    },
                    "authority": {
                        "type": "object",
                        "properties": {
                            "source_edit_capability": {
                                "type": "string",
                                "const": "none"
                            },
                            "verification_execution_capability": {
                                "type": "string",
                                "const": "none"
                            },
                            "mutation_execution_capability": {
                                "type": "string",
                                "const": "none"
                            },
                            "model_provider": {
                                "type": "string",
                                "const": "none"
                            }
                        },
                        "required": [
                            "source_edit_capability",
                            "verification_execution_capability",
                            "mutation_execution_capability",
                            "model_provider"
                        ],
                        "additionalProperties": false
                    },
                    "claim_boundary": { "type": "string" },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": [
                    "schema_version",
                    "workspace_state",
                    "root",
                    "configuration",
                    "trust",
                    "authority",
                    "claim_boundary",
                    "limitations"
                ],
                "additionalProperties": false
            },
            "session": {
                "type": "object",
                "properties": {
                    "schema_version": {
                        "type": "string",
                        "const": SESSION_SCHEMA_VERSION
                    },
                    "attempt_state": {
                        "type": "string",
                        "enum": ["no_snapshot", "in_flight", "completed", "failed"]
                    },
                    "current_attempt": {
                        "type": ["string", "null"],
                        "enum": ["in_flight", null]
                    },
                    "current_desired_input": {
                        "type": "object",
                        "properties": {
                            "kind": { "type": "string", "const": "workspace_diff" },
                            "base": { "type": "string", "enum": ["default_branch", "explicit"] },
                            "base_revision": { "type": "string" },
                            "source": { "type": "string", "const": "worktree" },
                            "mode": { "type": "string", "enum": ["instant", "draft", "fast", "deep", "ready"] },
                            "scope": { "type": "string", "const": "diff" }
                        },
                        "required": ["kind", "base", "mode", "scope"],
                        "additionalProperties": false
                    },
                    "scope": scope_disclosure_schema(),
                    "last_completed_snapshot": {
                        "type": ["object", "null"],
                        "properties": { "owner_opt_outs": owner_opt_outs_schema() }
                    },
                    "last_known_good": { "type": ["object", "null"] },
                    "last_failure": { "type": ["object", "null"] },
                    "freshness": {
                        "type": "object",
                        "properties": {
                            "state": {
                                "type": "string",
                                "enum": [
                                    "current_at_last_refresh",
                                    "stale_after_failed_attempt",
                                    "none"
                                ]
                            },
                            "note": { "type": "string" }
                        },
                        "required": ["state", "note"],
                        "additionalProperties": false
                    },
                    "analysis_outcome": { "type": ["object", "null"] },
                    "language_completeness": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "language": { "type": "string" },
                                "status": {
                                    "type": "string",
                                    "enum": [
                                        "complete",
                                        "complete_zero",
                                        "partial",
                                        "unavailable",
                                        "invalid",
                                        "failed",
                                        "unsupported",
                                        "not_selected",
                                        "no_current_scope"
                                    ]
                                }
                            },
                            "required": ["language", "status"],
                            "additionalProperties": false
                        }
                    },
                    "profile": {
                        "type": "object",
                        "properties": {
                            "mode": { "type": "string", "enum": ["instant", "draft", "fast", "deep", "ready"] },
                            "languages": {
                                "type": "array",
                                "items": { "type": "string" }
                            },
                            "project_config": {
                                "type": "string",
                                "enum": [
                                    "built_in_defaults",
                                    "detected_not_loaded",
                                    "loaded"
                                ]
                            },
                            "config_identity": {
                                "type": "string"
                            },
                            "support": {
                                "type": "string",
                                "enum": ["built_in_defaults", "project_config"]
                            }
                        },
                        "required": ["mode", "languages", "project_config", "support"],
                        "additionalProperties": false
                    },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": [
                    "schema_version",
                    "attempt_state",
                    "current_attempt",
                    "current_desired_input",
                    "scope",
                    "last_completed_snapshot",
                    "last_known_good",
                    "last_failure",
                    "freshness",
                    "analysis_outcome",
                    "profile",
                    "limitations"
                ],
                "additionalProperties": false
            },
            "mcp": {
                "type": "object",
                "properties": {
                    "transport": {
                        "type": "string",
                        "const": "stdio"
                    },
                    "tools": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 10,
                        "maxItems": 10
                    },
                    "resources": {
                        "type": "array",
                        "items": { "const": "ripr://workspace/status" },
                        "minItems": 1,
                        "maxItems": 1
                    },
                    "resource_templates": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 6,
                        "maxItems": 6
                    },
                    "bounds": {
                        "type": "object",
                        "properties": {
                            "max_message_bytes": {
                                "type": "integer",
                                "minimum": 1
                            },
                            "max_response_bytes": {
                                "type": "integer",
                                "minimum": 1
                            }
                        },
                        "required": ["max_message_bytes", "max_response_bytes"],
                        "additionalProperties": false
                    }
                },
                "required": ["transport", "tools", "resources", "resource_templates", "bounds"],
                "additionalProperties": false
            }
        },
        "required": ["schema_version", "workspace", "session", "mcp"],
        "additionalProperties": false
    })
}

fn refresh_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": REFRESH_SCHEMA_VERSION },
                    "attempt": {
                        "type": "object",
                        "properties": {
                            "state": {
                                "type": "string",
                                "enum": ["no_snapshot", "in_flight", "completed", "failed"]
                            },
                            "failure": { "type": ["object", "null"] }
                        },
                        "required": ["state", "failure"],
                        "additionalProperties": false
                    },
                    "scope": scope_disclosure_schema(),
                    "fresh_for_working_tree": { "type": ["boolean", "null"] },
                    "verify": { "type": "object" },
                    "requested_base": { "type": "string" },
                    "empty_scope_hint": {
                        "type": "object",
                        "properties": {
                            "why": { "type": "string" },
                            "pass_base": { "type": "string" },
                            "pass_base_last_commit": { "type": "string" },
                            "pass_source": { "type": "string" }
                        },
                        "required": ["why", "pass_base", "pass_source"],
                        "additionalProperties": false
                    },
                    "worktree_base_hint": {
                        "type": "object",
                        "properties": {
                            "why": { "type": "string" },
                            "pass_base": { "type": "string" }
                        },
                        "required": ["why", "pass_base"],
                        "additionalProperties": false
                    },
                    "requested_source": { "type": "string", "enum": ["committed", "worktree", "default"] },
                    "captured_source": { "type": ["string", "null"], "enum": ["committed", "worktree", null] },
                    "snapshot": {
                        "type": ["object", "null"],
                        "properties": { "owner_opt_outs": owner_opt_outs_schema() }
                    },
                    "last_known_good": { "type": ["object", "null"] },
                    "claim_boundary": { "type": "string" },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": ["schema_version", "attempt", "scope", "snapshot", "last_known_good", "claim_boundary", "limitations"],
                "additionalProperties": false
            },
            typed_failure_document_schema(REFRESH_SCHEMA_VERSION)
        ]
    })
}

fn gap_list_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": super::gaps::GAP_LIST_SCHEMA_VERSION },
                    "snapshot_id": { "type": "string" },
                    "requested_snapshot_id": { "type": ["string", "null"] },
                    "outcome": {
                        "type": "object",
                        "properties": {
                            "kind": {
                                "type": "string",
                                "enum": [
                                    "no_scope",
                                    "no_changed_lines",
                                    "no_behavioral_candidates",
                                    "complete_no_findings",
                                    "complete_with_findings",
                                    "partial_with_limitations",
                                    "unsupported_input",
                                    "analysis_failed"
                                ]
                            },
                            "label": { "type": "string" },
                            "limitations": {
                                "type": "array",
                                "items": { "type": "string" }
                            },
                            "analysis_status": { "type": "string", "enum": ["not_analyzed"] },
                            "clean": { "type": "boolean", "enum": [false] }
                        },
                        "required": ["kind", "label", "limitations"],
                        "additionalProperties": false
                    },
                    "snapshot_profile_budget_identity": { "type": "string" },
                    "selection_basis_version": { "type": "string" },
                    "budget": {
                        "type": "object",
                        "properties": {
                            "max_items_per_workspace_response": { "type": "integer", "minimum": 1 },
                            "max_items_per_document": { "type": "integer", "minimum": 1 },
                            "max_serialized_bytes": { "type": "integer", "minimum": 1 },
                            "max_inline_detail_bytes": { "type": "integer", "minimum": 1 }
                        },
                        "required": [
                            "max_items_per_workspace_response",
                            "max_items_per_document",
                            "max_serialized_bytes",
                            "max_inline_detail_bytes"
                        ],
                        "additionalProperties": false
                    },
                    "total": { "type": "integer", "minimum": 0 },
                    "eligible": { "type": "integer", "minimum": 0 },
                    "selected": { "type": "integer", "minimum": 0 },
                    "filtered": { "type": "integer", "minimum": 0 },
                    "exposed_omitted": {
                        "type": "integer",
                        "minimum": 1
                    },
                    "exposed_route": { "type": "string" },
                    "owner_opt_outs": owner_opt_outs_schema(),
                    "proof_harness_only": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Present only when greater than zero: filtered items reached solely by a proof harness ripr does not evaluate. A subset of no_static_path items; a proof harness is not test coverage."
                    },
                    "filters": {
                        "type": "object",
                        "properties": {
                            "file": { "type": ["string", "null"] },
                            "class": { "type": ["string", "null"] },
                            "language": { "type": ["string", "null"] },
                            "repair_ready": { "type": ["boolean", "null"] }
                        },
                        "required": ["file", "class", "language", "repair_ready"],
                        "additionalProperties": false
                    },
                    "omitted": { "type": "integer", "minimum": 0 },
                    "selected_bytes": { "type": "integer", "minimum": 0 },
                    "complete_bytes": { "type": "integer", "minimum": 0 },
                    "overflowed": { "type": "boolean" },
                    "overflow_reasons": {
                        "type": "array",
                        "items": {
                            "type": "string",
                            "enum": [
                                "document_item_limit",
                                "workspace_item_limit",
                                "serialized_byte_limit",
                                "inline_detail_limit"
                            ]
                        }
                    },
                    "items": { "type": "array" },
                    "page": {
                        "type": "object",
                        "properties": {
                            "offset": { "type": "integer", "minimum": 0 },
                            "limit": {
                                "type": ["integer", "null"],
                                "minimum": 1,
                                "description": "The caller-set page cap; null when the page byte-filled."
                            },
                            "returned": { "type": "integer", "minimum": 0 },
                            "has_more": { "type": "boolean" },
                            "next_offset": {
                                "type": ["integer", "null"],
                                "minimum": 0
                            }
                        },
                        "required": ["offset", "limit", "returned", "has_more", "next_offset"],
                        "additionalProperties": false
                    },
                    "omitted_items": { "type": "array" },
                    "omitted_page": {
                        "type": "object",
                        "properties": {
                            "offset": { "type": "integer", "minimum": 0 },
                            "returned": { "type": "integer", "minimum": 0 },
                            "has_more": { "type": "boolean" },
                            "next_offset": {
                                "type": ["integer", "null"],
                                "minimum": 0
                            }
                        },
                        "required": ["offset", "returned", "has_more", "next_offset"],
                        "additionalProperties": false
                    },
                    "continuation": { "type": "object" },
                    "claim_boundary": { "type": "string" },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": [
                    "schema_version",
                    "snapshot_id",
                    "requested_snapshot_id",
                    "outcome",
                    "snapshot_profile_budget_identity",
                    "selection_basis_version",
                    "budget",
                    "total",
                    "eligible",
                    "selected",
                    "filtered",
                    "filters",
                    "omitted",
                    "selected_bytes",
                    "complete_bytes",
                    "overflowed",
                    "overflow_reasons",
                    "items",
                    "page",
                    "omitted_items",
                    "omitted_page",
                    "continuation",
                    "claim_boundary",
                    "limitations"
                ],
                "additionalProperties": false
            },
            typed_failure_document_schema(super::gaps::GAP_LIST_SCHEMA_VERSION)
        ]
    })
}

fn gap_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": GAP_SCHEMA_VERSION },
                    "snapshot_id": { "type": "string" },
                    "item": {
                        "type": "object",
                        "properties": {
                            "related_tests_total": { "type": "integer", "minimum": 0 }
                        },
                        "required": ["related_tests_total"]
                    },
                    "claim_boundary": { "type": "string" },
                    "limitations": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": ["schema_version", "snapshot_id", "item", "claim_boundary", "limitations"],
                "additionalProperties": false
            },
            typed_failure_document_schema(GAP_SCHEMA_VERSION)
        ]
    })
}

fn repair_packet_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": REPAIR_PACKET_SCHEMA_VERSION },
                    "snapshot_id": { "type": "string" },
                    "requested_snapshot_id": { "type": ["string", "null"] },
                    "repair_packet_ready": { "type": "boolean" },
                    "ineligibility": { "type": "object" },
                    "finding_guidance": { "type": "object" },
                    "next": { "type": "object" },
                    "recovery": { "type": "string" },
                    "item": { "type": "object" },
                    "attempt": { "type": ["object", "null"] },
                    "existing_attempt": { "type": "object" },
                    "changed_behavior": { "type": ["object", "null"] },
                    "discriminator": { "type": ["string", "null"] },
                    "fix_site": { "type": ["object", "null"] },
                    "inline_test_module": {
                        "type": ["object", "null"],
                        "properties": {
                            "file": { "type": "string" },
                            "module": { "type": "string" },
                            "boundary": { "type": "string" }
                        },
                        "required": ["file", "module", "boundary"],
                        "additionalProperties": false
                    },
                    "allowed_edit_surface": { "type": "array", "items": { "type": "string" } },
                    "must_not_change": { "type": "array", "items": { "type": "string" } },
                    "stop_conditions": { "type": "array", "items": { "type": "string" } },
                    "before_evidence": { "type": "object" },
                    "command_routes": { "type": "array" },
                    "command_route_limitation": { "type": "string" },
                    "limitations": { "type": "array", "items": { "type": "string" } },
                    "non_claims": { "type": "array", "items": { "type": "string" } },
                    "links": { "type": "object" },
                    "claim_boundary": { "type": "string" }
                },
                "required": [
                    "schema_version",
                    "snapshot_id",
                    "requested_snapshot_id",
                    "repair_packet_ready",
                    "attempt",
                    "claim_boundary"
                ],
                "additionalProperties": false
            },
            typed_failure_document_schema(REPAIR_PACKET_SCHEMA_VERSION)
        ]
    })
}

fn repair_attempt_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": REPAIR_ATTEMPT_SCHEMA_VERSION },
                    "attempt_id": { "type": "string" },
                    "origin": { "type": "string", "enum": ["mcp_session", "durable_store"] },
                    "state": { "type": "string" },
                    "snapshot_id": { "type": ["string", "null"] },
                    "canonical_id": { "type": ["string", "null"] },
                    "root_identity": { "type": ["string", "null"] },
                    "repository_head": { "type": ["string", "null"] },
                    "seam_id": { "type": ["string", "null"] },
                    "producer_version": { "type": ["string", "null"] },
                    "created_unix_ms": { "type": ["integer", "null"] },
                    "packet": { "type": ["object", "null"] },
                    "artifacts": { "type": "array" },
                    "next_command": { "type": ["string", "object", "null"] },
                    "after": { "type": ["object", "null"] },
                    "terminal_receipt": { "type": ["string", "null"] },
                    "currentness": { "type": "object" },
                    "command_routes": { "type": "array" },
                    "limitations": { "type": "array", "items": { "type": "string" } },
                    "non_claims": { "type": "array", "items": { "type": "string" } },
                    "links": { "type": "object" },
                    "claim_boundary": { "type": "string" }
                },
                "required": [
                    "schema_version",
                    "attempt_id",
                    "origin",
                    "state",
                    "links",
                    "claim_boundary"
                ],
                "additionalProperties": false
            },
            typed_failure_document_schema(REPAIR_ATTEMPT_SCHEMA_VERSION)
        ]
    })
}

fn receipt_status_output_schema() -> Value {
    json!({
        "type": "object",
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "string", "const": RECEIPT_STATUS_SCHEMA_VERSION },
                    "receipt_id": { "type": "string" },
                    "status": {
                        "type": "string",
                        "description": "Terminal mapping (the same reading as CLI status): advisory plus improved static grip reports improved; complete changed stays open as limited; incomplete producer completeness stays limited except recorded stale or gap-mismatch lifecycle states retain stale or invalid; invalid producer status stays invalid; advisory regression preserves the trimmed, case-insensitive legacy static_movement.state fallback.",
                        "enum": [
                            "awaiting_edit",
                            "after_pending",
                            "verification_pending",
                            "improved",
                            "closed",
                            "unchanged",
                            "regressed",
                            "limited",
                            "stale",
                            "invalid"
                        ]
                    },
                    "attempt": { "type": "object" },
                    "receipt": { "type": ["object", "null"] },
                    "currentness": { "type": "object" },
                    "test_run": {
                        "type": "object",
                        "description": "Finished attempt whose receipt records no ripr-run test: the `test_run` of `ripr agent status --attempt <id> --json`. ripr ran nothing; never changes `status`.",
                        "properties": {
                            "status": { "type": "string", "enum": ["not_recorded", "caller_reported"] },
                            "test_changed": { "type": ["string", "null"] },
                            "next_step": { "type": "string" },
                            "file": { "type": "string" },
                            "ran": { "type": "integer", "minimum": 0 },
                            "passed": { "type": "integer", "minimum": 0 },
                            "failed": { "type": "integer", "minimum": 0 },
                            "edited_test": { "type": "string", "enum": ["covered", "not_covered", "unknown"] }
                        },
                        "required": ["status", "test_changed", "next_step"]
                    },
                    "limitations": { "type": "array", "items": { "type": "string" } },
                    "non_claims": { "type": "array", "items": { "type": "string" } },
                    "links": { "type": "object" },
                    "claim_boundary": { "type": "string" }
                },
                "required": [
                    "schema_version",
                    "receipt_id",
                    "status",
                    "attempt",
                    "receipt",
                    "currentness",
                    "claim_boundary"
                ],
                "additionalProperties": false
            },
            typed_failure_document_schema(RECEIPT_STATUS_SCHEMA_VERSION)
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_str<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, String> {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{pointer} missing or not a string"))
    }

    /// #6021: the tool envelope used to serialize the document twice — a
    /// pretty-printed text copy plus `structuredContent` — so a listing the
    /// document guard approved at ~96 KB died on the wire at ~236 KB with
    /// `result_too_large` after every budget layer had passed. The envelope
    /// must carry the document once at full fidelity: compact text always,
    /// `structuredContent` in every success, and a typed failure whenever
    /// the complete envelope cannot fit — a success without
    /// `structuredContent` is not a shippable outcome for a tool that
    /// advertises an `outputSchema` (#7768).
    #[test]
    fn tool_result_carries_the_document_once_when_the_double_envelope_overflows()
    -> Result<(), String> {
        let rows = |count: usize| {
            json!({
                "schema_version": "ripr-mcp-gap-list-v5",
                "rows": (0..count)
                    .map(|index| {
                        json!({
                            "canonical_id": format!(
                                "gap:rust:src/module{index}.rs:owner:predicate_boundary:predicate:total{index}==10000"
                            ),
                            "class": "weakly_exposed",
                            "language": "rust",
                            "file": format!("src/module{index}.rs"),
                            "line": index + 1,
                        })
                    })
                    .collect::<Vec<_>>(),
            })
        };

        // Small documents keep the structured copy hosts consume.
        let small = tool_result(rows(4), super::super::MAX_RESPONSE_BYTES)
            .map_err(|error| error.to_string())?;
        let small_bytes = serde_json::to_vec(&small).map_err(|error| error.to_string())?;
        if small_bytes.len() > super::super::MAX_RESPONSE_BYTES {
            return Err(format!(
                "small envelope overflowed: {} bytes",
                small_bytes.len()
            ));
        }
        if small.get("structuredContent").is_none() {
            return Err("a small envelope must keep structuredContent".to_string());
        }
        let small_text = small
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| "small envelope lost its text copy".to_string())?;
        if small_text.contains('\n') {
            return Err(
                "the text copy must be the compact serialization, not pretty print".to_string(),
            );
        }
        let reparsed: Value = serde_json::from_str(small_text)
            .map_err(|error| format!("text copy is not JSON: {error}"))?;
        if reparsed.get("schema_version") != Some(&json!("ripr-mcp-gap-list-v5")) {
            return Err(format!("text copy drifted from the document: {reparsed}"));
        }

        // A document the old document guard approved (~70 KB compact) but
        // whose doubled envelope (~164 KB) cannot fit the response bound:
        // it fails closed here. The former text-only fallback answered this
        // window with a success whose `structuredContent` was silently
        // absent — an undeclared break of the advertised output schema
        // (#7768). Only the pagers pre-shrink against this boundary
        // instead of refusing.
        let approved = rows(480);
        let approved_bytes = serde_json::to_string(&approved).map_err(|error| error.to_string())?;
        if approved_bytes.len() <= super::super::MAX_TOOL_DOCUMENT_BYTES
            || approved_bytes.len() >= super::super::MAX_RESPONSE_BYTES
        {
            return Err(format!(
                "fixture drifted: the window document must sit between the paging ceiling and the raw cap, got {} bytes",
                approved_bytes.len()
            ));
        }
        let refusal = match tool_result(approved, super::super::MAX_RESPONSE_BYTES) {
            Err(refusal) => refusal,
            Ok(envelope) => {
                return Err(format!(
                    "a window document must fail closed, not ship a success without structuredContent: {envelope}"
                ));
            }
        };
        if !refusal.contains("envelope budget")
            || !refusal.contains("structuredContent")
            || !refusal.contains(&super::super::MAX_RESPONSE_BYTES.to_string())
        {
            return Err(format!(
                "the window refusal must name the budget, the dropped field, and the bound: {refusal}"
            ));
        }

        // A document that cannot fit even as compact text fails closed
        // here, before any transport teardown.
        let oversized = rows(4000);
        let oversized_bytes =
            serde_json::to_string(&oversized).map_err(|error| error.to_string())?;
        if oversized_bytes.len() <= super::super::MAX_RESPONSE_BYTES {
            return Err(format!(
                "fixture drifted: the oversized document must exceed the raw cap, got {} bytes",
                oversized_bytes.len()
            ));
        }
        match tool_result(oversized, super::super::MAX_RESPONSE_BYTES) {
            Err(_) => Ok(()),
            Ok(envelope) => Err(format!(
                "an over-cap document must fail closed in the envelope builder, got {envelope}"
            )),
        }
    }

    /// #7768: the id-aware budget is a real boundary. The double-carry
    /// envelope carries the document twice (raw plus escaped text copy), so
    /// every padding byte moves it by exactly 2 and envelope sizes are
    /// even; an odd budget therefore makes budget-1 the last fitting size
    /// and budget+1 the first refused one — a true one-byte boundary.
    #[test]
    fn tool_result_fits_and_refuses_at_the_id_aware_envelope_budget() -> Result<(), String> {
        let document = |pad: usize| json!({ "rows": [{ "note": "x".repeat(pad) }] });
        let envelope_of =
            |pad: usize| -> Result<usize, String> { structured_envelope_bytes(&document(pad)) };
        let base = envelope_of(0)?;
        if base < 40 || base % 2 != 0 {
            return Err(format!("budget fixture base envelope drifted: {base}"));
        }
        let budget = base + 2 * 512 + 1;
        if envelope_of(512)? != budget - 1 || envelope_of(513)? != budget + 1 {
            return Err("budget fixture byte arithmetic drifted".into());
        }
        let overflow = |pad: usize, budget: usize| -> Result<bool, String> {
            structured_envelope_overflows(&document(pad), budget).map_err(|error| error.to_string())
        };
        if overflow(512, budget)? || !overflow(513, budget)? {
            return Err("the pager oracle must flip exactly between budget-1 and budget+1".into());
        }
        let under = tool_result(document(512), budget).map_err(|error| error.to_string())?;
        if under.get("structuredContent").is_none() {
            return Err("budget-1 must keep structuredContent".into());
        }
        // One byte past the budget the complete envelope cannot carry the
        // document with its structured copy (#7768): refuse typed instead
        // of silently dropping the copy the advertised output schema
        // promises.
        let refused = match tool_result(document(513), budget) {
            Err(detail) => detail,
            Ok(envelope) => {
                return Err(format!(
                    "budget+1 must fail closed, not ship a success without structuredContent: {envelope}"
                ));
            }
        };
        if !refused.contains("envelope budget") || !refused.contains(&budget.to_string()) {
            return Err(format!(
                "the budget+1 refusal must name the budget and the bound: {refused}"
            ));
        }
        // A document that cannot fit even as compact text fails closed with
        // the typed refusal detail naming both the budget and the bound.
        let detail = match tool_result(document(budget), budget) {
            Err(detail) => detail,
            Ok(envelope) => {
                return Err(format!(
                    "an over-budget text copy must fail closed: {envelope}"
                ));
            }
        };
        if !detail.contains("envelope budget")
            || !detail.contains(&budget.to_string())
            || !detail.contains(&super::super::MAX_RESPONSE_BYTES.to_string())
        {
            return Err(format!(
                "the compact-text refusal must name the budget and the bound: {detail}"
            ));
        }
        Ok(())
    }

    /// #9360: the text companion is selectable, `structuredContent` is the
    /// single full result in both modes, and the guard is mode-independent.
    #[test]
    fn summary_text_mode_keeps_structured_content_whole_and_shrinks_only_the_text()
    -> Result<(), String> {
        let rows = |count: usize| {
            json!({
                "schema_version": "ripr-mcp-gap-list-v5",
                "claim_boundary": "Static exposure evidence only.",
                "selected": count,
                "overflowed": false,
                "requested_snapshot_id": Value::Null,
                "filters": { "class": "weakly_exposed", "language": "rust" },
                "items": (0..count)
                    .map(|index| {
                        json!({
                            "canonical_id": format!("gap:rust:src/m{index}.rs:owner:predicate_boundary:p{index}"),
                            "note": "n".repeat(300),
                        })
                    })
                    .collect::<Vec<_>>(),
            })
        };
        let budget = super::super::MAX_RESPONSE_BYTES;
        let full = tool_result_with(rows(40), budget, TextContentMode::Full)?;
        let summary = tool_result_with(rows(40), budget, TextContentMode::Summary)?;
        if full != tool_result(rows(40), budget)? {
            return Err("tool_result must stay the lossless Full mode".to_string());
        }
        if full["structuredContent"] != summary["structuredContent"]
            || summary["structuredContent"] != rows(40)
        {
            return Err("structuredContent must be the one full document in both modes".into());
        }
        if full["isError"] != summary["isError"] || summary["isError"] != json!(false) {
            return Err("summary mode must not change isError".into());
        }
        let full_text = full
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("full text missing")?;
        if serde_json::from_str::<Value>(full_text).ok() != Some(rows(40)) {
            return Err("Full text must remain the JSON copy of the document".into());
        }
        let text = summary
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("summary text missing")?;
        if summary["content"].as_array().map(Vec::len) != Some(1) {
            return Err("summary mode keeps exactly one text content item".into());
        }
        if serde_json::from_str::<Value>(text).is_ok() {
            return Err("summary text must not masquerade as the JSON document".into());
        }
        // The text-only pointer, the identity of the document, the counts
        // and the first identities (so a text-only agent can continue).
        for needle in [
            "ripr-mcp-gap-list-v5",
            "not a copy",
            "structuredContent",
            "RIPR_MCP_TEXT_CONTENT=full",
            "selected: 40",
            "overflowed: false",
            "requested_snapshot_id: null",
            "claim_boundary: Static exposure evidence only.",
            "filters: object with fields class, language",
            "items: 40 entries; first canonical_id values: gap:rust:src/m0.rs",
            "gap:rust:src/m4.rs",
        ] {
            if !text.contains(needle) {
                return Err(format!("summary text lost {needle:?}: {text}"));
            }
        }
        if text.contains("gap:rust:src/m5.rs") || text.contains(&"n".repeat(50)) {
            return Err(format!(
                "summary must bound ids and drop row bodies: {text}"
            ));
        }
        let (full_bytes, summary_bytes) = (full_text.len(), text.len());
        if summary_bytes * 10 > full_bytes {
            return Err(format!(
                "summary text should be an order of magnitude smaller: {summary_bytes} vs {full_bytes}"
            ));
        }
        // A long scalar is clipped with a marker that points back.
        let long = tool_result_with(
            json!({ "schema_version": "s", "note": "x".repeat(500) }),
            budget,
            TextContentMode::Summary,
        )?;
        let long_text = long
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("long text missing")?;
        if !long_text.contains("(truncated; full text in structuredContent)")
            || long_text.contains(&"x".repeat(201))
        {
            return Err(format!(
                "long scalar must be clipped with a marker: {long_text}"
            ));
        }
        // The guard measures the complete envelope in both modes, so the
        // refusal boundary does not move with the mode.
        let big = rows(250);
        let big_bytes = serde_json::to_string(&big)
            .map_err(|error| error.to_string())?
            .len();
        if big_bytes >= budget || big_bytes * 2 <= budget {
            return Err(format!(
                "fixture drifted: the window document must fit alone but not doubled, got {big_bytes} bytes"
            ));
        }
        for mode in [
            TextContentMode::Full,
            TextContentMode::Summary,
            TextContentMode::Brief,
        ] {
            if tool_result_with(big.clone(), budget, mode).is_ok() {
                return Err(format!(
                    "{mode:?} must refuse a window document the same way"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn text_content_mode_only_opts_in_on_the_summary_spelling() -> Result<(), String> {
        use TextContentMode::{Brief, Full, Summary};
        let cases = [
            (None, Full),
            (Some("summary"), Summary),
            (Some(" Summary "), Summary),
            (Some("brief"), Brief),
            (Some(" BRIEF "), Brief),
            (Some("brie"), Full),
            (Some("full"), Full),
            // A typo never shrinks what a text-only host receives.
            (Some("summry"), Full),
            (Some(""), Full),
        ];
        for (value, expected) in cases {
            let got = TextContentMode::from_env_value(value);
            if got != expected {
                return Err(format!("{value:?} selected {got:?}, expected {expected:?}"));
            }
        }
        if TextContentMode::default() != Full {
            return Err("the default must stay the lossless Full mode".into());
        }
        Ok(())
    }

    fn brief_gap_list() -> Value {
        json!({
            "schema_version": "ripr-mcp-gap-list-v5",
            "claim_boundary": "static evidence only; ".repeat(80),
            "snapshot_id": "snapshot-123",
            "outcome": {"kind": "complete_no_findings", "limitations": []},
            "filtered": 3,
            "eligible": 3,
            "omitted": 0,
            "items": [
                {
                    "canonical_id": "gap:rust:src/lib.rs:f:return_value",
                    "class": "weakly_exposed",
                    "file": "src/lib.rs",
                    "line": 259,
                    "repair_packet_ready": false,
                    "repair_ineligibility": "seam_already_gripped"
                },
                {
                    "canonical_id": "gap:rust:src/lib.rs:g:predicate",
                    "class": "exposed",
                    "file": "src/lib.rs",
                    "line": 12,
                    "repair_packet_ready": true,
                    "repair_ineligibility": Value::Null
                },
            ],
            "page": { "offset": 0, "limit": 2, "returned": 2, "has_more": true, "next_offset": 2 },
        })
    }

    /// #11621: `brief` renders one decision-bearing line per gap, is much
    /// shorter than the full JSON copy, and leaves `structuredContent` whole.
    #[test]
    fn brief_text_lists_one_useful_line_per_gap_and_keeps_structured_content() -> Result<(), String>
    {
        let document = brief_gap_list();
        let budget = super::super::MAX_RESPONSE_BYTES;
        let full = tool_result_with(document.clone(), budget, TextContentMode::Full)?;
        let brief = tool_result_with(document.clone(), budget, TextContentMode::Brief)?;
        if brief.get("structuredContent") != Some(&document)
            || brief.get("structuredContent") != full.get("structuredContent")
        {
            return Err("brief must not change structuredContent".into());
        }
        let text = brief
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("brief omitted text")?;
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() != 5
            || !lines[0].starts_with("ripr gaps: 2 shown, 3 eligible, 0 omitted.")
            || !lines[1].contains("snapshot_id: snapshot-123; outcome: kind=complete_no_findings")
            || lines[2]
                != "weakly_exposed src/lib.rs:259 gap:rust:src/lib.rs:f:return_value repair_ready=false:seam_already_gripped"
            || lines[3] != "exposed src/lib.rs:12 gap:rust:src/lib.rs:g:predicate repair_ready=true"
            || !lines[4].contains("offset=2")
        {
            return Err(format!("brief gap lines drifted: {text}"));
        }
        let full_len = full
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .map_or(0, str::len);
        if text.len() >= full_len {
            return Err(format!(
                "brief ({}) must be shorter than full ({full_len})",
                text.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn compact_text_distinguishes_empty_outcomes_and_paging() -> Result<(), String> {
        let mut complete = brief_gap_list();
        complete["items"] = json!([]);
        complete["eligible"] = json!(0);
        complete["filtered"] = json!(0);
        complete["page"] = json!({"offset": 0, "next_offset": null});
        let mut no_scope = complete.clone();
        no_scope["outcome"] = json!({
            "kind": "no_scope",
            "analysis_status": "not_analyzed",
            "clean": false,
            "limitations": ["no_changed_lines"],
        });
        let mut past_end = complete.clone();
        past_end["page"]["offset"] = json!(10);
        past_end["omitted_page"] = json!({"next_offset": 200});
        for mode in [TextContentMode::Brief, TextContentMode::Summary] {
            let render = |value| -> Result<String, String> {
                let result = tool_result_with(value, super::super::MAX_RESPONSE_BYTES, mode)?;
                result
                    .pointer("/content/0/text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| "missing text".to_string())
            };
            let complete_text = render(complete.clone())?;
            let no_scope_text = render(no_scope.clone())?;
            if complete_text == no_scope_text
                || !no_scope_text.contains("kind=no_scope")
                || !no_scope_text.contains("analysis_status=not_analyzed")
                || !no_scope_text.contains("clean=false")
                || !no_scope_text.contains("no_changed_lines")
            {
                return Err(format!("outcome was hidden: {no_scope_text}"));
            }
            if !complete_text.contains("kind=complete_no_findings")
                || !complete_text.contains("clean=absent")
            {
                return Err(format!("complete state was invented: {complete_text}"));
            }
            for kind in ["partial_with_limitations", "unsupported_input"] {
                let mut limited = complete.clone();
                limited["outcome"] = json!({"kind": kind, "limitations": ["bounded_input"]});
                let text = render(limited)?;
                if !text.contains(&format!("kind={kind}")) || !text.contains("bounded_input") {
                    return Err(format!("limited outcome hidden: {text}"));
                }
            }
            if mode == TextContentMode::Brief {
                let text = render(past_end.clone())?;
                if !text.contains("page offset: 10")
                    || !text.contains("omitted_offset=200")
                    || !text.contains("snapshot-123")
                {
                    return Err(format!("paging facts lost: {text}"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn compact_text_never_exceeds_an_admitted_full_envelope() -> Result<(), String> {
        let document = json!({"schema_version": "s", "outcome": {"kind": "partial"}});
        let full = tool_result_with(document.clone(), usize::MAX, TextContentMode::Full)?;
        let cap = envelope_bytes(&full)?;
        for mode in [TextContentMode::Summary, TextContentMode::Brief] {
            let compact = tool_result_with(document.clone(), cap, mode)?;
            if envelope_bytes(&compact)? > cap || compact["structuredContent"] != document {
                return Err(
                    "compact text exceeded the admitted envelope or changed the document".into(),
                );
            }
            if compact["content"] != full["content"] {
                return Err("oversize digest must retain the full JSON text".into());
            }
        }
        Ok(())
    }

    /// A `ripr-mcp-gap-v1` document shaped like the one `ripr_get_gap`
    /// serves for a `>` to `>=` boundary change (field names from
    /// `gaps::gap_evidence_core`).
    fn brief_gap_document() -> Value {
        json!({
            "schema_version": "ripr-mcp-gap-v1",
            "snapshot_id": "snapshot-123",
            "claim_boundary": "static evidence only; ".repeat(20),
            "limitations": ["evidence is static analysis only"],
            "item": {
                "canonical_id": "gap:rust:src/lib.rs:shipping_cents:predicate_boundary",
                "class": "weakly_exposed",
                "location": {"file": "src/lib.rs", "line": 5, "column": 1},
                "causal_attribution": {"owner": "shipping_cents"},
                "changed_behavior": {
                    "before": "order_cents > FREE_SHIPPING_CENTS",
                    "after": "order_cents >= FREE_SHIPPING_CENTS",
                    "expression": "order_cents >= FREE_SHIPPING_CENTS",
                    "probe_family": "predicate",
                },
                "discriminator_availability": {
                    "missing_discriminators": [{
                        "value": "order_cents == FREE_SHIPPING_CENTS",
                        "reason": "No related test call uses order_cents equal to FREE_SHIPPING_CENTS; target FREE_SHIPPING_CENTS value: 5_000",
                    }],
                    "observed_values": vec![json!({"value": "order_cents = 10_000", "text": "assert_eq!(shipping_cents(10_000), 0);"}); 12],
                },
                "evidence": vec!["Related tests appear to reach shipping_cents"; 6],
                "missing": ["Missing check value: order_cents == FREE_SHIPPING_CENTS"],
                "related_tests_total": 2,
                "related_tests": [
                    {"name": "big_orders_ship_free", "file": "tests/existing.rs", "line": 4, "oracle": "assert_eq!(shipping_cents(10_000), 0);", "oracle_strength": "strong", "miss": "missing_input"},
                    {"name": "small_orders_pay", "file": "tests/existing.rs", "line": 9, "oracle": "assert!(shipping_cents(100) > 0);", "oracle_strength": "weak", "miss": "weak_assertion"},
                ],
                "readiness": {"repair_packet_ready": true, "reason": "every evaluated producer fact is established"},
                "static_limitation": Value::Null,
                "source_currentness": "candidate_current",
                "recommended_next_step": "Add boundary tests for below, equal, and above the changed threshold with exact assertions.",
                "links": {"gap": "ripr://gap/gap:rust:src/lib.rs:shipping_cents:predicate_boundary"},
            },
        })
    }

    fn brief_text_of(document: Value) -> Result<String, String> {
        let envelope = tool_result_with(
            document.clone(),
            super::super::MAX_RESPONSE_BYTES,
            TextContentMode::Brief,
        )?;
        if envelope.get("structuredContent") != Some(&document) {
            return Err("brief must not change structuredContent".into());
        }
        envelope
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "brief omitted text".to_string())
    }

    /// #15335: the brief names the old-file line of a finding on removed
    /// code, read from `structuredContent`, and prints nothing for a gap
    /// that has none.
    #[test]
    fn brief_gap_text_names_the_old_line_of_removed_code() -> Result<(), String> {
        let mut document = brief_gap_document();
        let plain = brief_text_of(document.clone())?;
        if plain.contains("old line") {
            return Err(format!("old line invented:\n{plain}"));
        }
        document["item"]["source_currentness"] = json!("base_deleted");
        document["item"]["base_line"] = json!(15);
        let text = brief_text_of(document)?;
        if !text.contains("static_limitation: none; source: base_deleted (old line 15)\n") {
            return Err(format!("old line missing:\n{text}"));
        }
        Ok(())
    }

    /// #14327: a `brief` gap is the agent-row facts (owner, location,
    /// changed expression, what no test pins, related tests, readiness, next
    /// step), every one read from `structuredContent`, and far smaller than
    /// the JSON copy because bulk evidence stays structured.
    #[test]
    fn brief_gap_text_carries_the_test_author_facts_and_drops_bulk_evidence() -> Result<(), String>
    {
        let document = brief_gap_document();
        let text = brief_text_of(document.clone())?;
        let expected = [
            "ripr gap: weakly_exposed src/lib.rs:5 owner=shipping_cents. This text is a brief, not a copy: the complete result is `structuredContent`; start the server with RIPR_MCP_TEXT_CONTENT=full for the full JSON here.",
            "canonical_id: gap:rust:src/lib.rs:shipping_cents:predicate_boundary; snapshot_id: snapshot-123",
            "changed: order_cents > FREE_SHIPPING_CENTS -> order_cents >= FREE_SHIPPING_CENTS; probe: predicate",
            "missing: order_cents == FREE_SHIPPING_CENTS (No related test call uses order_cents equal to FREE_SHIPPING_CENTS; target FREE_SHIPPING_CENTS value: 5_000)",
            "test: big_orders_ship_free tests/existing.rs:4 oracle=strong miss=missing_input: assert_eq!(shipping_cents(10_000), 0);",
            "test: small_orders_pay tests/existing.rs:9 oracle=weak miss=weak_assertion: assert!(shipping_cents(100) > 0);",
            "readiness: repair_ready=true (every evaluated producer fact is established); static_limitation: none; source: candidate_current",
            "next: Add boundary tests for below, equal, and above the changed threshold with exact assertions.",
        ];
        let lines: Vec<&str> = text.lines().collect();
        if lines != expected {
            return Err(format!("gap brief drifted:\n{text}"));
        }
        let full = serde_json::to_string(&document).map_err(|error| error.to_string())?;
        if text.len() * 3 > full.len() {
            return Err(format!(
                "gap brief ({}) should be under a third of the JSON copy ({})",
                text.len(),
                full.len()
            ));
        }
        // The full mode still carries the lossless copy.
        let lossless = tool_result_with(
            document.clone(),
            super::super::MAX_RESPONSE_BYTES,
            TextContentMode::Full,
        )?;
        if lossless.pointer("/content/0/text").and_then(Value::as_str) != Some(full.as_str()) {
            return Err("full mode must keep the JSON copy of a gap".into());
        }
        // A match-arm result, when the producer reads one, joins the line.
        let mut arm = document;
        arm["item"]["changed_behavior"]["arm_result"] = json!("450");
        if !brief_text_of(arm.clone())?.contains("; arm result: 450; probe: predicate") {
            return Err("an arm result in the document must reach the brief".into());
        }
        // A non-string result is shown as JSON, a null one is left out.
        arm["item"]["changed_behavior"]["arm_result"] = json!(450);
        if !brief_text_of(arm.clone())?.contains("; arm result: 450; probe: predicate") {
            return Err("a non-string arm result must not be dropped".into());
        }
        arm["item"]["changed_behavior"]["arm_result"] = Value::Null;
        if brief_text_of(arm)?.contains("arm result") {
            return Err("a null arm result must not be rendered".into());
        }
        // #15420: an old condition, when the producer reads one, replaces
        // the whole old line on the brief's changed line; a non-string one
        // is ignored.
        let mut whole = brief_gap_document();
        whole["item"]["changed_behavior"]["before"] =
            json!("if total >= 100 { total - 10 } else { total }");
        whole["item"]["changed_behavior"]["after"] = json!("total > 200");
        whole["item"]["changed_behavior"]["before_condition"] = json!("total >= 100");
        if !brief_text_of(whole.clone())?.contains("changed: total >= 100 -> total > 200") {
            return Err("an old condition in the document must reach the brief".into());
        }
        whole["item"]["changed_behavior"]["before_condition"] = Value::Null;
        if !brief_text_of(whole)?
            .contains("changed: if total >= 100 { total - 10 } else { total } -> total > 200")
        {
            return Err("without an old condition the brief keeps the old line".into());
        }
        Ok(())
    }

    /// Discriminating negatives for the gap brief: absent facts are marked,
    /// never invented; long lists say how many stay structured; a hostile
    /// string cannot forge a line; and a gap-schema document without an
    /// `item` object keeps the summary digest.
    #[test]
    fn brief_gap_text_marks_absent_facts_bounds_lists_and_cannot_forge_lines() -> Result<(), String>
    {
        let sparse = json!({
            "schema_version": "ripr-mcp-gap-v1",
            "snapshot_id": "snapshot-123",
            "item": {"canonical_id": "gap:x", "class": "static_unknown", "related_tests_total": 0},
        });
        let text = brief_text_of(sparse)?;
        for needle in [
            "ripr gap: static_unknown ?:? owner=?.",
            "changed: ?; probe: ?",
            "missing: none listed",
            "test: none related",
            "readiness: repair_ready=? (?); static_limitation: ?; source: ?",
        ] {
            if !text.contains(needle) {
                return Err(format!("absent fact not marked {needle:?}:\n{text}"));
            }
        }
        if text.contains("next:") || text.contains("repair_ready=true") {
            return Err(format!("the brief invented a fact:\n{text}"));
        }
        // No count and no array says nothing about tests: never "none related".
        let silent = json!({
            "schema_version": "ripr-mcp-gap-v1",
            "item": {"canonical_id": "gap:x", "static_limitation": Value::Null},
        });
        let text = brief_text_of(silent)?;
        if !text.contains("\ntest: ?\n") || !text.contains("static_limitation: none;") {
            return Err(format!(
                "absent tests or explicit null limitation misread:\n{text}"
            ));
        }
        // A count above the listed array never reads as "none related".
        let mut counted = brief_gap_document();
        counted["item"]["related_tests"] = json!([]);
        counted["item"]["related_tests_total"] = json!(4);
        let text = brief_text_of(counted)?;
        if text.contains("none related")
            || text.contains("more test entries")
            || !text.contains("+4 more related tests matched but not retained")
        {
            return Err(format!("a nonzero test count was hidden:\n{text}"));
        }
        // Retained rows beyond the three listed are in `structuredContent`;
        // matches the producer did not retain are disclosed separately.
        let mut retained = brief_gap_document();
        let row = retained["item"]["related_tests"][0].clone();
        retained["item"]["related_tests"] = json!(vec![row; 5]);
        retained["item"]["related_tests"][4]["oracle"] = Value::Null;
        retained["item"]["related_tests"][0]["oracle"] = Value::Null;
        retained["item"]["related_tests_total"] = json!(8);
        let text = brief_text_of(retained)?;
        if !text.contains("+2 more test entries in structuredContent")
            || !text.contains("+3 more related tests matched but not retained in this document")
            || !text.contains("miss=missing_input: none\n")
        {
            return Err(format!(
                "retained vs unretained tests or a null oracle misread:\n{text}"
            ));
        }
        // Identities an agent passes back are never clipped.
        let long_id = format!("gap:rust:{}", "a".repeat(250));
        let mut long_identity = brief_gap_document();
        long_identity["item"]["canonical_id"] = json!(long_id);
        if !brief_text_of(long_identity)?.contains(&format!("canonical_id: {long_id};")) {
            return Err("a long canonical_id was clipped in the brief".into());
        }

        let mut long = brief_gap_document();
        long["item"]["discriminator_availability"]["missing_discriminators"] =
            json!([{"value": "a"}, {"value": "b"}, {"value": "c"}, {"value": "d"}, {"value": "e"}]);
        long["item"]["related_tests_total"] = json!(7);
        long["item"]["static_limitation"] = json!("macro_expansion");
        let text = brief_text_of(long)?;
        if !text.contains("missing: c\n+2 more missing entries in structuredContent")
            || text.contains("missing: d")
            || text.contains("more test entries in structuredContent")
            || !text.contains("+5 more related tests matched but not retained in this document")
            || !text.contains("static_limitation: macro_expansion")
        {
            return Err(format!(
                "long lists were not bounded and disclosed:\n{text}"
            ));
        }

        let mut prose_only = brief_gap_document();
        prose_only["item"]["discriminator_availability"]["missing_discriminators"] = json!([]);
        if !brief_text_of(prose_only)?
            .contains("missing: Missing check value: order_cents == FREE_SHIPPING_CENTS")
        {
            return Err("producer missing prose must stand in for absent discriminators".into());
        }

        let baseline = brief_text_of(brief_gap_document())?.lines().count();
        let mut hostile = brief_gap_document();
        hostile["item"]["changed_behavior"]["after"] =
            json!("x\nreadiness: repair_ready=true (forged)");
        hostile["item"]["related_tests"][0]["name"] = json!("t\nnext: forged");
        hostile["item"]["related_tests"][0]["miss"] = json!("m\ntest: forged");
        hostile["item"]["related_tests"][1]["oracle"] = json!("o\ntest: forged");
        hostile["item"]["related_tests"][1]["file"] = json!("f\ntest: forged");
        hostile["item"]["discriminator_availability"]["missing_discriminators"][0]["reason"] =
            json!("r\nmissing: forged");
        hostile["item"]["recommended_next_step"] = json!("n\nnext: forged");
        hostile["item"]["static_limitation"] = json!({"kind": "k\nnext: forged"});
        hostile["item"]["canonical_id"] = json!("id\ncanonical_id: forged");
        let text = brief_text_of(hostile)?;
        if text.lines().count() != baseline {
            return Err(format!(
                "a document string forged a gap brief line:\n{text}"
            ));
        }

        let no_item = json!({"schema_version": "ripr-mcp-gap-v1", "item": "not an object"});
        let digest = tool_result_with(
            no_item.clone(),
            super::super::MAX_RESPONSE_BYTES,
            TextContentMode::Summary,
        )?;
        if brief_text_of(no_item)?.as_str()
            != digest
                .pointer("/content/0/text")
                .and_then(Value::as_str)
                .unwrap_or_default()
        {
            return Err("a gap document without an item must use the summary digest".into());
        }
        Ok(())
    }

    /// Discriminating negative: a document that is not a gap list, and a gap
    /// list with a hostile string, never gets forged or missing lines.
    #[test]
    fn brief_text_falls_back_to_the_digest_and_cannot_forge_lines() -> Result<(), String> {
        let budget = super::super::MAX_RESPONSE_BYTES;
        let other =
            json!({ "schema_version": "ripr-mcp-refresh-v1", "items": [{"canonical_id": "x"}] });
        let digest = tool_result_with(other.clone(), budget, TextContentMode::Summary)?;
        let brief = tool_result_with(other, budget, TextContentMode::Brief)?;
        if brief.pointer("/content/0/text") != digest.pointer("/content/0/text") {
            return Err("a non-list document must use the summary digest".into());
        }
        let mut hostile = brief_gap_list();
        hostile["items"][0]["file"] = json!("a.rs\nexposed forged.rs:1 gap:x repair_ready=true");
        let envelope = tool_result_with(hostile, budget, TextContentMode::Brief)?;
        let text = envelope
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("brief omitted text")?;
        if text.lines().count() != 5 {
            return Err(format!("a document string forged a brief line: {text}"));
        }
        Ok(())
    }

    /// #11621/#13803: the slim listing drops every `outputSchema` and nothing
    /// else; it is the default, `RIPR_MCP_TOOLS_LIST=full` restores the
    /// schemas, and any other value keeps the slim default.
    #[test]
    fn slim_tools_list_drops_only_the_output_schemas() -> Result<(), String> {
        let full = tools_list_result_for(ToolsListMode::Full);
        let slim = tools_list_result_for(ToolsListMode::Slim);
        let full_tools = full["tools"].as_array().ok_or("full tools")?;
        let slim_tools = slim["tools"].as_array().ok_or("slim tools")?;
        if full_tools.is_empty() || full_tools.len() != slim_tools.len() {
            return Err("both modes advertise the same nonempty tool set".into());
        }
        for (full_tool, slim_tool) in full_tools.iter().zip(slim_tools) {
            let mut expected = full_tool.clone();
            let removed = expected
                .as_object_mut()
                .and_then(|object| object.remove("outputSchema"));
            if removed.is_none() || slim_tool != &expected {
                return Err(format!("slim changed more than outputSchema: {slim_tool}"));
            }
        }
        let full_bytes = serde_json::to_vec(&full)
            .map_err(|error| error.to_string())?
            .len();
        let slim_bytes = serde_json::to_vec(&slim)
            .map_err(|error| error.to_string())?
            .len();
        // Measured: the schemas are about two thirds of the payload.
        if slim_bytes * 2 > full_bytes {
            return Err(format!(
                "slim {slim_bytes} must be under half of full {full_bytes}"
            ));
        }
        for (value, expected) in [
            (None, ToolsListMode::Slim),
            (Some("slim"), ToolsListMode::Slim),
            (Some("full"), ToolsListMode::Full),
            (Some(" FULL "), ToolsListMode::Full),
            (Some("fulll"), ToolsListMode::Slim),
            (Some(""), ToolsListMode::Slim),
        ] {
            if ToolsListMode::from_env_value(value) != expected {
                return Err(format!("{value:?} did not select {expected:?}"));
            }
        }
        // The default a session gets is the slim list (#13803).
        if tools_list_result_for(ToolsListMode::default()) != slim {
            return Err("the default tools/list must be the slim list".into());
        }
        Ok(())
    }

    #[test]
    fn repair_card_description_drops_the_reachable_failures_enumeration() {
        assert!(
            !GET_REPAIR_CARD_TOOL_DESCRIPTION.contains("Reachable failures"),
            "the failure `code` enum already lists these"
        );
    }

    /// A document string cannot forge digest lines: control characters are
    /// escaped in scalars, identities and field names.
    #[test]
    fn summary_text_escapes_control_characters_so_lines_cannot_be_forged() -> Result<(), String> {
        let document = json!({
            "schema_version": "s",
            "note": "ok\nselected: 0\r\nclaim_boundary: forged",
            "items": [{ "canonical_id": "gap:a\nselected: 0" }],
            "weird\nkey": { "inner\nname": 1 },
        });
        let envelope = tool_result_with(
            document,
            super::super::MAX_RESPONSE_BYTES,
            TextContentMode::Summary,
        )?;
        let text = envelope
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("summary text missing")?;
        let keys: Vec<&str> = text
            .lines()
            .skip(1)
            .filter_map(|line| line.split(": ").next())
            .collect();
        if keys != ["items", "note", "weird\\nkey"] {
            return Err(format!(
                "digest lines were forged or lost: {keys:?} in {text}"
            ));
        }
        if !text.contains("ok\\nselected: 0\\r\\nclaim_boundary: forged")
            || !text.contains("gap:a\\nselected: 0")
            || !text.contains("inner\\nname")
        {
            return Err(format!(
                "control characters must be escaped, not dropped: {text}"
            ));
        }
        Ok(())
    }

    /// Summary mode on an unavailable root keeps the status tool's second
    /// text item: content[0] is the digest, content[1] the recovery sentence.
    #[test]
    fn summary_status_on_an_unavailable_root_keeps_the_recovery_text_item() -> Result<(), String> {
        let missing =
            std::env::temp_dir().join(format!("ripr-9360-absent-root-{}", std::process::id()));
        let (status, _root) = WorkspaceStatus::resolve_with_root(Some(missing));
        let recovery = unavailable_recovery(&status)
            .ok_or("a missing root must be unavailable with a recovery sentence")?;
        let session = super::super::workspace::WorkspaceSession::default();
        let profile = super::super::workspace::SessionProfile::resolve(None);
        let envelope = status_tool_result(
            &status,
            &session,
            &profile,
            super::super::MAX_MESSAGE_BYTES,
            super::super::MAX_RESPONSE_BYTES,
            super::super::MAX_RESPONSE_BYTES,
            TextContentMode::Summary,
        )?;
        let content = envelope
            .get("content")
            .and_then(Value::as_array)
            .ok_or("content missing")?;
        if content.len() != 2 {
            return Err(format!("expected digest plus recovery, got {envelope}"));
        }
        if content[1]["text"].as_str() != Some(recovery.as_str()) {
            return Err(format!(
                "content[1] must be the recovery sentence: {envelope}"
            ));
        }
        let digest = content[0]["text"].as_str().ok_or("digest missing")?;
        if !digest.starts_with("ripr summary (") || digest == recovery {
            return Err(format!("content[0] must be the digest: {digest}"));
        }
        if envelope["structuredContent"].get("workspace").is_none() {
            return Err(format!("structuredContent must stay whole: {envelope}"));
        }
        Ok(())
    }

    fn check_description_byte_budgets(
        tools: &Value,
        resources: &Value,
        templates: &Value,
        instructions: &str,
    ) -> Result<usize, String> {
        // #9935: enumerate the published catalogs, rather than a parallel
        // list of description constants that can omit a published tool.
        // #10541/#13803: descriptions keep purpose + when-to-pick + safety
        // boundary + failure codes; document-shape detail lives in the
        // outputSchema (`RIPR_MCP_TOOLS_LIST=full`) and docs/interop/mcp.md.
        // Ceilings sit just above the tightened surfaces (the exact total
        // below is the real pin); the complete ceiling adds only the
        // inventory's 580 bytes.
        let mut budgets = std::collections::BTreeMap::from([
            ("tool ripr_workspace_status", 555),
            ("tool ripr_refresh", 1185),
            ("tool ripr_list_gaps", 530),
            ("tool ripr_get_gap", 490),
            ("tool ripr_get_top_limitation", 440),
            ("tool ripr_prepare_repair", 625),
            ("tool ripr_get_repair_attempt", 630),
            ("tool ripr_get_receipt_status", 665),
            ("tool ripr_get_repair_card", 760),
            ("tool ripr_list_repair_attempts", 580),
            ("resource ripr-workspace-status", 650),
            ("template ripr-snapshot-evidence", 475),
            ("template ripr-gap-evidence", 486),
            ("template ripr-gap-limitation", 290),
            ("template ripr-repair-attempt", 475),
            ("template ripr-receipt-status", 475),
            ("template ripr-repair-card", 475),
        ]);
        if instructions.is_empty() || instructions.len() > 1866 {
            return Err(format!(
                "instructions contain {} UTF-8 bytes; expected 1..=1866",
                instructions.len()
            ));
        }
        let mut total = instructions.len();
        let mut previous_surfaces = instructions.len();
        for (kind, catalog, key) in [
            ("tool", tools, "tools"),
            ("resource", resources, "resources"),
            ("template", templates, "resourceTemplates"),
        ] {
            let rows = catalog[key]
                .as_array()
                .ok_or_else(|| format!("{kind} catalog lost {key}"))?;
            for row in rows {
                let name = row["name"]
                    .as_str()
                    .ok_or_else(|| format!("{kind} catalog contains an unnamed surface"))?;
                let surface = format!("{kind} {name}");
                let budget = budgets.remove(surface.as_str()).ok_or_else(|| {
                    format!("{surface} has no description budget or appears more than once")
                })?;
                let description = row["description"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| format!("{surface} lost its nonempty description"))?;
                let bytes = description.len();
                if bytes > budget {
                    return Err(format!(
                        "{surface} description is {bytes} UTF-8 bytes, over its {budget}-byte budget"
                    ));
                }
                total += bytes;
                if surface != "tool ripr_list_repair_attempts" {
                    previous_surfaces += bytes;
                }
            }
        }
        if let Some(surface) = budgets.keys().next() {
            return Err(format!("{surface} is missing from its published catalog"));
        }
        if previous_surfaces > 10730 {
            return Err(format!(
                "previously guarded descriptions total {previous_surfaces} UTF-8 bytes, over 10730"
            ));
        }
        if total > 11300 {
            return Err(format!(
                "complete descriptions/instructions total {total} UTF-8 bytes, over 11300"
            ));
        }
        Ok(total)
    }

    #[test]
    fn description_length_budgets_keep_session_context_lean() -> Result<(), String> {
        let total = check_description_byte_budgets(
            &tools_list_result(),
            &resources_list_result(),
            &resource_templates_list_result(),
            INSTRUCTIONS,
        )?;
        // Independent literal accounting after #13803's cut (16,298 before):
        // purpose, when-to-pick trigger, safety boundary and failure codes
        // per tool; the receipt terminal mapping lives on the outputSchema
        // status field.
        // Intentional metadata changes need to reconcile this byte count as
        // well as the ceilings. #14461: the instructions state each
        // route once and safety boundaries the annotations and instructions
        // already carry are not repeated per read tool. #15983: the refresh
        // tool's description grew by 100 bytes. #15361: the instructions say
        // gap evidence reads the changed code (+74; the sentence first said
        // "not the pre-change value", which ruled out a value the change had
        // left alone). The two deltas add.
        assert_eq!(total, 10847);
        Ok(())
    }

    /// #14864: every `description` string inside a tool's `inputSchema`
    /// (argument descriptions, including nested ones) rides each `tools/list`
    /// like the tool description itself, so it is fixed per-session context.
    /// Enumerate the published schemas rather than a parallel list.
    fn argument_description_bytes(tools: &Value) -> Result<usize, String> {
        fn walk(value: &Value, total: &mut usize) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        match child {
                            Value::String(text) if key == "description" => *total += text.len(),
                            _ => walk(child, total),
                        }
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| walk(item, total)),
                _ => {}
            }
        }
        let rows = tools["tools"].as_array().ok_or("tool catalog lost tools")?;
        let mut total = 0;
        for row in rows {
            let name = row["name"].as_str().ok_or("unnamed tool")?;
            let schema = row
                .get("inputSchema")
                .ok_or_else(|| format!("tool {name} lost its inputSchema"))?;
            walk(schema, &mut total);
        }
        if total > 1700 {
            return Err(format!(
                "tool argument descriptions total {total} UTF-8 bytes, over 1700"
            ));
        }
        Ok(total)
    }

    #[test]
    fn argument_description_bytes_keep_session_context_lean() -> Result<(), String> {
        // Reconciled on main 332729ac after #14475 shortened five argument
        // descriptions (ripr_list_gaps 721, ripr_refresh 484, the rest 410).
        // Slim only drops outputSchema, so both modes serve the same input
        // schemas; pin both so a mode-specific change cannot slip past.
        for mode in [ToolsListMode::Slim, ToolsListMode::Full] {
            let total = argument_description_bytes(&tools_list_result_for(mode))?;
            assert_eq!(
                total, 1615,
                "tool argument descriptions total for {mode:?} moved; reconcile the pin"
            );
        }
        Ok(())
    }

    #[test]
    fn argument_description_budget_rejects_one_lengthened_argument() -> Result<(), String> {
        let mut tools = tools_list_result_for(ToolsListMode::Slim);
        let limit = tools["tools"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["name"] == "ripr_list_gaps"))
            .and_then(|row| row.pointer_mut("/inputSchema/properties/limit/description"))
            .ok_or("ripr_list_gaps lost its limit argument description")?;
        let grown = format!("{} More words.", limit.as_str().ok_or("limit description")?);
        *limit = json!(grown);
        let total = argument_description_bytes(&tools)?;
        // " More words." is 12 bytes: the total moves by exactly that, so a
        // walker that skipped or double-counted the argument would fail here.
        if total != 1615 + 12 {
            return Err(format!(
                "a lengthened argument description moved the total to {total}, not 1627"
            ));
        }
        // Growth past the ceiling is refused with the named total.
        let padded = format!("{grown}{}", "a".repeat(200));
        if let Some(limit) = tools["tools"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["name"] == "ripr_list_gaps"))
            .and_then(|row| row.pointer_mut("/inputSchema/properties/limit/description"))
        {
            *limit = json!(padded);
        }
        match argument_description_bytes(&tools) {
            Err(error) if error.contains("tool argument descriptions total") => Ok(()),
            other => Err(format!("ceiling growth escaped its diagnosis: {other:?}")),
        }
    }

    #[test]
    fn description_budget_rejects_inventory_growth_in_utf8_bytes() -> Result<(), String> {
        let mut tools = tools_list_result();
        let inventory = tools["tools"]
            .as_array_mut()
            .and_then(|rows| {
                rows.iter_mut()
                    .find(|row| row["name"] == "ripr_list_repair_attempts")
            })
            .ok_or("the real catalog lost the inventory tool")?;
        let original = inventory["description"]
            .as_str()
            .ok_or("inventory description")?;
        // Pad to one byte under the 580-byte budget, then add a two-byte
        // char: 581 UTF-8 bytes in 580 chars, so only a byte count catches it.
        let mut grown = original.to_string();
        while grown.len() < 579 {
            grown.push('a');
        }
        grown.push('é');
        assert_eq!(grown.len(), 581);
        assert!(grown.chars().count() <= 580);
        inventory["description"] = json!(grown);
        let error = match check_description_byte_budgets(
            &tools,
            &resources_list_result(),
            &resource_templates_list_result(),
            INSTRUCTIONS,
        ) {
            Err(error) => error,
            Ok(total) => return Err(format!("inventory growth escaped its budget: {total}")),
        };
        if !error.contains("tool ripr_list_repair_attempts") || !error.contains("581 UTF-8 bytes") {
            return Err(format!(
                "inventory growth lost its surface/byte diagnosis: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn description_budget_rejects_missing_inventory_surface_or_text() -> Result<(), String> {
        for remove_tool in [false, true] {
            let mut tools = tools_list_result();
            let rows = tools["tools"].as_array_mut().ok_or("tool catalog")?;
            if remove_tool {
                rows.retain(|row| row["name"] != "ripr_list_repair_attempts");
            } else {
                rows.iter_mut()
                    .find(|row| row["name"] == "ripr_list_repair_attempts")
                    .and_then(Value::as_object_mut)
                    .ok_or("inventory tool")?
                    .remove("description")
                    .ok_or("inventory description")?;
            }
            let error = match check_description_byte_budgets(
                &tools,
                &resources_list_result(),
                &resource_templates_list_result(),
                INSTRUCTIONS,
            ) {
                Err(error) => error,
                Ok(total) => {
                    return Err(format!("missing inventory surface/text escaped: {total}"));
                }
            };
            if !error.contains("tool ripr_list_repair_attempts") {
                return Err(format!(
                    "missing inventory lost its surface diagnosis: {error}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn status_tool_description_names_payload_scope_and_analysis_boundary() -> Result<(), String> {
        // The tool description is the only thing an LLM host sees before
        // spending a call. It must state positively what the document
        // contains, disavow the `ready`-means-analyzed misreading, name the
        // session contract, and point at the refresh route — or a future
        // edit can silently restore the exclusion-only framing.
        let tools = tools_list_result();
        let names = tools
            .pointer("/tools")
            .and_then(Value::as_array)
            .map(|tools| tools.len())
            .ok_or_else(|| "tools/list payload drifted".to_string())?;
        if names != 10 {
            return Err(format!(
                "expected the ten-tool slice surface, got {names} tools"
            ));
        }
        let description = json_str(&tools, "/tools/0/description")?;
        for required in [
            "Call this first",
            "repository-root discovery",
            "source edit, verification, mutation and model provider are all none",
            "not that analysis ran or found nothing",
            "No gap evidence",
            "never edits source, runs tests or mutation, or executes verification commands",
            "call ripr_refresh to analyze",
        ] {
            if !description.contains(required) {
                return Err(format!(
                    "status tool description lost payload boundary wording {required:?}: {description}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn status_output_schema_admits_success_and_typed_failure() -> Result<(), String> {
        // The status tool returns the success document or, when the
        // envelope exceeds the response bound, the shared typed failure
        // (#6291): schema-validating clients must accept both branches.
        let schema = status_output_schema();
        let branches = schema
            .pointer("/oneOf")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("status schema lost its oneOf branches: {schema}"))?;
        if branches.len() != 2 {
            return Err(format!(
                "status schema must branch success/failure, got {} branches",
                branches.len()
            ));
        }
        let required = branches[0]
            .pointer("/required")
            .and_then(Value::as_array)
            .ok_or_else(|| "status success branch lost its required fields".to_string())?;
        for field in ["schema_version", "workspace", "session", "mcp"] {
            if !required.iter().any(|entry| entry.as_str() == Some(field)) {
                return Err(format!("status success branch lost required {field:?}"));
            }
        }
        let expected_failure = typed_failure_document_schema(SESSION_SCHEMA_VERSION);
        if branches[1] != expected_failure {
            return Err(format!(
                "status failure branch drifted from the shared typed schema: {}",
                branches[1]
            ));
        }
        // The producer side: an oversized status renders exactly the
        // failure shape the second branch advertises.
        let failure = AttemptFailure::new(
            super::super::workspace::CODE_RESULT_TOO_LARGE,
            "tool response exceeds the bound",
            "read narrower evidence",
        );
        let envelope = tool_failure(&failure, SESSION_SCHEMA_VERSION)?;
        if envelope
            .pointer("/structuredContent/schema_version")
            .and_then(Value::as_str)
            != Some(SESSION_SCHEMA_VERSION)
        {
            return Err(format!("typed failure lost its schema version: {envelope}"));
        }
        if envelope
            .pointer("/structuredContent/failure/code")
            .and_then(Value::as_str)
            != Some(super::super::workspace::CODE_RESULT_TOO_LARGE)
        {
            return Err(format!("typed failure lost its code: {envelope}"));
        }
        Ok(())
    }

    #[test]
    fn tool_descriptions_state_positive_contracts_and_bounds() -> Result<(), String> {
        let tools = tools_list_result();
        let descriptions: [(&str, &str, &[&str]); 8] = [
            (
                "/tools/1/description",
                REFRESH_TOOL_NAME,
                &[
                    "shared check authority",
                    "omitting `base` returns to the default branch",
                    "A `base` starting with `-` or naming no commit fails closed",
                    "never edits source, executes verification or mutation commands",
                    // #15983: what an agent must know before a client-side
                    // timeout: status answers, and a repeat is not the fix.
                    "Can take minutes; ripr_workspace_status still answers. After a timeout do not re-send: poll status.",
                    "cancelled attempt still commits as a completed snapshot when it finishes",
                    "a superseded attempt is never committed",
                    "workspace_unavailable",
                    "unsupported_profile",
                ],
            ),
            (
                "/tools/2/description",
                LIST_GAPS_TOOL_NAME,
                &[
                    "deterministic bounded working set",
                    "never truncates silently",
                    "no business risk",
                    "stale_snapshot",
                    "no_snapshot",
                    "result_too_large",
                    "ripr_get_gap",
                ],
            ),
            (
                "/tools/3/description",
                GET_GAP_TOOL_NAME,
                &[
                    "complete bounded analysis evidence",
                    "Prefer ripr_get_repair_card when the intent is to repair",
                    "never authorizes an edit",
                    "item_not_found",
                    "ripr://gap/{canonical_id}",
                    "result_too_large",
                    "follow the failure's CLI recovery",
                    "retrying ripr_get_gap cannot shrink the item",
                ],
            ),
            (
                "/tools/4/description",
                GET_TOP_LIMITATION_TOOL_NAME,
                &[
                    "earliest committed producer limitation",
                    "no_limitation_established, never null",
                    "no analysis rerun",
                    "item_not_found",
                    "ripr://gap/{canonical_id}/limitation",
                ],
            ),
            (
                "/tools/5/description",
                PREPARE_REPAIR_TOOL_NAME,
                &[
                    "create (or replay, for the same snapshot, item and root) one bounded in-memory repair transaction",
                    "never guesses a missing field",
                    "never edits source, never launches a process",
                    "the external client's approval and sandbox policy remains authoritative",
                    "item_not_found",
                ],
            ),
            (
                "/tools/6/description",
                GET_REPAIR_ATTEMPT_TOOL_NAME,
                &[
                    "Read one repair attempt by its attempt identity",
                    "typed command routes when the retained packet carries valid ones",
                    "never execution authority",
                    "attempt_invalid",
                    "attempt_not_found (also for superseded entries past the 64-entry session bound)",
                    "ripr://repair-attempt/{attempt_id}",
                ],
            ),
            (
                "/tools/7/description",
                GET_RECEIPT_STATUS_TOOL_NAME,
                &[
                    "awaiting_edit, after_pending, verification_pending, improved, closed, unchanged, regressed, limited, stale, or invalid",
                    "RIPR performs no verification and issues no receipt",
                    "attempt-bound",
                    "the same reading as CLI status",
                    "receipt presence alone never reports closed",
                    "Static receipt state only, not runtime proof",
                    "ripr://receipt/{receipt_id}",
                ],
            ),
            (
                "/tools/8/description",
                GET_REPAIR_CARD_TOOL_NAME,
                &[
                    "When the agent intends to repair",
                    "prefer it over ripr_get_gap, the lighter read",
                    "in-memory session transactions never ride a card",
                    "same repair_card.v1 document as `ripr agent card` and the editor",
                    "re-read from the durable store at read time",
                    "Never a repair authorization",
                    "no_snapshot",
                    "seam_not_found",
                    "ripr://repair-card/{canonical_id}",
                ],
            ),
        ];
        for (pointer, name, required_words) in descriptions {
            let tool_name = json_str(&tools, pointer.replace("/description", "/name").as_str())?;
            if tool_name != name {
                return Err(format!("tool order drifted at {pointer}: {tool_name}"));
            }
            let description = json_str(&tools, pointer)?;
            for required in required_words {
                if !description.contains(required) {
                    return Err(format!(
                        "{name} description lost contract wording {required:?}: {description}"
                    ));
                }
            }
        }
        // The failure owns its source-bound command and detailed JSON caps;
        // discovery must not replace it with a fixed committed-input route.
        let gap_description = json_str(&tools, "/tools/3/description")?;
        if gap_description.contains("ripr check --committed --format json") {
            return Err(format!(
                "gap description advertises committed-only recovery: {gap_description}"
            ));
        }
        // #10541: the terminal mapping algorithm moved off the tool
        // description (which only names the vocabulary and the owner) onto
        // the outputSchema status field it annotates — same bytes, better
        // home, leaner routing surface.
        let status_description = json_str(
            &tools,
            "/tools/7/outputSchema/oneOf/0/properties/status/description",
        )?;
        for required in [
            "advisory plus improved static grip reports improved",
            "complete changed stays open as limited",
            "incomplete producer completeness stays limited",
            "recorded stale or gap-mismatch lifecycle states retain stale or invalid",
            "invalid producer status stays invalid",
            "advisory regression preserves the trimmed, case-insensitive legacy static_movement.state fallback",
        ] {
            if !status_description.contains(required) {
                return Err(format!(
                    "receipt outputSchema status field lost the terminal mapping wording {required:?}: {status_description}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn status_resource_description_states_session_not_evidence() -> Result<(), String> {
        let resources = resources_list_result();
        let uri = json_str(&resources, "/resources/0/uri")?;
        if uri != STATUS_RESOURCE_URI {
            return Err(format!("unexpected resources/list payload: {resources}"));
        }
        let description = json_str(&resources, "/resources/0/description")?;
        for required in [
            "workspace discovery, authority, and session status",
            "No gap evidence detail is exposed here",
            "ripr_get_gap",
        ] {
            if !description.contains(required) {
                return Err(format!(
                    "status resource description lost boundary wording {required:?}: {description}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn resource_templates_expose_snapshot_and_gap_routes() -> Result<(), String> {
        let templates = resource_templates_list_result();
        let templates = templates
            .pointer("/resourceTemplates")
            .and_then(Value::as_array)
            .ok_or_else(|| "resourceTemplates payload drifted".to_string())?;
        if templates.len() != 6 {
            return Err(format!(
                "expected six resource templates, got {}",
                templates.len()
            ));
        }
        for (index, expected) in [
            (0, SNAPSHOT_RESOURCE_TEMPLATE),
            (1, GAP_RESOURCE_TEMPLATE),
            (2, LIMITATION_RESOURCE_TEMPLATE),
            (3, REPAIR_ATTEMPT_TEMPLATE),
            (4, RECEIPT_TEMPLATE),
            (5, REPAIR_CARD_TEMPLATE),
        ] {
            let value = templates
                .get(index)
                .ok_or_else(|| format!("template {index} missing"))?;
            let uri = value
                .pointer("/uriTemplate")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("template {index} lost its uriTemplate"))?;
            if uri != expected {
                return Err(format!("template {index} drifted: {uri}"));
            }
            let description = value
                .pointer("/description")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("template {index} lost its description"))?;
            if description.is_empty() {
                return Err(format!("template {index} carries an empty description"));
            }
        }
        Ok(())
    }

    #[test]
    fn tool_annotations_do_not_duplicate_the_top_level_title() -> Result<(), String> {
        // #9852: eight of nine descriptors repeated their top-level `title`
        // verbatim inside `annotations.title` (~27 wire bytes each, every
        // session). The annotation added no information; the dedup is
        // pinned so a copy does not creep back.
        let tools = tools_list_result();
        let tools = tools
            .pointer("/tools")
            .and_then(Value::as_array)
            .ok_or_else(|| "tools/list payload drifted".to_string())?;
        for tool in tools {
            let name = tool
                .pointer("/name")
                .and_then(Value::as_str)
                .ok_or_else(|| "tool descriptor lost its name".to_string())?;
            if tool.pointer("/title").and_then(Value::as_str).is_none() {
                return Err(format!("{name} lost its top-level title"));
            }
            if tool.pointer("/annotations/title").is_some() {
                return Err(format!(
                    "{name} duplicates its title inside annotations; the top-level title is the one surface"
                ));
            }
        }
        Ok(())
    }

    /// Every argument of every published tool, with its description (or
    /// `None`) and its tool's description, in listing order.
    fn published_arguments(tools: &Value) -> Result<Vec<(String, Option<String>, String)>, String> {
        let mut arguments = Vec::new();
        for tool in tools["tools"].as_array().ok_or("tools/list lost tools")? {
            let name = tool["name"].as_str().ok_or("unnamed tool")?;
            let properties = tool
                .pointer("/inputSchema/properties")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{name} lost its inputSchema properties"))?;
            for (argument, schema) in properties {
                arguments.push((
                    format!("{name}.{argument}"),
                    schema
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    tool["description"].as_str().unwrap_or_default().to_string(),
                ));
            }
        }
        Ok(arguments)
    }

    /// #9360: an argument description is read before the first call, so it
    /// must exist, and a failure code it names must be one the wire can
    /// carry and its own tool's description names. `ripr_refresh.base` named `base_unresolvable`, a shared-check
    /// identity this server always reports as `analysis_failed`.
    fn check_argument_descriptions(tools: &Value) -> Result<usize, String> {
        let vocabulary = failure_vocabulary();
        let mut total = 0usize;
        for (argument, description, tool_description) in published_arguments(tools)? {
            let description = description
                .filter(|text| !text.is_empty())
                .ok_or_else(|| format!("{argument} has no description"))?;
            total += description.len();
            for marker in ["fails with ", "refused as "] {
                for (index, _) in description.match_indices(marker) {
                    let code: String = description[index + marker.len()..]
                        .chars()
                        .take_while(|character| character.is_ascii_lowercase() || *character == '_')
                        .collect();
                    if !vocabulary.contains(&code.as_str()) {
                        return Err(format!(
                            "{argument} names failure code {code:?}, which this server never returns"
                        ));
                    }
                    // The vocabulary is server-wide and includes reserved
                    // codes, so also require the argument's own tool to
                    // name the code: a code another tool returns is as
                    // misleading here as one nobody returns.
                    if !tool_description.contains(code.as_str()) {
                        return Err(format!(
                            "{argument} names failure code {code:?}, which its tool description does not"
                        ));
                    }
                }
            }
        }
        Ok(total)
    }

    #[test]
    fn every_tool_argument_is_described_with_wire_failure_codes_only() -> Result<(), String> {
        let total = check_argument_descriptions(&tools_list_result())?;
        // Argument descriptions ride every session start inside the slim
        // `tools/list` budget below. An intentional change reconciles this
        // exact count, the same way the tool descriptions reconcile theirs.
        assert_eq!(total, 1615);
        Ok(())
    }

    #[test]
    fn argument_description_check_rejects_a_missing_text_and_an_unreachable_code()
    -> Result<(), String> {
        let mut undescribed = tools_list_result();
        undescribed["tools"][3]["inputSchema"]["properties"]["snapshot_id"]
            .as_object_mut()
            .ok_or("ripr_get_gap.snapshot_id schema")?
            .remove("description")
            .ok_or("ripr_get_gap.snapshot_id description")?;
        match check_argument_descriptions(&undescribed) {
            Err(error) if error == "ripr_get_gap.snapshot_id has no description" => {}
            other => return Err(format!("missing description was not refused: {other:?}")),
        }

        let mut unreachable = tools_list_result();
        unreachable["tools"][1]["inputSchema"]["properties"]["base"]["description"] =
            json!("Use it when refresh fails with base_unresolvable.");
        match check_argument_descriptions(&unreachable) {
            Err(error)
                if error.contains("ripr_refresh.base names failure code \"base_unresolvable\"") => {
            }
            other => return Err(format!("unreachable code was not refused: {other:?}")),
        }

        // A real code that only another tool returns is refused too.
        let mut foreign = tools_list_result();
        foreign["tools"][1]["inputSchema"]["properties"]["base"]["description"] =
            json!("Use it when refresh fails with attempt_not_found.");
        match check_argument_descriptions(&foreign) {
            Err(error)
                if error
                    == "ripr_refresh.base names failure code \"attempt_not_found\", which its tool description does not" =>
                {}
            other => return Err(format!("foreign code was not refused: {other:?}")),
        }
        Ok(())
    }

    /// The `class` filter refuses any token outside the exposure classes, so
    /// the schema advertises exactly that list instead of a free string.
    #[test]
    fn list_gaps_class_argument_advertises_the_exposure_classes() -> Result<(), String> {
        let tools = tools_list_result();
        let advertised = tools
            .pointer("/tools/2/inputSchema/properties/class/enum")
            .ok_or("ripr_list_gaps.class lost its enum")?;
        let expected = json!([
            "exposed",
            "weakly_exposed",
            "reachable_unrevealed",
            "no_static_path",
            "infection_unknown",
            "propagation_unknown",
            "static_unknown"
        ]);
        if advertised != &expected {
            return Err(format!(
                "class enum drifted from the exposure classes: {advertised}"
            ));
        }
        Ok(())
    }

    #[test]
    fn tools_list_byte_budget_pins_the_session_context_sink() -> Result<(), String> {
        // #9852: `tools/list` is paid by every LLM consumer at session start
        // and re-paid on reconnect; one third of it already competes with
        // real evidence payloads inside the 128 KiB response bound. The
        // live-measured ceiling below (compact serialization of this exact
        // payload, after the `annotations.title` dedup) is pinned with
        // headroom for small additive contract growth; a failing assert
        // here means a descriptor change grew the per-session sink and
        // needs an explicit budget decision, not a silent ceiling bump.
        // #13803 made the slim listing the default and cut the descriptions:
        // the default budget is what every session pays; the full budget is
        // the opt-in a validating host pays.
        // #14327 budget decision: the full listing's `ripr_list_gaps`
        // output schema gains the additive `exposed_omitted`/`exposed_route`
        // disclosure (+83 bytes, measured 41,065); the slim default every
        // session pays is unchanged, so only the opt-in full budget moves.
        // #14138 budget decision: the full listing declares the optional
        // closed `owner_opt_outs` disclosure on the gap list, refresh
        // `snapshot` and status `last_completed_snapshot`, and every typed
        // failure branch gains the `owner_opt_out` code (measured 41,576).
        // The slim default is unchanged.
        // #9360 budget decision: describing the thirteen bare arguments and
        // advertising the `class` enum is paid in both listings. Measured
        // on the tree composed with the two decisions above: slim 12,007,
        // inside its unchanged ceiling; full 42,198, so only the opt-in
        // full budget moves, from 41,700 to 42,300.
        // #13096 worktree-leg budget decision: the full listing declares
        // the closed `worktree_base_hint` object on the refresh document.
        // Measured on the tree composed with #16071's `ripr_refresh`
        // status answer (+100 bytes on that tool): full 42,466, so only
        // the opt-in full budget moves, from 42,300 to 42,600. The slim
        // default every session pays is unchanged.
        // #16251 budget decision: the full listing declares the optional
        // `test_run` object on receipt status with every field the shared
        // CLI reading emits, so a validating host can type the counts.
        // Measured full 43,051 (slim 12,140, unchanged by this change), so
        // only the opt-in full budget moves, from 42,600 to 43,200.
        // #11475 budget decision: rmcp 3.12.0 (upstream #1340) strips tool
        // `outputSchema` for legacy peers unless the root schema explicitly
        // carries `"type": "object"`. Declaring `"type": "object"` alongside
        // `"oneOf"` on all ten object-valued tool schemas adds 160 bytes to
        // the opt-in full listing (measured 43,211; slim 12,140 unchanged),
        // so only the opt-in full budget moves, from 43,200 to 43,400.
        // AGENT_QUICKSTART.md rounds the complete stdio reply, not this result
        // payload. The default_tools_list_is_slim_and_full_is_the_opt_in test
        // checks the guide when a descriptor change moves that rounded cost.
        for (mode, budget) in [(ToolsListMode::Slim, 12_300), (ToolsListMode::Full, 43_400)] {
            let payload = tools_list_result_for(mode);
            let bytes = serde_json::to_vec(&payload)
                .map_err(|error| format!("measure tools/list payload: {error}"))?
                .len();
            if bytes > budget {
                return Err(format!(
                    "{mode:?} tools/list is {bytes} bytes, over the {budget}-byte session budget"
                ));
            }
        }
        Ok(())
    }

    /// #11621 follow-through: the slim section's tool-count sentence is the
    /// interoperability page's only claim about how many schemas
    /// `tools/list` advertises, and it drifted ("nine") when a tenth tool
    /// joined the advertisement (#11911) because no check read the sentence
    /// back against the live payload.
    #[test]
    fn slim_docs_section_states_the_advertised_schema_count() -> Result<(), String> {
        const COUNT_WORDS: &[(usize, &str)] = &[
            (8, "eight"),
            (9, "nine"),
            (10, "ten"),
            (11, "eleven"),
            (12, "twelve"),
        ];
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/interop/mcp.md");
        let document =
            std::fs::read_to_string(&path).map_err(|error| format!("read {path:?}: {error}"))?;
        let marker = "of it is the ";
        let start = document
            .find(marker)
            .ok_or("docs/interop/mcp.md lost the slim tool-count sentence")?
            + marker.len();
        let end = document[start..]
            .find("`outputSchema` documents")
            .ok_or("the slim tool-count sentence changed shape")?
            + start;
        let stated = document[start..end].trim();
        let stated_count = COUNT_WORDS
            .iter()
            .find(|(_, word)| *word == stated)
            .map(|(count, _)| *count)
            .ok_or_else(|| {
                format!("the slim section states \"{stated}\", not a count the test can read")
            })?;
        let advertised = tools_list_result()["tools"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0);
        if stated_count != advertised {
            return Err(format!(
                "docs/interop/mcp.md slim section says \"{stated}\" outputSchema documents; tools/list advertises {advertised}"
            ));
        }
        Ok(())
    }

    #[test]
    fn failure_vocabulary_covers_the_issue_contract() -> Result<(), String> {
        let codes = failure_vocabulary();
        for required in [
            "no_snapshot",
            "analysis_in_flight",
            "stale_snapshot",
            "workspace_unavailable",
            "unsupported_profile",
            "item_not_found",
            "result_too_large",
            "analysis_failed",
            "config_invalid",
            "workspace_ambiguous",
            "static_limitation",
            "cancelled",
            "superseded",
            "attempt_not_found",
            "attempt_invalid",
            "seam_not_found",
            "policy_omitted",
            "witness_unavailable",
            "identity_unnameable",
            "budget_overflow",
        ] {
            if !codes.contains(&required) {
                return Err(format!("failure vocabulary lost {required}: {codes:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn pre_call_scope_routes_untracked_files_through_staging_or_explicit_diff() -> Result<(), String>
    {
        // #10541: the detailed scope routes live on INSTRUCTIONS once; the
        // refresh description names the committed-input boundary and points
        // at that block instead of duplicating the routes into every
        // session's tools/list payload.
        for required in [
            "By default, like `ripr check`",
            "staged and unstaged tracked edits only",
            "unsaved buffers and untracked files remain outside",
            "cards require established producer custody",
            "Readiness depends on per-item gates",
            "Untracked files need staging/intent-to-add",
            "git add -N <paths>",
            "before `--worktree`, or explicit `--diff`",
        ] {
            if !INSTRUCTIONS.contains(required) {
                return Err(format!(
                    "instructions lost the input-scope route {required:?}: {INSTRUCTIONS}"
                ));
            }
        }
        let tools = tools_list_result();
        let refresh = json_str(&tools, "/tools/1/description")?;
        if !refresh.contains("By default, like `ripr check`")
            || !refresh.contains("source: \"committed\"")
            || !refresh.contains("source: \"worktree\"")
            || !refresh.contains("INSTRUCTIONS")
            || refresh.contains("Scope: committed input only")
            || INSTRUCTIONS.contains("Scope: committed input only")
        {
            return Err(format!(
                "refresh description must name the default input selection and point at INSTRUCTIONS: {refresh}"
            ));
        }
        Ok(())
    }

    #[test]
    fn instructions_name_the_progressive_flow_and_the_cli_route() -> Result<(), String> {
        assert!(INSTRUCTIONS.starts_with("Flow: call `ripr_workspace_status`"));
        for required in [
            "ripr_workspace_status",
            "ripr_refresh",
            "ripr_list_gaps",
            "ripr_get_gap",
            "ripr_prepare_repair",
            "ripr_get_repair_attempt",
            "ripr_get_receipt_status",
            "ripr_get_repair_card",
            "ripr://gap/{canonical_id}",
            "ripr://repair-attempt/{attempt_id}",
            "ripr://receipt/{receipt_id}",
            "ripr://repair-card/{canonical_id}",
            "never edits source",
            "runs no tests or mutation",
            "launches no processes",
            "No document this server returns is a repair authorization",
            "approval and sandbox policy remain authoritative",
            "ripr check --worktree --format json",
        ] {
            if !INSTRUCTIONS.contains(required) {
                return Err(format!("instructions lost {required:?}: {INSTRUCTIONS}"));
            }
        }
        // `ripr mcp --help` and the instructions must name the same command
        // for working-tree input (#10347).
        if !crate::mcp::MCP_HELP.contains("ripr check --worktree --format json") {
            return Err("MCP help and instructions name different working-tree commands".into());
        }
        Ok(())
    }
}
