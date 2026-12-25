//! Typed bounded component-outcome records for the LSP analysis pipeline
//! (#1997, RIPR-SPEC-0141).
//!
//! Every optional analysis component that can fail or degrade independently
//! of the diff analysis records one [`ComponentOutcome`] on the committed
//! [`super::state::AnalysisSnapshot`]. The snapshot is the single typed
//! authority: diagnostics severity policy, hover, code actions, standard
//! work-done progress, `ripr/analysisStatus`, and workspace status all read
//! the same records, so no degradation is reported only through process
//! stderr (the pre-#1997 hidden-stderr fallback).
//!
//! Vocabulary rules:
//!
//! - component states are the closed set `complete | unavailable | limited |
//!   failed | cancelled | deferred`; a degraded component (`limited` or
//!   `failed`) makes the shared run status `limited` via
//!   [`super::diagnostics::derive_run_status`] — never a silent `full`;
//! - messages are normalized, path-redacted, and size-bounded by
//!   [`bounded_message`] before they can reach any client surface;
//! - `findings_trustworthy` states explicitly whether ordinary diff-scoped
//!   findings remain usable evidence under the degradation; nothing about a
//!   degraded optional component downgrades the findings themselves.

use super::client_features::ClientFeatureProfile;

/// The VS Code palette command the stored recovery routes name. It exists
/// only when the client explicitly advertised it in `riprEditor.commands`
/// (#9895, RIPR-SPEC-0129/0143: absence never implies support).
pub(super) const EDITOR_REFRESH_COMMAND: &str = "ripr.refreshDiagnostics";

/// The route every other client can act on: the server-executed refresh
/// command registered in `executeCommandProvider` for all clients.
const SERVER_REFRESH_ROUTE: &str = "ripr.refresh (workspace/executeCommand)";

/// How a marker, hover or message names the full refresh: the palette title
/// VS Code shows, then the command every other client can execute. A command
/// id alone is not something a VS Code user can type into the palette. A macro
/// so `const` sentences can compose it with `concat!`.
macro_rules! refresh_action {
    () => {
        "\"ripr: Refresh Full Analysis\" (LSP command `ripr.refresh`)"
    };
}
pub(super) use refresh_action;

/// The palette title of [`EDITOR_REFRESH_COMMAND`] (editors/vscode/package.json).
const EDITOR_REFRESH_TITLE: &str = "\"ripr: Refresh Full Analysis\"";

/// One optional analysis component whose outcome is recorded per refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum AnalysisComponent {
    Diff,
    SeamInventory,
    GapLedger,
    CausalProjection,
    Cache,
    // NOTE (RIPR-SPEC-0141): `report` is deferred spec vocabulary and
    // intentionally absent from the code until a real producer exists —
    // out-of-scope projection suppression is disclosed typed via
    // `out_of_scope_test_file_findings`, not a fabricated report outcome.
}

impl AnalysisComponent {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Diff => "diff",
            Self::SeamInventory => "seam_inventory",
            Self::GapLedger => "gap_ledger",
            Self::CausalProjection => "causal_projection",
            Self::Cache => "cache",
        }
    }
}

/// Closed outcome-state vocabulary for one component (RIPR-SPEC-0141).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ComponentState {
    Complete,
    Unavailable,
    Limited,
    Failed,
    // NOTE (RIPR-SPEC-0141): `cancelled` is deferred spec vocabulary and
    // intentionally absent from the code until a real producer exists — a
    // cancelled attempt never commits a snapshot, so no producer constructs
    // this state today.
    Deferred,
}

impl ComponentState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Unavailable => "unavailable",
            Self::Limited => "limited",
            Self::Failed => "failed",
            Self::Deferred => "deferred",
        }
    }
}

/// The typed, bounded record of one component's outcome for one snapshot.
#[derive(Clone, Debug)]
pub(super) struct ComponentOutcome {
    pub(super) component: AnalysisComponent,
    pub(super) state: ComponentState,
    /// Stable machine-readable code for the specific outcome (for example
    /// `seam_inventory_failed`, `stale_artifact`). `None` for a plain
    /// `complete` outcome.
    pub(super) kind: Option<&'static str>,
    /// Bounded, path-redacted, single-line detail. `None` when the outcome
    /// needs no explanation beyond `component`/`state`/`kind`.
    pub(super) message: Option<String>,
    /// Whether ordinary diff-scoped findings remain trustworthy evidence
    /// under this outcome. Recorded explicitly so no consumer has to guess.
    pub(super) findings_trustworthy: bool,
    /// The safe recovery action a client may name to the user.
    pub(super) recovery: Option<&'static str>,
}

impl ComponentOutcome {
    pub(super) fn complete(component: AnalysisComponent) -> Self {
        Self {
            component,
            state: ComponentState::Complete,
            kind: None,
            message: None,
            findings_trustworthy: true,
            recovery: None,
        }
    }

    /// The component did not run for a named, repairable configuration
    /// reason (#6001): a normal, non-degraded `unavailable` state, but
    /// the wire names the switch that enables the component and the message
    /// names the blocking condition, instead of a bare `recovery: null` no
    /// agent consumer can act on.
    pub(super) fn unavailable_recoverable(
        component: AnalysisComponent,
        kind: &'static str,
        message: impl Into<String>,
        recovery: &'static str,
    ) -> Self {
        Self {
            component,
            state: ComponentState::Unavailable,
            kind: Some(kind),
            message: Some(bounded_message(&message.into())),
            findings_trustworthy: true,
            recovery: Some(recovery),
        }
    }

    /// The component was intentionally deferred to a later, explicit run
    /// (RIPR-SPEC-0105 seams deferral). Deferred is disclosed but not a
    /// degradation: it must not warn on every interactive refresh.
    pub(super) fn deferred(
        component: AnalysisComponent,
        kind: &'static str,
        recovery: &'static str,
    ) -> Self {
        Self {
            component,
            state: ComponentState::Deferred,
            kind: Some(kind),
            message: None,
            findings_trustworthy: true,
            recovery: Some(recovery),
        }
    }

    /// The component produced partial evidence; ordinary findings remain
    /// trustworthy unless the caller says otherwise.
    pub(super) fn limited(
        component: AnalysisComponent,
        kind: &'static str,
        message: impl Into<String>,
        findings_trustworthy: bool,
        recovery: &'static str,
    ) -> Self {
        Self {
            component,
            state: ComponentState::Limited,
            kind: Some(kind),
            message: Some(bounded_message(&message.into())),
            findings_trustworthy,
            recovery: Some(recovery),
        }
    }

    /// The component failed; ordinary findings remain trustworthy unless the
    /// caller says otherwise. The message is bounded and path-redacted at
    /// construction so no surface can leak unbounded error text.
    pub(super) fn failed(
        component: AnalysisComponent,
        kind: &'static str,
        message: impl Into<String>,
        findings_trustworthy: bool,
        recovery: &'static str,
    ) -> Self {
        Self {
            component,
            state: ComponentState::Failed,
            kind: Some(kind),
            message: Some(bounded_message(&message.into())),
            findings_trustworthy,
            recovery: Some(recovery),
        }
    }

    /// True when the component degraded the run (`limited` or `failed`).
    /// `unavailable`, `deferred`, `cancelled`, and `complete` are disclosed
    /// states, not degradations.
    pub(super) fn is_degraded(&self) -> bool {
        matches!(self.state, ComponentState::Limited | ComponentState::Failed)
    }

    /// One concise, single-line client-facing summary of the degraded
    /// outcome, naming the recovery route without overclaiming.
    pub(super) fn log_summary(&self, client: &ClientFeatureProfile) -> String {
        let kind = self.kind.unwrap_or(self.state.as_str());
        let detail = self
            .message
            .as_deref()
            .map(|message| format!(": {message}"))
            .unwrap_or_default();
        let recovery = self
            .recovery_for_client(client)
            .map(|recovery| format!(" — recovery: {recovery}"))
            .unwrap_or_default();
        format!(
            "{} {} ({kind}){detail}{recovery}",
            self.component.as_str(),
            self.state.as_str()
        )
    }

    /// The recovery route as this client can act on it (#9895). The stored
    /// route names `ripr.refreshDiagnostics`, a VS Code command that only
    /// exists when the client explicitly advertised it in its
    /// `riprEditor.commands` list; such a client is told the palette title,
    /// because the id is not something the palette finds. A version-only, empty-commands or
    /// unrelated-commands block does not qualify. Every other LSP client is
    /// pointed at the server-executed `ripr.refresh` command instead, which
    /// the server registers for all clients. Capability absence never implies
    /// support, so a pre-initialize or malformed-block profile gets the
    /// generic route.
    fn recovery_for_client(&self, client: &ClientFeatureProfile) -> Option<String> {
        let recovery = self.recovery?;
        if client.supports_client_command(EDITOR_REFRESH_COMMAND) {
            return Some(recovery.replace(EDITOR_REFRESH_COMMAND, EDITOR_REFRESH_TITLE));
        }
        Some(recovery.replace(EDITOR_REFRESH_COMMAND, SERVER_REFRESH_ROUTE))
    }

    /// The typed payload exposed through `ripr/analysisStatus` (and embedded
    /// in workspace status). `snapshot_identity` binds the record to the
    /// snapshot/input identity that produced it.
    pub(super) fn status_payload(
        &self,
        snapshot_identity: Option<&str>,
        client: &ClientFeatureProfile,
    ) -> serde_json::Value {
        serde_json::json!({
            "component": self.component.as_str(),
            "state": self.state.as_str(),
            "kind": self.kind,
            "message": self.message,
            "findings_trustworthy": self.findings_trustworthy,
            "recovery": self.recovery_for_client(client),
            "snapshot_identity": snapshot_identity,
        })
    }

    /// The stable dedup fragment for this outcome: identical degradations on
    /// consecutive refreshes produce an identical fragment, which the backend
    /// uses to emit at most one warning per distinct degradation (#1997).
    /// The bounded message is part of the fragment: a NEW failure detail
    /// under the same kind is a different degradation, not a duplicate — its
    /// updated warning must be sent. Messages are already normalized,
    /// path-redacted, and bounded at construction, so a repeated failure
    /// repeats the same fragment.
    fn degradation_fragment(&self) -> Option<String> {
        if !self.is_degraded() {
            return None;
        }
        Some(format!(
            "{}={}:{}:{}",
            self.component.as_str(),
            self.state.as_str(),
            self.kind.unwrap_or("-"),
            self.message.as_deref().unwrap_or("-")
        ))
    }
}

/// The degradation signature for one snapshot's component outcomes: `None`
/// when nothing is degraded, otherwise a deterministic string over the
/// sorted degraded fragments. Byte-identical repeated degradations share one
/// signature, so the backend warns once per distinct degradation and logs one
/// recovery line when the signature clears.
pub(super) fn degradation_signature(outcomes: &[ComponentOutcome]) -> Option<String> {
    let mut fragments = outcomes
        .iter()
        .filter_map(ComponentOutcome::degradation_fragment)
        .collect::<Vec<_>>();
    if fragments.is_empty() {
        return None;
    }
    fragments.sort();
    Some(fragments.join("|"))
}

/// The concise warning text for one distinct degradation signature, naming
/// each degraded component and its recovery route.
pub(super) fn degradation_log_message(
    outcomes: &[ComponentOutcome],
    client: &ClientFeatureProfile,
) -> Option<String> {
    let degraded = outcomes
        .iter()
        .filter(|outcome| outcome.is_degraded())
        .map(|outcome| outcome.log_summary(client))
        .collect::<Vec<_>>();
    if degraded.is_empty() {
        return None;
    }
    Some(format!("ripr analysis limited: {}", degraded.join("; ")))
}

/// Client-visible LSP detail budget (#1997, #8584). Truncation keeps a
/// one-character marker inside this count so `ripr/analysisStatus` summaries
/// never grow past the bound and never look complete when text was dropped.
pub(super) const CLIENT_VISIBLE_MESSAGE_CHAR_BOUND: usize = 240;

/// A bounded warning for a surface with no separate recovery field: the
/// recovery leads, so the cut cannot drop it behind long identifiers.
pub(super) fn bounded_message_with_recovery(recovery: &str, message: &str) -> String {
    bounded_message(&format!("{recovery} {message}"))
}

/// Normalize, path-redact, and size-bound one free-text detail string before
/// it can reach a client surface. Single source for the LSP path: the
/// backend's health-failure messages delegate here so error text is governed
/// once (#1997). Absolute path tokens remain redacted when they are wrapped
/// in quotes, backticks, or brackets; the wrappers stay in place (#8724).
/// When the redacted text exceeds the bound, the result ends with `…` and
/// still fits in the 240-character budget (#8584).
pub(super) fn bounded_message(message: &str) -> String {
    let normalized = without_trailing_root_sentence(message)
        .chars()
        .map(|character| match character {
            '\r' | '\n' | '\t' => ' ',
            character => character,
        })
        .collect::<String>();
    let path_safe = normalized
        .split_whitespace()
        .map(redact_absolute_path_token)
        .collect::<Vec<_>>()
        .join(" ");
    if path_safe.chars().count() <= CLIENT_VISIBLE_MESSAGE_CHAR_BOUND {
        return path_safe;
    }
    let mut bounded = path_safe
        .chars()
        .take(CLIENT_VISIBLE_MESSAGE_CHAR_BOUND.saturating_sub(1))
        .collect::<String>();
    bounded.push('…');
    bounded
}

/// Drop a closing ``Root: `…`.`` sentence before redaction. The redaction
/// would turn it into the literal placeholder ``Root: `<path>`.`` (or, for a
/// path with spaces, into a fragment of the path), which tells the reader
/// nothing: the editor already has the workspace open. The server log keeps
/// the unredacted message.
fn without_trailing_root_sentence(message: &str) -> &str {
    let trimmed = message.trim_end();
    if !(trimmed.ends_with("`.") || trimmed.ends_with('`')) {
        return message;
    }
    trimmed
        .rsplit_once(" Root: `")
        .map_or(message, |(head, _)| head)
}

/// Quote, backtick, and bracket wrappers that can hide an absolute path
/// at the start of a whitespace token (#8724).
const PATH_TOKEN_LEADING_WRAPPERS: &[char] = &['`', '\'', '"', '[', '{'];

/// Matching closers plus ordinary trailing sentence punctuation. The
/// wrappers are stripped only for the path test and then put back so
/// `` `/abs` `` becomes `` `<path>` `` rather than a rewritten sentence.
const PATH_TOKEN_TRAILING_PUNCTUATION: &[char] =
    &['`', '\'', '"', ']', '}', ',', '.', ';', '!', '?'];

fn redact_absolute_path_token(token: &str) -> std::borrow::Cow<'_, str> {
    let leading_len = token
        .chars()
        .take_while(|character| PATH_TOKEN_LEADING_WRAPPERS.contains(character))
        .map(char::len_utf8)
        .sum();
    let Some((leading, remainder)) = token.split_at_checked(leading_len) else {
        return std::borrow::Cow::Borrowed(token);
    };
    let trailing_len = remainder
        .chars()
        .rev()
        .take_while(|character| PATH_TOKEN_TRAILING_PUNCTUATION.contains(character))
        .map(char::len_utf8)
        .sum();
    let Some(core_end) = remainder.len().checked_sub(trailing_len) else {
        return std::borrow::Cow::Borrowed(token);
    };
    let Some((core, trailing)) = remainder.split_at_checked(core_end) else {
        return std::borrow::Cow::Borrowed(token);
    };
    if is_absolute_path_token(core) {
        std::borrow::Cow::Owned(format!("{leading}<path>{trailing}"))
    } else {
        std::borrow::Cow::Borrowed(token)
    }
}

fn is_absolute_path_token(token: &str) -> bool {
    token.starts_with('/')
        || token.starts_with('\\')
        || token
            .as_bytes()
            .get(1)
            .is_some_and(|character| *character == b':')
}

#[cfg(test)]
mod tests;
