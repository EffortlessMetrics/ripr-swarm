//! MCP workspace session: the bounded analysis lifecycle adapter.
//!
//! The session is the MCP-side owner of "which snapshot is current". It does
//! not analyze by itself: [`run_check`] delegates to the shared
//! [`crate::app::check_workspace`] authority, and bounded selection delegates
//! to the shared [`crate::lsp::diagnostic_budget`] evaluator. The session only
//! records attempt state, keeps the last completed (last-known-good) snapshot,
//! and projects bounded, progressively disclosed documents for the tools and
//! resources.
//!
//! Read-only boundary (ADR 0022): analysis here is the same static analysis
//! the CLI and LSP run in-process. The session never edits source, never
//! executes verification or mutation commands, never loads project-local
//! provider configuration, and never reports a repair-ready state.

use super::gaps::{self, GAP_LIST_SCHEMA_VERSION, GapItem};
use crate::analysis_outcome::{AnalysisOutcome, AnalysisOutcomeKind};
use crate::lsp::diagnostic_budget::{
    self, DiagnosticBudget, DiagnosticBudgetResult, DiagnosticOverflowReason,
    OmittedDiagnosticReason,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

pub(crate) const SESSION_SCHEMA_VERSION: &str = "ripr-mcp-session-v1";
pub(crate) const REFRESH_SCHEMA_VERSION: &str = "ripr-mcp-refresh-v1";
pub(crate) const SNAPSHOT_SCHEMA_VERSION: &str = "ripr-mcp-snapshot-v1";

pub(crate) const CODE_WORKSPACE_UNAVAILABLE: &str = "workspace_unavailable";
pub(crate) const CODE_ANALYSIS_FAILED: &str = "analysis_failed";
pub(crate) const CODE_UNSUPPORTED_PROFILE: &str = "unsupported_profile";
/// The workspace `ripr.toml` is present but cannot be read or parsed
/// (#6825): the refresh attempt fails closed instead of silently analyzing
/// with built-in defaults. Promoted from the reserved vocabulary when the
/// config path landed.
pub(crate) const CODE_CONFIG_INVALID: &str = "config_invalid";
pub(crate) const CODE_NO_SNAPSHOT: &str = "no_snapshot";
pub(crate) const CODE_ANALYSIS_IN_FLIGHT: &str = "analysis_in_flight";
pub(crate) const CODE_STALE_SNAPSHOT: &str = "stale_snapshot";
pub(crate) const CODE_ITEM_NOT_FOUND: &str = "item_not_found";
/// The requested id names a finding `ripr check` withholds because its
/// changed owner opted out with `#[mutants::skip]` (#14138). Not an identity
/// miss: the finding exists, but it is not offered as a repair target, so a
/// gap, limitation, repair-card or repair-start read refuses with this code
/// and `data.reason` `owner_mutants_skip` instead of a document.
pub(crate) const CODE_OWNER_OPT_OUT: &str = "owner_opt_out";
/// A call argument the model can correct (unknown name, wrong type, out of
/// range, bad enum token). Returned as an `isError: true` tool result
/// instead of a JSON-RPC `-32602`, which many hosts flatten (#11621).
pub(crate) const CODE_INVALID_ARGUMENT: &str = "invalid_argument";
/// #8736 review follow-up: one raw resource-id segment can resolve both as
/// captured (legacy raw URI for a literal-`%` file) and as its percent-
/// decoded form (a URI-emitting client addressing the decoded file) when
/// both files exist; the wire form is then ambiguous and the route fails
/// closed instead of silently picking one item.
pub(crate) const CODE_ID_AMBIGUOUS: &str = "id_ambiguous";
pub(crate) const CODE_RESULT_TOO_LARGE: &str = "result_too_large";
/// The list pager byte-fits every page and refuses closed when nothing fits
/// (#6021), so a page that reaches this final guard was already narrowed as
/// far as paging can narrow it; no caller action shrinks it further. The
/// recovery must not promise a smaller-limit page the pager never needs.
pub(crate) const RECOVERY_GAP_LIST_TOO_LARGE: &str =
    "this page was already narrowed to fit; there is no narrower MCP read of this list page";
pub(crate) const RECOVERY_SNAPSHOT_TOO_LARGE: &str =
    "page identities with ripr_list_gaps; this snapshot document exceeds the MCP response bound";
/// The non-pageable disclosure overflow that filtering cannot cause: only
/// then is the snapshot identity route the honest recovery (#9895).
pub(crate) const RECOVERY_GAP_LIST_IDENTITY_ROUTE: &str = "read identities through the ripr://snapshot/{snapshot_id} resource and single items through ripr_get_gap";
/// The overflow the snapshot identity route cannot fix: when the echoed
/// filter value is the difference between a fitting shell and an
/// overflowing one, the truthful recovery names the filter, not the page
/// (#9895).
pub(crate) const RECOVERY_GAP_LIST_FILTER_TOO_LARGE: &str = "the echoed filter value, not the page, exceeds the response bound; narrow the file/class/language filter and retry ripr_list_gaps";
pub(crate) const RECOVERY_REFRESH_TOO_LARGE: &str = "the refresh result exceeds the MCP response bound; read session state with ripr_workspace_status";
pub(crate) const RECOVERY_STATUS_TOO_LARGE: &str =
    "the status document exceeds the MCP response bound; there is no narrower status read";
pub(crate) const RECOVERY_LIMITATION_TOO_LARGE: &str = "this item's limitation document exceeds the MCP response bound; its canonical id is too long to echo, so read the bounded list summary with ripr_list_gaps";
pub(crate) const RECOVERY_REPAIR_TOO_LARGE: &str = "this repair document exceeds the MCP response bound; there is no narrower MCP read of this record";
/// Reserved typed-failure vocabulary for later slices. This slice fails
/// closed before any of these states can occur; they are named so the wire
/// contract stays stable when the owning slice lands.
pub(crate) const RESERVED_FAILURE_CODES: &[&str] = &[
    "workspace_ambiguous",
    "static_limitation",
    "cancelled",
    "superseded",
];

const MAX_FAILURE_DETAIL_CHARS: usize = 512;
/// Whole recovery strings are bounded before they enter failure envelopes.
/// Never truncate shell quoting or a JSON retry into executable-looking text.
pub(crate) const MAX_FAILURE_RECOVERY_BYTES: usize = 4096;
pub(crate) const RECOVERY_TOO_LONG: &str = "literal recovery is unavailable because its complete source-bound route exceeds the bounded MCP failure response; inspect the captured input and repository configuration before retrying. No truncated command is provided";

/// The caller-narrowed window over a gap list's selected items (#6021):
/// `offset` indexes the selected items in snapshot order, `limit` caps the
/// returned page. The default window byte-fills one wire-fitting page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct GapListWindow {
    pub(crate) offset: usize,
    pub(crate) limit: Option<usize>,
    /// Start index within the stored omission disclosure (#9360). The
    /// omission list pages on its own axis, [`OMITTED_WINDOW`] entries at a
    /// time, so a large truncated selection cannot make the shell outgrow
    /// the wire bound.
    pub(crate) omitted_offset: usize,
    /// Generate continuations that walk each axis without replaying the other.
    pub(crate) independent_pages: bool,
}

/// Omitted identities disclosed inline per response. Each entry is a short
/// identity plus a reason token, so this keeps the omission window well under
/// the page ceiling; the remainder is reached through `omitted_page`.
pub(crate) const OMITTED_WINDOW: usize = 200;

/// Serialized-byte budget for one omission window. The entry cap alone does
/// not bound size (canonical identities embed paths and qualified owners), so
/// the window also stops once this many bytes are emitted; the first entry
/// always ships so the walk makes progress.
pub(crate) const OMITTED_WINDOW_BYTES: usize = 16 * 1024;

/// Caller-narrowed filters over already-projected commit-time facts
/// (#7464): `file` (exact, prefix, or trailing-segment match after `./`
/// normalization), `class` (exposure-class wire token), `language` (language
/// wire string), and `repair_ready` (the commit-time repair-readiness
/// projection). Filters combine by conjunction and apply between the stored
/// budget selection and page fill, so `offset`/`limit` page the narrowed set.
/// Filtering re-reads stored projection facts; it never re-runs analysis,
/// re-ranks, or widens the selection past the budget.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct GapListFilter {
    pub(crate) file: Option<String>,
    pub(crate) class: Option<String>,
    pub(crate) language: Option<String>,
    pub(crate) repair_ready: Option<bool>,
}

impl GapListFilter {
    /// Narrowed membership: every explicit dimension, plus the default
    /// exposure exclusion (#14327). With no `class` filter, an `exposed` item
    /// the shared seam gate refused as already gripped
    /// ([`SEAM_ALREADY_GRIPPED`](crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED):
    /// its existing tests already check the seam)
    /// is left out of the walked set. Only that positive cause omits: an
    /// `exposed` item that is repair-ready, or unready for any other reason
    /// (a truncated seam inventory, withheld worktree evidence, an ambiguous
    /// or unfound seam, a finding-level gate), stays listed, because missing
    /// or limited evidence never becomes a no-action conclusion. Omitted
    /// items are counted by [`Self::default_excluded_exposed`] and disclosed
    /// in the document, never silently dropped. Any explicit `class`
    /// (including `exposed`) matches exactly that class.
    fn matches(&self, item: &GapItem) -> bool {
        self.matches_dimensions(item) && !self.excludes_exposed_by_default(item)
    }

    fn excludes_exposed_by_default(&self, item: &GapItem) -> bool {
        self.class.is_none() && item.is_closed_gap()
    }

    /// Items the default exposure exclusion removed: they satisfy every
    /// other filter dimension but are `exposed` with no explicit `class`.
    fn default_excluded_exposed(&self, item: &GapItem) -> bool {
        self.matches_dimensions(item) && self.excludes_exposed_by_default(item)
    }

    fn matches_dimensions(&self, item: &GapItem) -> bool {
        if let Some(class) = self.class.as_deref()
            && item.class() != class
        {
            return false;
        }
        if let Some(language) = self.language.as_deref()
            && item.language() != Some(language)
        {
            return false;
        }
        if let Some(ready) = self.repair_ready
            && item.repair_ready() != ready
        {
            return false;
        }
        if let Some(file) = self.file.as_deref()
            && !gap_file_matches(item.file.as_str(), file)
        {
            return false;
        }
        true
    }

    /// Echo of the caller-narrowed filters for the list document: each
    /// dimension carries its requested value or null when unfiltered.
    fn document(&self) -> Value {
        json!({
            "file": self.file,
            "class": self.class,
            "language": self.language,
            "repair_ready": self.repair_ready,
        })
    }

    /// Filter arguments for the bound `next_page` continuation, so walking
    /// the narrowed set resumes with the same filters pinned.
    fn arguments(&self) -> Value {
        let mut arguments = serde_json::Map::new();
        if let Some(file) = self.file.as_deref() {
            arguments.insert("file".to_string(), Value::from(file));
        }
        if let Some(class) = self.class.as_deref() {
            arguments.insert("class".to_string(), Value::from(class));
        }
        if let Some(language) = self.language.as_deref() {
            arguments.insert("language".to_string(), Value::from(language));
        }
        if let Some(ready) = self.repair_ready {
            arguments.insert("repair_ready".to_string(), Value::from(ready));
        }
        Value::Object(arguments)
    }
}

/// File-filter matching over workspace-relative item files (#7464). Both
/// sides shed one leading `./` (the shared finding-location owner renders
/// `./`-prefixed paths while callers usually pass bare ones). A filter then
/// matches when it equals the item file, prefixes it at a `/` boundary, or
/// suffixes it at a `/` boundary (a bare `checkout.rs` or `src/checkout.rs`
/// still narrows to that path without scanning every page).
fn gap_file_matches(item_file: &str, filter: &str) -> bool {
    let item = item_file.strip_prefix("./").unwrap_or(item_file);
    let filter = filter.strip_prefix("./").unwrap_or(filter);
    if filter.is_empty() {
        return false;
    }
    item == filter
        || item.strip_prefix(filter).is_some_and(|rest| {
            // A prefix matches at a segment boundary: either the next item
            // character is `/`, or the filter itself ends there (so `src/`
            // narrows to everything under it). A partial segment such as
            // `src/check` never matches.
            rest.starts_with('/') || filter.ends_with('/')
        })
        || item
            .strip_suffix(filter)
            .is_some_and(|prefix| prefix.ends_with('/'))
}

/// The narrowed-list scope one gap-list document discloses: the stored
/// budget selection, the caller-named snapshot binding, the echoed filter,
/// and the narrowed-set count the page walks (#7464).
struct GapListScope<'a> {
    selection: &'a DiagnosticBudgetResult,
    requested: Option<&'a str>,
    filter: &'a GapListFilter,
    filtered: usize,
    /// Selected items the default exposure exclusion left out (#14327); zero
    /// whenever the caller named a `class`.
    exposed_omitted: usize,
    /// Filtered items reached only by an unevaluated proof harness (#12921).
    proof_harness_only: usize,
}

/// The disclosed page window inside a gap-list document: what the caller
/// asked for (`offset`, `limit` when set), what shipped, and how to
/// continue. A page never lies about the selection: `selected` stays the
/// full stored-selection count while `page.returned` counts this page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct GapPage {
    /// Requested start of the omission window; see [`GapListWindow`].
    omitted_offset: usize,
    independent_pages: bool,
    offset: usize,
    limit: Option<usize>,
    returned: usize,
    has_more: bool,
    next_offset: Option<usize>,
}

/// Compact serialized length of a document, measured without retaining the
/// encoded bytes.
fn document_bytes(value: &Value) -> Result<usize, AttemptFailure> {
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
    serde_json::to_writer(&mut writer, value).map_err(|error| {
        AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            format!("serialize gap list: {error}"),
            "retry with ripr_refresh",
        )
    })?;
    Ok(writer.0)
}

/// One typed failure. `detail` is producer wording bounded to
/// [`MAX_FAILURE_DETAIL_CHARS`]; `recovery` names the action that can change
/// the state; `data` carries small structured context (for example the
/// current snapshot identity on a stale request).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AttemptFailure {
    pub(crate) code: &'static str,
    pub(crate) detail: String,
    pub(crate) recovery: String,
    pub(crate) data: Value,
}

impl AttemptFailure {
    pub(crate) fn new(
        code: &'static str,
        detail: impl Into<String>,
        recovery: impl Into<String>,
    ) -> Self {
        Self {
            code,
            detail: bounded_detail(detail),
            recovery: bounded_recovery(recovery),
            data: json!({}),
        }
    }

    pub(crate) fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    /// The structured failure block shared by tool results and documents.
    pub(crate) fn value(&self) -> Value {
        json!({
            "code": self.code,
            "detail": self.detail,
            "recovery": self.recovery,
            "remedy": crate::domain::RefusalRemedy::from_prose(&self.recovery),
            "data": self.data,
        })
    }

    pub(crate) fn document(&self, schema_version: &str) -> Value {
        json!({
            "schema_version": schema_version,
            "failure": self.value(),
        })
    }
}

/// Project the root fact already resolved at server startup. This is not a
/// root discovery or a filesystem recheck: unavailable sessions need a
/// restart, and refresh and snapshot reads must name the same recovery.
pub(crate) fn available_root(root: Option<&Path>) -> Result<&Path, AttemptFailure> {
    root.ok_or_else(|| {
        AttemptFailure::new(
            CODE_WORKSPACE_UNAVAILABLE,
            "the workspace root is not usable, so no analysis can run",
            "restart the server with `ripr mcp --stdio --root <repository>`",
        )
    })
}

fn bounded_detail(detail: impl Into<String>) -> String {
    let detail = detail.into();
    let mut chars = detail.chars();
    let bounded: String = chars.by_ref().take(MAX_FAILURE_DETAIL_CHARS).collect();
    if chars.next().is_some() {
        return format!("{bounded}…");
    }
    bounded
}

fn bounded_recovery(recovery: impl Into<String>) -> String {
    let recovery = recovery.into();
    if recovery.len() > MAX_FAILURE_RECOVERY_BYTES {
        RECOVERY_TOO_LONG.to_string()
    } else {
        recovery
    }
}

/// One existing CLI renderer owns root/base quoting and explicit source flags.
/// The route re-analyzes current state; it cannot replay immutable snapshot bytes.
fn recovery_check_command(root: &Path, base: Option<&str>, source: RefreshSource) -> String {
    let input = crate::app::CheckInput {
        root: root.to_path_buf(),
        base: base.map(str::to_string),
        ..Default::default()
    };
    crate::app::finding_navigation_with_worktree(
        &input,
        None,
        false,
        source == RefreshSource::Worktree,
    )
    .list_command()
}

/// The literal `ripr_refresh` arguments that repeat a failed attempt. The
/// source is always named: an omitted `source` follows the current tree
/// (#13096), so a retry of a committed attempt on a since-dirtied tree would
/// otherwise read different input.
fn refresh_retry_arguments(base: Option<&str>, source: RefreshSource) -> String {
    let mut arguments = json!({ "source": source.as_str() });
    if let Some(base) = base {
        arguments["base"] = json!(base);
    }
    arguments.to_string()
}

/// The innermost error text: `CoreError::Context` prefixes its Display, which
/// would hide the producer's own wording from a prefix-anchored predicate.
fn root_cause_text(error: &crate::core_error::CoreError) -> String {
    match error {
        crate::core_error::CoreError::Context { source, .. } => root_cause_text(source),
        other => other.to_string(),
    }
}

/// The repository root vanished after the server started: no tool call can
/// succeed until the server is restarted against a valid root.
pub(crate) const RESTART_ROOT_GONE_RECOVERY: &str = "the repository root no longer exists, so do not retry: no call can succeed until the server restarts; restart the server with `ripr mcp --stdio --root <repository>` pointing at an existing Git work tree";

/// The command that fetches a shallow clone's missing history, with the root
/// spelled as every other printed command spells it. The server root is
/// canonical, so on Windows it arrives as `\\?\<drive>:\..`; the raw text
/// put that verbatim prefix and backslashes inside the quoted `-C` argument
/// (#15601). Host-explicit so the Windows spelling is tested on every host.
fn history_fetch_command(root_text: &str, windows: bool) -> String {
    format!(
        "git -C {} fetch --unshallow",
        crate::agent::loop_commands::shell_arg_for(
            &crate::agent::loop_commands::root_path_text_for_host(root_text, windows),
            windows
        )
    )
}

fn check_retry_recovery(root: &Path, base: Option<&str>, source: RefreshSource) -> String {
    format!(
        "retry ripr_refresh with {}; if the failure persists, run `{}` outside MCP for the full diagnostic of the current repository state",
        refresh_retry_arguments(base, source),
        recovery_check_command(root, base, source)
    )
}

fn gap_item_recovery(output: &crate::app::CheckOutput, source: RefreshSource) -> String {
    let command = recovery_check_command(&output.root, output.base.as_deref(), source);
    bounded_recovery(format!(
        "this item's evidence exceeds the MCP response bound; ripr_get_gap and ripr://gap cannot return it. Outside MCP, run `{command}` for a bounded summary using the captured root, source kind and base. This re-analyzes current state, not immutable snapshot bytes: related tests are capped per finding and a large findings array can omit findings"
    ))
}

/// Which input a `ripr_refresh` analyzes (#7357). `Committed` is the
/// committed diff; `Worktree` is the saved tracked-worktree diff (staged and
/// unstaged tracked edits). An omitted argument takes `ripr check`'s default
/// (#13096): the working tree when it holds uncommitted tracked edits,
/// committed history otherwise, decided by `app::diff_source`.
/// The requested source (session) and the captured source (snapshot) are
/// distinct facts: a failed worktree request never relabels a retained
/// committed snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RefreshSource {
    #[default]
    Committed,
    Worktree,
}

impl RefreshSource {
    pub(crate) const COMMITTED_NAME: &'static str = "committed";
    pub(crate) const WORKTREE_NAME: &'static str = "worktree";
    /// The `requested_source` value for a request that omitted `source` and
    /// let the shared live-diff selection choose.
    pub(crate) const DEFAULT_REQUEST_NAME: &'static str = "default";

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Committed => Self::COMMITTED_NAME,
            Self::Worktree => Self::WORKTREE_NAME,
        }
    }
}

/// The producer-custody state of a snapshot's source bytes (#7357).
///
/// `Established` is minted only from an agreement between the bytes the
/// findings producer recorded and the bytes the seam inventory recorded; the
/// commitment is bound into the snapshot identity. Anything else keeps repair
/// readiness and cards withheld and says why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SourceCustody {
    /// A committed snapshot: unchanged contract, no worktree custody claim.
    NotApplicable,
    /// A worktree snapshot whose producers were not shown to agree.
    NotEstablished { reason: String },
    /// A committed snapshot taken over a checkout whose tracked source or test
    /// files carry uncommitted edits: the findings read HEAD content while the
    /// seam inventory and cards read the live files, and the two were not
    /// shown to be the same bytes (#7357). Findings stay served; repair
    /// readiness and cards are withheld.
    CommittedOverUncommitted { reason: String },
    /// A worktree snapshot whose findings and inventory consumed the same
    /// Rust context.
    Established { commitment: String },
}

impl SourceCustody {
    fn commitment(&self) -> Option<&str> {
        match self {
            Self::Established { commitment } => Some(commitment),
            Self::NotApplicable
            | Self::NotEstablished { .. }
            | Self::CommittedOverUncommitted { .. } => None,
        }
    }
}

/// One finding the snapshot does not serve as a gap because `ripr check`
/// withholds it (#14138). The id set comes from
/// [`crate::app::CheckOutput::withheld_finding_ids`]; the owner name comes from
/// the producer's owner opt-out record. No attribute is read here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WithheldItem {
    /// The identity the item would have been served under.
    pub(crate) canonical_id: String,
    pub(crate) finding_id: String,
    /// The opted-out owner function as written, when the producer recorded it.
    pub(crate) owner: Option<String>,
}

impl WithheldItem {
    fn matches(&self, id: &str) -> bool {
        self.canonical_id == id || self.finding_id == id
    }

    /// The typed refusal for a read that would offer this finding as a repair
    /// target. It names the owner opt-out and returns no document.
    fn refusal(&self) -> AttemptFailure {
        let reason = OWNER_OPT_OUT_REASON.as_str();
        let owner = self.owner.as_deref().unwrap_or("its owner");
        AttemptFailure::new(
            CODE_OWNER_OPT_OUT,
            format!(
                "{} is withheld: its changed owner {owner} opted out with #[mutants::skip] ({reason}), the same finding `ripr check` withholds",
                self.canonical_id
            ),
            "this finding is not a repair target; remove #[mutants::skip] from the owner and call ripr_refresh to serve it, or list the remaining gaps with ripr_list_gaps",
        )
        .with_data(json!({
            "reason": reason,
            "canonical_id": self.canonical_id,
            "finding_id": self.finding_id,
            "owner": self.owner,
        }))
    }
}

/// The only owner opt-out reason the producer records. MCP supplies no
/// suppression policy, so every withheld id is an owner opt-out.
const OWNER_OPT_OUT_REASON: crate::analysis::owner_opt_out::OwnerOptOutReason =
    crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip;

/// The completed-snapshot authority for one MCP session. Immutable once
/// committed: refresh replaces the whole snapshot, never mutates it.
pub(crate) struct Snapshot {
    pub(crate) snapshot_id: String,
    pub(crate) outcome: AnalysisOutcome,
    pub(crate) items: Vec<GapItem>,
    /// Findings withheld by an owner opt-out (#14138), sorted by canonical
    /// id. They are not items: no list, gap, limitation, card or repair read
    /// serves them, and the disclosure counts them so "all withheld" never
    /// reads as "no gaps". Empty when no owner opted out.
    pub(crate) withheld: Vec<WithheldItem>,
    /// The committed findings the evidence projections read (`ripr_get_gap`
    /// and the repair-card witness matcher both bind from this exact set).
    pub(crate) findings: Vec<crate::domain::Finding>,
    /// The repair-card producer facts bound when this snapshot committed
    /// (RIPR-SPEC-0215). Snapshots committed before the card projection
    /// existed carry `None`; their card reads fail closed with
    /// `no_snapshot` instead of silently missing the card surface.
    pub(crate) card_producers: Option<super::repair_card::SnapshotCardProducers>,
    pub(crate) budget: DiagnosticBudget,
    pub(crate) selection: DiagnosticBudgetResult,
    /// The producer's RIPR-SPEC-0112 working-tree facts bound at commit time
    /// (#5995): the analyzed committed default-branch diff ran while routed
    /// source or test files carried uncommitted edits, so those edits are
    /// outside this snapshot's scope. `uncommitted_edits` includes untracked
    /// files (the overlay keeps them in its dirty set); `untracked` names the
    /// subset neither the committed diff nor `--worktree` can analyze
    /// (#5258), so the served disclosure can name the real remedy. The facts
    /// ride the snapshot identity: two otherwise identical snapshots with
    /// different exclusions are different snapshots.
    pub(crate) scope: ScopeFacts,
    /// The explicit base revision the refresh asked for (`ripr_refresh`
    /// `base`), `None` when the default branch was resolved. The disclosure
    /// names it so a snapshot never reads as the default-branch diff when it
    /// was analyzed against another revision.
    pub(crate) base: Option<String>,
    /// The source the analysis was actually captured under (#7357). Worktree
    /// snapshots carry it in the snapshot identity; committed identities are
    /// unchanged. A worktree snapshot binds seam inventory, card producers
    /// and repair readiness only when `custody` is established; otherwise
    /// they are withheld rather than claimed current.
    pub(crate) source: RefreshSource,
    /// Whether the findings and the later live-file seam inventory were shown
    /// to have consumed the same Rust bytes (#7357). Committed snapshots make
    /// no such claim and keep their unchanged contract.
    pub(crate) custody: SourceCustody,
    /// Private CLI fallback bound when the producer output is captured. It is
    /// not part of portable identity or ordinary success documents. Newer
    /// requested inputs cannot relabel recovery for retained evidence.
    gap_item_recovery: String,
    /// The producer's mixed-language completeness view bound at commit time
    /// (#6475). Served as `session.language_completeness`; deliberately not
    /// part of the snapshot identity, so existing identities are unchanged.
    pub(crate) language_view: Option<crate::analysis::language_outcome::LanguageCompletenessView>,
}

/// The scope-relevant working-tree facts one snapshot was analyzed against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopeFacts {
    pub(crate) uncommitted_edits: bool,
    pub(crate) untracked: Vec<String>,
    /// Gitignored source files the diff source could not analyze (#7467).
    pub(crate) ignored: Vec<String>,
}

impl ScopeFacts {
    fn from_output(output: &crate::app::CheckOutput) -> Self {
        Self {
            uncommitted_edits: output.unanalyzed_working_tree,
            untracked: output.untracked_working_tree_source_paths.clone(),
            ignored: output.ignored_working_tree_source_paths.clone(),
        }
    }

    fn identity_key(&self) -> Value {
        json!({
            "uncommitted_edits": self.uncommitted_edits,
            "untracked": self.untracked,
            "ignored": self.ignored,
        })
    }
}

impl Snapshot {
    /// Bind one completed analysis output into a snapshot. Closed incomplete
    /// outcomes (`unsupported_input`, `analysis_failed`) stay failures and
    /// never become snapshots; partial outcomes commit with their typed
    /// limitations so complete-zero and incomplete-zero stay distinct.
    pub(crate) fn from_output_admitted(
        output: &crate::app::CheckOutput,
        root_identity: Option<&str>,
        admission: &super::repair_admission::SeamAdmission,
        source: RefreshSource,
    ) -> Result<Self, AttemptFailure> {
        let custody = match source {
            RefreshSource::Committed => SourceCustody::NotApplicable,
            RefreshSource::Worktree => SourceCustody::NotEstablished {
                reason: "no producer agreement on consumed source bytes was evaluated".to_string(),
            },
        };
        Self::from_output_with_custody(output, root_identity, admission, source, custody)
    }

    /// [`Self::from_output_admitted`] with the snapshot's source custody. An
    /// established commitment is bound into the snapshot identity, so equal
    /// findings over different consumed Rust bytes never share an identity.
    pub(crate) fn from_output_with_custody(
        output: &crate::app::CheckOutput,
        root_identity: Option<&str>,
        admission: &super::repair_admission::SeamAdmission,
        source: RefreshSource,
        custody: SourceCustody,
    ) -> Result<Self, AttemptFailure> {
        let outcome = output
            .analysis_outcome
            .as_ref()
            .ok_or_else(|| {
                AttemptFailure::new(
                    CODE_ANALYSIS_FAILED,
                    "the producer returned no typed analysis outcome",
                    check_retry_recovery(&output.root, output.base.as_deref(), source),
                )
            })?
            .clone();
        match outcome.kind {
            AnalysisOutcomeKind::UnsupportedInput => {
                return Err(AttemptFailure::new(
                    CODE_UNSUPPORTED_PROFILE,
                    format!(
                        "the workspace input is unsupported: {}",
                        limitation_summary(&outcome)
                    ),
                    format!(
                        "narrow the diff by retrying ripr_refresh with {}; for a diagnostic of the current input, run `{}` outside MCP",
                        refresh_retry_arguments(Some("<revision>"), source),
                        recovery_check_command(&output.root, output.base.as_deref(), source)
                    ),
                ));
            }
            AnalysisOutcomeKind::AnalysisFailed => {
                return Err(AttemptFailure::new(
                    CODE_ANALYSIS_FAILED,
                    format!("the analysis failed: {}", limitation_summary(&outcome)),
                    check_retry_recovery(&output.root, output.base.as_deref(), source),
                ));
            }
            AnalysisOutcomeKind::NoScope
            | AnalysisOutcomeKind::NoChangedLines
            | AnalysisOutcomeKind::NoBehavioralCandidates
            | AnalysisOutcomeKind::CompleteNoFindings
            | AnalysisOutcomeKind::CompleteWithFindings
            | AnalysisOutcomeKind::PartialWithLimitations => {}
        }

        // #14138: the findings `ripr check` withholds are not served as gaps.
        // The id set is the shared `withheld_finding_ids` owner, not an
        // MCP-side attribute matcher.
        let withheld_ids = output.withheld_finding_ids();
        let mut withheld = output
            .findings
            .iter()
            .filter(|finding| withheld_ids.contains(finding.id.as_str()))
            .map(|finding| WithheldItem {
                canonical_id: gaps::canonical_id_of(finding),
                finding_id: finding.id.clone(),
                owner: output
                    .owner_opt_outs
                    .iter()
                    .find(|opt_out| opt_out.finding_id == finding.id)
                    .map(|opt_out| opt_out.owner.clone()),
            })
            .collect::<Vec<_>>();
        withheld.sort_by(|left, right| left.canonical_id.cmp(&right.canonical_id));
        let mut items = output
            .findings
            .iter()
            .filter(|finding| !withheld_ids.contains(finding.id.as_str()))
            .map(|finding| GapItem::from_finding_admitted(finding, &output.root, admission))
            .collect::<Result<Vec<_>, String>>()
            .map_err(|error| {
                AttemptFailure::new(
                    CODE_ANALYSIS_FAILED,
                    format!("project canonical items: {error}"),
                    "retry with ripr_refresh",
                )
            })?;
        items.sort_by(|left, right| left.canonical_id.cmp(&right.canonical_id));

        let scope = ScopeFacts::from_output(output);
        let snapshot_id = snapshot_identity(
            &outcome,
            &items,
            &withheld,
            &scope,
            source,
            custody.commitment(),
        )
        .map_err(|error| {
            AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
        })?
        .as_str()
        .to_string();
        // The profile identity names the mode the analysis actually ran
        // (`[analysis] mode`, #14347), so a draft and a deep selection never
        // share one identity; default runs keep `profile:diff:draft`.
        let profile_identity = format!(
            "mcp:{}:profile:diff:{}",
            root_identity.unwrap_or("root:unavailable"),
            output.mode.as_str()
        );
        let evidence_identity = evidence_identity(&items).map_err(|error| {
            AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
        })?;
        let budget = DiagnosticBudget::default();
        let selection = diagnostic_budget::evaluate_diagnostic_budget(
            gaps::budget_items(&items),
            &budget,
            &profile_identity,
            &evidence_identity,
        )
        .map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("bounded selection failed: {error}"),
                "retry with ripr_refresh",
            )
        })?;

        Ok(Self {
            snapshot_id,
            outcome,
            items,
            withheld,
            findings: output.findings.clone(),
            card_producers: None,
            budget,
            selection,
            scope,
            base: None,
            source,
            custody,
            gap_item_recovery: gap_item_recovery(output, source),
            language_view: None,
        })
    }

    /// Finding-level projection with no seam evaluation: unit tests build
    /// snapshots over fabricated outputs that carry no seam inventory.
    /// Production refresh always binds [`Self::from_output_admitted`].
    #[cfg(test)]
    pub(crate) fn from_output(
        output: &crate::app::CheckOutput,
        root_identity: Option<&str>,
    ) -> Result<Self, AttemptFailure> {
        Self::from_output_admitted(
            output,
            root_identity,
            &super::repair_admission::SeamAdmission::unevaluated(),
            RefreshSource::Committed,
        )
    }

    pub(crate) fn item(&self, id: &str) -> Option<&GapItem> {
        self.items
            .iter()
            .find(|item| item.canonical_id == id || item.finding_id == id)
    }

    /// The served item for `id`, or the typed refusal: `owner_opt_out` when
    /// the id names a withheld finding (#14138), else `item_not_found`. Every
    /// single-item read (gap, limitation, repair card, repair start) resolves
    /// through here so a withheld id can never fall through to a document.
    pub(crate) fn require_item(&self, id: &str) -> Result<&GapItem, AttemptFailure> {
        if let Some(item) = self.item(id) {
            return Ok(item);
        }
        if let Some(withheld) = self.withheld.iter().find(|withheld| withheld.matches(id)) {
            return Err(withheld.refusal());
        }
        Err(AttemptFailure::new(
            CODE_ITEM_NOT_FOUND,
            format!(
                "no canonical item {} exists in the current snapshot",
                super::escape_echoed_argument(id)
            ),
            "list the current canonical ids with ripr_list_gaps, then retry",
        ))
    }

    /// The additive owner opt-out disclosure (#14138), the same
    /// `{withheld, reason}` shape `ripr check --format json` emits, plus
    /// `all_withheld` when no item is left to serve. `None` when nothing is
    /// withheld, so snapshots without the attribute keep their exact shape.
    pub(crate) fn owner_opt_out_disclosure(&self) -> Option<Value> {
        if self.withheld.is_empty() {
            return None;
        }
        let mut disclosure = json!({
            "withheld": self.withheld.len(),
            "reason": OWNER_OPT_OUT_REASON.as_str(),
        });
        if self.items.is_empty() {
            disclosure["all_withheld"] = json!(true);
        }
        Some(disclosure)
    }
}

fn limitation_summary(outcome: &AnalysisOutcome) -> String {
    outcome
        .limitations
        .iter()
        .map(|limitation| limitation.kind.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn snapshot_identity(
    outcome: &AnalysisOutcome,
    items: &[GapItem],
    withheld: &[WithheldItem],
    scope: &ScopeFacts,
    source: RefreshSource,
    custody_commitment: Option<&str>,
) -> Result<crate::domain::CompletedAnalysisSnapshotId, String> {
    let outcome_digest = outcome.semantic_digest()?;
    let item_ids = items
        .iter()
        .map(|item| item.canonical_id.as_str())
        .collect::<Vec<_>>();
    let evidence_digests = items
        .iter()
        .map(|item| item.evidence_sha256.as_str())
        .collect::<Vec<_>>();
    let mut payload = json!({
        "outcome_digest": outcome_digest,
        "items": item_ids,
        "evidence": evidence_digests,
        // The scope facts change what the served documents disclose, so two
        // otherwise identical snapshots with different exclusions must not
        // share an identity (#5995 review).
        "scope": scope.identity_key(),
    });
    // #7357: the source kind is load-bearing identity. Equal findings under
    // a committed and a saved-worktree capture are different snapshots
    // (different scope, different withheld claims), so a worktree snapshot
    // never shares an id with a committed one. The committed payload is
    // unchanged, so existing committed identities do not move.
    if source == RefreshSource::Worktree {
        payload["source"] = json!(source.as_str());
    }
    // #7357: an established producer commitment to the consumed Rust context
    // is load-bearing identity. Equal-result edits to a consumed helper or
    // test change it, so a snapshot pinned before the edit goes stale. The
    // outcome's own diff-byte identity cannot see such an edit.
    if let Some(commitment) = custody_commitment {
        payload["consumed_source_commitment"] = json!(commitment);
    }
    // #14138: the withheld set changes what the snapshot serves, so adding or
    // removing an owner opt-out moves the identity. Absent when empty, so
    // snapshots without the attribute keep their identities.
    if !withheld.is_empty() {
        payload["owner_opt_out_withheld"] = json!(
            withheld
                .iter()
                .map(|item| item.canonical_id.as_str())
                .collect::<Vec<_>>()
        );
    }
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| format!("serialize snapshot identity: {error}"))?;
    let wire = format!("{SNAPSHOT_ID_WIRE_PREFIX}{}", sha256_hex(&bytes));
    crate::domain::CompletedAnalysisSnapshotId::parse(&wire).map_err(|error| error.to_string())
}

/// The prefix of the portable snapshot identity this server issues:
/// `snapshot:sha256:<64 lowercase hex>`.
const SNAPSHOT_ID_WIRE_PREFIX: &str = "snapshot:sha256:";

/// Whether `value` has the exact snapshot identity shape [`snapshot_identity`]
/// produces. The one definition of that wire form for argument validation;
/// the domain parser accepts other handle families, so it cannot serve here.
pub(crate) fn is_snapshot_identity_wire(value: &str) -> bool {
    value
        .strip_prefix(SNAPSHOT_ID_WIRE_PREFIX)
        .is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn evidence_identity(items: &[GapItem]) -> Result<String, String> {
    let item_ids = items
        .iter()
        .map(|item| item.canonical_id.as_str())
        .collect::<Vec<_>>();
    let payload = json!({ "items": item_ids });
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| format!("serialize evidence identity: {error}"))?;
    Ok(format!("evidence:sha256:{}", sha256_hex(&bytes)))
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Freshness is relative to the last completed snapshot. A later failed
/// attempt leaves the retained snapshot unverified for that attempt: it is
/// never labeled current at a refresh that produced no snapshot.
fn freshness_state(session: &WorkspaceSession) -> &'static str {
    match (&session.last_good, &session.last_failure) {
        (Some(_), Some(_)) => "stale_after_failed_attempt",
        (Some(_), None) => "current_at_last_refresh",
        (None, _) => "none",
    }
}

/// Mutable session state. `in_flight` marks a running attempt; `last_good`
/// is the last-known-good completed snapshot; `last_failure` is the most
/// recent terminal failure. A failure never replaces `last_good`.
#[derive(Default)]
pub(crate) struct WorkspaceSession {
    /// The startup root failure, independent of analysis attempt state.
    /// A healthy root leaves the existing snapshot lifecycle unchanged.
    pub(crate) workspace_failure: Option<AttemptFailure>,
    pub(crate) in_flight: bool,
    pub(crate) last_good: Option<Arc<Snapshot>>,
    pub(crate) last_failure: Option<AttemptFailure>,
    /// The explicit base revision of the most recent refresh request, `None`
    /// when it asked for the default branch (or none was requested yet).
    pub(crate) desired_base: Option<String>,
    /// The source of the most recent refresh request (#7357). Distinct from
    /// the retained snapshot's captured `source`: a failed worktree request
    /// leaves a committed last-good tagged committed.
    pub(crate) desired_source: RefreshSource,
    /// `true` when the most recent refresh request omitted `source` and the
    /// shared live-diff selection (`app::diff_source`, the same owner as
    /// `ripr check`) chose `desired_source`; `false` for an explicit value.
    pub(crate) desired_source_defaulted: bool,
    /// Session repair transactions created by `ripr_prepare_repair`, keyed by
    /// deterministic attempt identity. In-memory like the snapshot: a restart
    /// drops it, and every transaction binds the snapshot identity it was
    /// prepared against.
    pub(crate) repairs: std::collections::BTreeMap<String, super::repair::RepairTransaction>,
    /// Tombstones for session transactions evicted when a newer snapshot
    /// supersedes them (`attempt_id` → the snapshot identity it was bound
    /// to). Keeps the typed `superseded` failure reachable after the full
    /// packet is pruned, without holding superseded packets in memory for
    /// the lifetime of the session.
    pub(crate) superseded_attempts: std::collections::BTreeMap<String, String>,
    /// Insertion order of `superseded_attempts` keys, oldest first. Attempt
    /// ids are unordered digest hex, so the map alone cannot say which
    /// tombstone is oldest; the queue makes cap eviction drop the oldest
    /// tombstone first and never a recent one (#6291).
    pub(crate) superseded_order: std::collections::VecDeque<String>,
}

impl WorkspaceSession {
    pub(crate) fn attempt_state(&self) -> &'static str {
        if self.in_flight {
            "in_flight"
        } else if self.last_failure.is_some() {
            "failed"
        } else if self.last_good.is_some() {
            "completed"
        } else {
            "no_snapshot"
        }
    }

    pub(crate) fn active_snapshot(
        &self,
        requested: Option<&str>,
    ) -> Result<&Arc<Snapshot>, AttemptFailure> {
        if let Some(failure) = &self.workspace_failure {
            return Err(failure.clone());
        }
        if self.in_flight {
            return Err(AttemptFailure::new(
                CODE_ANALYSIS_IN_FLIGHT,
                "an analysis attempt is running",
                "wait for the running attempt to finish (the stdio transport answers one request at a time, so a pipelined request is served after it), then retry",
            ));
        }
        let Some(snapshot) = &self.last_good else {
            return Err(AttemptFailure::new(
                CODE_NO_SNAPSHOT,
                "no completed snapshot exists in this session",
                "call ripr_refresh to run one bounded analysis, then retry",
            ));
        };
        if let Some(requested) = requested
            && requested != snapshot.snapshot_id
        {
            return Err(AttemptFailure::new(
                CODE_STALE_SNAPSHOT,
                format!(
                    "snapshot {} is not the current completed snapshot",
                    super::escape_echoed_argument(requested)
                ),
                "re-read ripr_workspace_status for the current snapshot identity, then retry",
            )
            .with_data(json!({ "current_snapshot_id": snapshot.snapshot_id })));
        }
        Ok(snapshot)
    }

    /// Bounded working set for the current (or named) snapshot. Selection is
    /// the snapshot's stored shared-budget result; this function never
    /// re-runs ranking. `filter` narrows the stored selection over
    /// already-projected commit-time facts (#7464) before `window` pages over
    /// the narrowed items in snapshot order (#6021); an unset limit
    /// byte-fills the page to [`super::MAX_TOOL_DOCUMENT_BYTES`] so a
    /// listing that outgrows one wire response degrades to disclosed pages
    /// instead of failing after budget approval. `max_envelope_bytes` is the
    /// caller's id-aware response budget (#7768): the structured-envelope
    /// fit decision reserves the actual request ID and outer wrapper, so a
    /// page that passes it still ships `structuredContent` on the wire.
    pub(crate) fn list_gaps(
        &self,
        requested: Option<&str>,
        window: GapListWindow,
        filter: &GapListFilter,
        max_envelope_bytes: usize,
    ) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        let selection = &snapshot.selection;
        let selected_ids = selection
            .selected_ids()
            .collect::<std::collections::BTreeSet<&str>>();
        let selected_items = snapshot
            .items
            .iter()
            .filter(|item| selected_ids.contains(item.canonical_id.as_str()))
            .filter(|item| filter.matches(item))
            .collect::<Vec<_>>();
        // `filtered` counts the narrowed set the page walks; the budget-level
        // `selected` count stays the full stored selection so the document
        // never lies about what filtering removed.
        let filtered = selected_items.len();
        let exposed_omitted = snapshot
            .items
            .iter()
            .filter(|item| selected_ids.contains(item.canonical_id.as_str()))
            .filter(|item| filter.default_excluded_exposed(item))
            .count();
        let proof_harness_only = selected_items
            .iter()
            .filter(|item| item.is_proof_harness_only())
            .count();

        // The document shell carries every disclosure except the page of
        // item summaries; its measured size sets the page budget. The
        // reserve absorbs the small byte difference between this shell's
        // zeroed page fields and the filled ones the caller receives.
        let shell_page = GapPage {
            omitted_offset: window.omitted_offset,
            independent_pages: window.independent_pages,
            ..GapPage::default()
        };
        let shell = {
            let scope = GapListScope {
                selection,
                requested,
                filter,
                filtered,
                exposed_omitted,
                proof_harness_only,
            };
            self.gap_list_document(snapshot, &scope, Vec::new(), &shell_page)?
        };
        let shell_bytes = document_bytes(&shell)?;
        // The same shell with an empty filter echo isolates the echo's
        // contribution: when the echo is the difference between a fitting
        // shell and an overflowing one, the overflow is filter-driven and
        // the refusal must name the filter, not the identity route (#9895).
        // `filtered` stays as counted so only the echo differs between the
        // two probes.
        let shell_without_filter = {
            let scope = GapListScope {
                selection,
                requested,
                filter: &GapListFilter::default(),
                filtered,
                exposed_omitted,
                proof_harness_only,
            };
            self.gap_list_document(snapshot, &scope, Vec::new(), &shell_page)?
        };
        let shell_without_filter_bytes = document_bytes(&shell_without_filter)?;
        let shell_envelope_overflows =
            crate::mcp::protocol::structured_envelope_overflows(&shell, max_envelope_bytes)
                .map_err(|error| {
                    AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
                })?;
        // Reserve covers the array syntax around the summaries and the
        // byte-accounting margin; per-item commas are charged below.
        let reserve = 256usize;
        // The recovery names what the caller can change: a shell that fits
        // once the filter echo is removed overflowed because of the filter;
        // any other overflow is a disclosure the page cannot narrow.
        let recovery_for_envelope =
            |shell_without_filter_envelope_overflows: bool| -> &'static str {
                if shell_envelope_overflows && !shell_without_filter_envelope_overflows {
                    RECOVERY_GAP_LIST_FILTER_TOO_LARGE
                } else {
                    RECOVERY_GAP_LIST_IDENTITY_ROUTE
                }
            };
        // The overflow side carries the same reserve margin the page budget
        // charges: the final document adds the echoed window (for example a
        // past-end offset renders longer than the zero-page shell probe), so
        // a shell that fits raw can still overflow once page metadata is
        // rendered. Attributing that overflow without the reserve would
        // fall back to the identity route even when dropping the echo
        // leaves a fitting shell (#9895 review).
        let recovery_for_document = || -> &'static str {
            if shell_bytes.saturating_add(reserve) > super::MAX_TOOL_DOCUMENT_BYTES
                && shell_without_filter_bytes.saturating_add(reserve)
                    <= super::MAX_TOOL_DOCUMENT_BYTES
            {
                RECOVERY_GAP_LIST_FILTER_TOO_LARGE
            } else {
                RECOVERY_GAP_LIST_IDENTITY_ROUTE
            }
        };
        let page_budget =
            super::MAX_TOOL_DOCUMENT_BYTES.saturating_sub(shell_bytes.saturating_add(reserve));

        let start = window.offset.min(selected_items.len());
        let mut items = Vec::new();
        let mut used = 0usize;
        for item in &selected_items[start..] {
            if items.len() >= window.limit.unwrap_or(usize::MAX) {
                break;
            }
            // One byte per joining comma keeps the accounting exact.
            let cost = item.list_summary_bytes().saturating_add(1);
            // The first summary always ships: a page must make progress
            // even when a single item outgrows the byte budget.
            if !items.is_empty() && used + cost > page_budget {
                break;
            }
            used += cost;
            items.push(item.list_summary.clone());
        }

        // The tool advertises an outputSchema, so a successful result must
        // carry its structured copy (#6021 review): shrink the byte-fitted
        // page until the complete double envelope measures under the bound.
        // The probe carries the exact final-page fields (has_more and
        // next_offset derived from the selection). The complete page is not
        // strictly larger than every shorter prefix — the selection-
        // exhausting page omits the next-page route — so probe it first and
        // keep it whole when it fits; only then bisect the strictly
        // monotone continuation prefixes for the largest fitting page.
        let page_fields = |count: usize| GapPage {
            omitted_offset: window.omitted_offset,
            independent_pages: window.independent_pages,
            // The window echoes the requested offset; a past-end request is
            // an empty disclosed page at that offset, not a renumbered one.
            offset: window.offset,
            limit: window.limit,
            returned: count,
            has_more: start + count < selected_items.len(),
            next_offset: (start + count < selected_items.len()).then_some(start + count),
        };
        // Empty pages still echo non-pageable filters, so they must pass
        // the same complete structured-envelope bound as nonempty pages.
        let structured_fit = |count: usize| -> Result<bool, AttemptFailure> {
            let scope = GapListScope {
                selection,
                requested,
                filter,
                filtered,
                exposed_omitted,
                proof_harness_only,
            };
            let probe = self.gap_list_document(
                snapshot,
                &scope,
                items[..count].to_vec(),
                &page_fields(count),
            )?;
            crate::mcp::protocol::structured_envelope_overflows(&probe, max_envelope_bytes)
                .map(|overflows| !overflows)
                .map_err(|error| {
                    AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
                })
        };
        if !structured_fit(items.len())? {
            let mut low = 1usize;
            let mut high = items.len().saturating_sub(1);
            let mut fitting = 0usize;
            while low <= high {
                let mid = (low + high) / 2;
                if structured_fit(mid)? {
                    fitting = mid;
                    low = mid + 1;
                } else {
                    high = mid.saturating_sub(1);
                }
            }
            if fitting == 0 {
                // No page can carry the required structured result. This
                // includes empty pages whose echoed filters fill the shell;
                // fail closed instead of shipping a text-only success that
                // breaks the outputSchema contract (#6021 review, #7768).
                let shell_without_filter_overflows =
                    crate::mcp::protocol::structured_envelope_overflows(
                        &shell_without_filter,
                        max_envelope_bytes,
                    )
                    .map_err(|error| {
                        AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
                    })?;
                return Err(AttemptFailure::new(
                    CODE_RESULT_TOO_LARGE,
                    format!(
                        "gap list cannot serve even one page with its structured result: the non-pageable disclosure alone fills the {max_envelope_bytes}-byte id-aware envelope budget ({}-byte response bound minus the request id and outer reserve)",
                        super::MAX_RESPONSE_BYTES
                    ),
                    recovery_for_envelope(shell_without_filter_overflows),
                )
                .with_data(json!({ "current_snapshot_id": snapshot.snapshot_id })));
            }
            items.truncate(fitting);
        }

        let page = page_fields(items.len());

        let scope = GapListScope {
            selection,
            requested,
            filter,
            filtered,
            exposed_omitted,
            proof_harness_only,
        };
        let document = self.gap_list_document(snapshot, &scope, items, &page)?;
        // A listing whose non-pageable shell (for example an omission
        // disclosure alone) outgrows the ceiling cannot be narrowed by
        // paging; fail closed naming what the caller can change (#6021,
        // #9895).
        let bytes = document_bytes(&document)?;
        if bytes > super::MAX_TOOL_DOCUMENT_BYTES {
            return Err(AttemptFailure::new(
                CODE_RESULT_TOO_LARGE,
                format!(
                    "gap list cannot fit even one wire-fitting page: its non-pageable disclosure renders {bytes} bytes against the {}-byte page ceiling",
                    super::MAX_TOOL_DOCUMENT_BYTES
                ),
                recovery_for_document(),
            )
            .with_data(json!({ "current_snapshot_id": snapshot.snapshot_id })));
        }
        bounded_document(document, RECOVERY_GAP_LIST_TOO_LARGE)
    }

    /// Assemble the gap-list document around a page of item summaries.
    /// The scope carries the caller-narrowed filter echoed verbatim and the
    /// narrowed-set count the page walks, while `selected` stays the full
    /// stored-selection count so the document never lies about what
    /// filtering removed (#7464).
    fn gap_list_document(
        &self,
        snapshot: &Snapshot,
        scope: &GapListScope<'_>,
        items: Vec<Value>,
        page: &GapPage,
    ) -> Result<Value, AttemptFailure> {
        let selection = scope.selection;
        let filter = scope.filter;
        let mut continuation = json!({
            "tool": "ripr_get_gap",
            "resource_template": "ripr://gap/{canonical_id}",
        });
        // The omission list is windowed independently of the item page: a
        // past-end offset is an empty disclosed window, never a renumbered
        // one (#9360).
        let omitted_start = page.omitted_offset.min(selection.omitted.len());
        let mut omitted_window = Vec::new();
        let mut omitted_bytes = 0usize;
        for item in &selection.omitted[omitted_start..] {
            let entry = json!({
                "canonical_id": item.canonical_id,
                "reason": omitted_reason_as_str(item.reason),
            });
            // One byte per joining comma keeps the accounting exact.
            let cost = document_bytes(&entry)?.saturating_add(1);
            if omitted_window.len() >= OMITTED_WINDOW
                || (!omitted_window.is_empty()
                    && omitted_bytes.saturating_add(cost) > OMITTED_WINDOW_BYTES)
            {
                break;
            }
            omitted_bytes = omitted_bytes.saturating_add(cost);
            omitted_window.push(entry);
        }
        let omitted_end = omitted_start + omitted_window.len();
        let omitted_next = (omitted_end < selection.omitted.len()).then_some(omitted_end);
        // By default each route keeps the other window for compatibility.
        // The opt-in puts the other axis at its disclosed past-end offset;
        // callers save and walk both routes to retain every identity.
        let replay_arguments = |offset: usize, omitted_offset: usize| {
            let mut arguments = json!({
                "snapshot_id": snapshot.snapshot_id,
                "offset": offset,
            });
            if omitted_offset > 0 {
                arguments["omitted_offset"] = json!(omitted_offset);
            }
            if page.independent_pages {
                arguments["independent_pages"] = json!(true);
            }
            for (name, value) in filter.arguments().as_object().cloned().unwrap_or_default() {
                arguments[name] = value;
            }
            if let Some(limit) = page.limit {
                arguments["limit"] = json!(limit);
            }
            arguments
        };
        if let Some(next_omitted) = omitted_next {
            continuation["next_omitted_page"] = json!({
                "tool": "ripr_list_gaps",
                "arguments": replay_arguments(
                    if page.independent_pages { scope.filtered } else { page.offset },
                    next_omitted,
                ),
            });
        }
        if let Some(next_offset) = page.next_offset {
            // The generated route pins the snapshot identity and the caller
            // filters: a refresh between pages fails closed with
            // stale_snapshot instead of silently mixing snapshots, and the
            // narrowed walk resumes narrowed (#6021 review, #7464). The
            // default keeps the requested omission window (#9360 review).
            let arguments = replay_arguments(
                next_offset,
                if page.independent_pages {
                    selection.omitted.len()
                } else {
                    page.omitted_offset
                },
            );
            continuation["next_page"] = json!({
                "tool": "ripr_list_gaps",
                "arguments": arguments,
            });
        }
        let mut outcome = json!({
            "kind": snapshot.outcome.kind.as_str(),
            "label": snapshot.outcome.kind.plain_label(),
            "limitations": snapshot
                .outcome
                .limitations
                .iter()
                .map(|limitation| limitation.kind.as_str())
                .collect::<Vec<_>>(),
        });
        // Closed gap: every selected item is an `exposed` item the shared seam
        // gate refused as already gripped, so the default listing is empty
        // because nothing remains to do. The typed `kind` stays
        // `complete_with_findings` (findings exist, all already pinned); the
        // label must not say "findings below" over an empty list.
        if snapshot.outcome.kind == AnalysisOutcomeKind::CompleteWithFindings
            && scope.exposed_omitted > 0
            // Fail closed: an overflowed budget omits items this list cannot
            // see, and a narrowed list says nothing about the rest.
            && selection.omitted.is_empty()
            // An owner opt-out withholds a finding no item serves and no test
            // was shown to grip, so the snapshot is not all-clear.
            && snapshot.withheld.is_empty()
            && snapshot.items.len() == selection.selected.len()
            && scope.filter.file.is_none()
            && scope.filter.language.is_none()
            && scope.filter.repair_ready.is_none()
            && scope.filter.class.is_none()
            && snapshot
                .items
                .iter()
                .filter(|item| {
                    selection
                        .selected_ids()
                        .any(|id| id == item.canonical_id.as_str())
                })
                .all(|item| GapListFilter::default().excludes_exposed_by_default(item))
        {
            outcome["label"] =
                json!("no test gap found: every finding is already gripped by existing tests");
        }
        // #13280: a zero-item no-scope snapshot examined no behavior, from
        // either capture source (#13096); say so beside the typed kind so
        // zero items never read as clean.
        if snapshot_examined_no_behavior(snapshot) {
            outcome["analysis_status"] = json!("not_analyzed");
            outcome["clean"] = json!(false);
        }
        // #14138: a snapshot whose every finding an owner opted out serves no
        // item; it is withheld, not clean.
        let owner_opt_outs = snapshot.owner_opt_out_disclosure();
        if snapshot.items.is_empty() && owner_opt_outs.is_some() {
            outcome["clean"] = json!(false);
        }
        let mut document = json!({
            "schema_version": GAP_LIST_SCHEMA_VERSION,
            "snapshot_id": snapshot.snapshot_id,
            "requested_snapshot_id": scope.requested,
            "outcome": outcome,
            "snapshot_profile_budget_identity": selection.snapshot_profile_budget_identity,
            "selection_basis_version": selection.selection_basis_version,
            "budget": {
                "max_items_per_workspace_response": snapshot.budget.max_items_per_workspace_response,
                "max_items_per_document": snapshot.budget.max_items_per_document,
                "max_serialized_bytes": snapshot.budget.max_serialized_bytes,
                "max_inline_detail_bytes": snapshot.budget.max_inline_detail_bytes,
            },
            "total": selection.total_canonical_items,
            "eligible": selection.eligible_items,
            "selected": selection.selected.len(),
            "filtered": scope.filtered,
            "filters": filter.document(),
            "omitted": selection.omitted.len(),
            "selected_bytes": selection.selected_bytes,
            "complete_bytes": selection.complete_bytes,
            "overflowed": selection.overflowed,
            "overflow_reasons": selection
                .overflow_reasons
                .iter()
                .map(|reason| overflow_reason_as_str(*reason))
                .collect::<Vec<_>>(),
            "items": items,
            "page": {
                "offset": page.offset,
                "limit": page.limit,
                "returned": page.returned,
                "has_more": page.has_more,
                "next_offset": page.next_offset,
            },
            "omitted_items": omitted_window,
            "omitted_page": {
                "offset": page.omitted_offset,
                "returned": omitted_window.len(),
                "has_more": omitted_next.is_some(),
                "next_offset": omitted_next,
            },
            "continuation": continuation,
            "claim_boundary": "Bounded working-set projection over one completed snapshot. Selection is the shared CLI/LSP budget authority; omitted identities and reasons are disclosed, never silently truncated, and no business-risk ranking is inferred. Filters narrow the stored selection over commit-time facts before paging; they never widen it.",
            "limitations": [
                "summaries carry identity, location, and the commit-time repair-readiness projection only; read one item with ripr_get_gap or ripr://gap/{canonical_id} for complete evidence",
                "the list is deterministic for its snapshot identity; a refresh replaces the snapshot and its identities",
            ],
        });
        // Additive (#12921): the filtered items reached only by a proof harness
        // ripr does not evaluate. A subset of the `no_static_path` items and
        // never test coverage; absent when zero.
        if scope.proof_harness_only > 0 {
            document["proof_harness_only"] = json!(scope.proof_harness_only);
        }
        // Additive (#14138): findings `ripr check` withholds for an owner
        // opt-out are not items; disclose their count and reason. Absent when
        // zero. `total`, `selected` and `items` count served items only.
        if let Some(disclosure) = owner_opt_outs {
            document["owner_opt_outs"] = disclosure;
        }
        // Additive (#14327): with no `class` filter the list leaves out
        // `exposed` items refused as `seam_already_gripped`. Disclose the
        // count and the route; absent when zero or when `class` was named.
        // `total`, `eligible`, `selected` and `outcome` still describe the
        // whole snapshot; only `filtered` and `items` narrow.
        if scope.exposed_omitted > 0 {
            document["exposed_omitted"] = json!(scope.exposed_omitted);
            document["exposed_route"] =
                json!("call ripr_list_gaps with class: \"exposed\" to list them");
        }
        Ok(document)
    }

    /// One canonical item's complete bounded evidence.
    pub(crate) fn get_gap(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
    ) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        let item = snapshot.require_item(canonical_id)?;
        let mut document = item.document(&snapshot.snapshot_id);
        // A live session transaction binds the reserved repair-attempt link;
        // without one the link stays the explicit null the projection sets.
        if let Some(attempt_id) =
            self.live_repair_attempt(&snapshot.snapshot_id, &item.canonical_id)
            && let Some(links) = document
                .pointer_mut("/item/links")
                .and_then(Value::as_object_mut)
        {
            links.insert(
                "repair_attempt".to_string(),
                Value::from(format!("ripr://repair-attempt/{attempt_id}")),
            );
            links.remove("repair_attempt_note");
        }
        bounded_document(document, &snapshot.gap_item_recovery)
    }

    /// Capture the document and its overflow recovery during one immutable
    /// session read. Callers keep the same session lock through this read;
    /// envelope construction needs no second lock or current-state lookup.
    pub(crate) fn get_gap_with_recovery(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
    ) -> Result<(Value, String), AttemptFailure> {
        let document = self.get_gap(canonical_id, requested)?;
        let snapshot = self.active_snapshot(requested)?;
        Ok((document, snapshot.gap_item_recovery.clone()))
    }

    /// Whether the current completed snapshot holds an item with exactly this
    /// canonical id. Route disambiguation only; it reports no failure.
    pub(crate) fn has_current_item(&self, canonical_id: &str) -> bool {
        self.active_snapshot(None)
            .is_ok_and(|snapshot| snapshot.item(canonical_id).is_some())
    }

    /// The earliest producer limitation for one canonical item of the current
    /// completed snapshot (`ripr_get_top_limitation`,
    /// `ripr://gap/{canonical_id}/limitation`). Reads committed facts only:
    /// the same stale-snapshot and unknown-item failures as the gap read, and
    /// no analysis rerun.
    pub(crate) fn get_limitation(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
    ) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(requested)?;
        let item = snapshot.require_item(canonical_id)?;
        bounded_document(
            item.limitation_document(&snapshot.snapshot_id),
            RECOVERY_LIMITATION_TOO_LARGE,
        )
    }

    /// The `ripr://snapshot/{snapshot_id}` evidence resource: snapshot
    /// identity, typed outcome, the full item index, and the stored selection
    /// summary — not the full evidence graph.
    pub(crate) fn snapshot_document(&self, requested: &str) -> Result<Value, AttemptFailure> {
        let snapshot = self.active_snapshot(Some(requested))?;
        let selection = &snapshot.selection;
        let mut outcome = serde_json::to_value(&snapshot.outcome).map_err(|error| {
            AttemptFailure::new(
                CODE_ANALYSIS_FAILED,
                format!("serialize analysis outcome: {error}"),
                "retry with ripr_refresh",
            )
        })?;
        // #14138: like the gap list, an all-withheld snapshot is not clean.
        let owner_opt_outs = snapshot.owner_opt_out_disclosure();
        if snapshot.items.is_empty() && owner_opt_outs.is_some() {
            outcome["clean"] = json!(false);
        }
        let mut document = json!({
            "schema_version": SNAPSHOT_SCHEMA_VERSION,
            "snapshot_id": snapshot.snapshot_id,
            "outcome": outcome,
            "items": snapshot
                .items
                .iter()
                .map(|item| item.list_summary.clone())
                .collect::<Vec<_>>(),
            "selection": {
                "snapshot_profile_budget_identity": selection.snapshot_profile_budget_identity,
                "selection_basis_version": selection.selection_basis_version,
                "total": selection.total_canonical_items,
                "eligible": selection.eligible_items,
                "selected": selection.selected.len(),
                "omitted": selection.omitted.len(),
                "selected_bytes": selection.selected_bytes,
                "complete_bytes": selection.complete_bytes,
                "overflowed": selection.overflowed,
                "overflow_reasons": selection
                    .overflow_reasons
                    .iter()
                    .map(|reason| overflow_reason_as_str(*reason))
                    .collect::<Vec<_>>(),
            },
            "continuation": {
                "list_tool": "ripr_list_gaps",
                "item_resource_template": "ripr://gap/{canonical_id}",
            },
            "claim_boundary": "Bounded snapshot evidence for one completed analysis. The outcome is typed producer state; a later refresh supersedes this snapshot and its identity.",
            "limitations": [
                "item entries are identities and locations, not evidence; read one item through ripr_get_gap or ripr://gap/{canonical_id}",
            ],
        });
        // Additive (#14138): owner opt-out withheld count and reason.
        if let Some(disclosure) = owner_opt_outs {
            document["owner_opt_outs"] = disclosure;
        }
        bounded_document(document, RECOVERY_SNAPSHOT_TOO_LARGE)
    }

    /// Session block for `ripr_workspace_status`. Facts only: no evidence
    /// detail, per progressive disclosure.
    pub(crate) fn session_document(&self, profile: &SessionProfile) -> Value {
        let last_completed = self.last_good.as_ref().map(|snapshot| {
            let mut summary = json!({
                "snapshot_id": snapshot.snapshot_id,
                "outcome_kind": snapshot.outcome.kind.as_str(),
                "finding_count": snapshot.outcome.counts.finding_count,
                "total_items": snapshot.selection.total_canonical_items,
            });
            // #13096: the status session block is the other primary place an
            // agent reads `finding_count: 0`; an empty-scope snapshot from
            // either source examined no behavior, so say so beside the
            // count, using the same predicate as the refresh and gap-list
            // surfaces.
            if snapshot_examined_no_behavior(snapshot) {
                summary["analysis_status"] = json!("not_analyzed");
                summary["clean"] = json!(false);
            }
            disclose_owner_opt_outs(&mut summary, snapshot);
            tag_source(summary, snapshot)
        });
        let analysis_outcome = self
            .last_good
            .as_ref()
            .and_then(|snapshot| serde_json::to_value(&snapshot.outcome).ok())
            .unwrap_or(Value::Null);
        let last_known_good = self
            .last_good
            .as_ref()
            .map(|snapshot| tag_source(json!({ "snapshot_id": snapshot.snapshot_id }), snapshot));
        let last_failure = self
            .last_failure
            .as_ref()
            .map(|failure| failure.value())
            .unwrap_or(Value::Null);
        // Base-less callers keep the unchanged v1 shape: `base_revision` and
        // the `explicit` base value exist only after an explicit-base refresh.
        let mut desired_input = json!({
            "kind": "workspace_diff",
            "base": "default_branch",
            "mode": profile.mode,
            "scope": "diff",
        });
        if let Some(base) = &self.desired_base {
            desired_input["base"] = json!("explicit");
            desired_input["base_revision"] = json!(base);
        }
        // Source-less callers keep the unchanged v1 shape: `source` appears
        // only after a worktree refresh was requested (#7357).
        if self.desired_source == RefreshSource::Worktree {
            desired_input["source"] = json!(RefreshSource::WORKTREE_NAME);
        }
        let mut document = json!({
            "schema_version": SESSION_SCHEMA_VERSION,
            "attempt_state": self.attempt_state(),
            "current_attempt": if self.in_flight {
                Value::from("in_flight")
            } else {
                Value::Null
            },
            "current_desired_input": desired_input,
            "last_completed_snapshot": last_completed,
            "last_known_good": last_known_good,
            "last_failure": last_failure,
            "scope": self
                .last_good
                .as_ref()
                .and_then(|snapshot| scope_disclosure(snapshot))
                .unwrap_or(Value::Null),
            "freshness": {
                "state": freshness_state(self),
                "note": "the server does not watch the worktree; the snapshot is current as of its last completed ripr_refresh, a later failed attempt leaves it unverified for that attempt, so refresh again after edits",
            },
            "analysis_outcome": analysis_outcome,
            "profile": profile.document(),
            "limitations": profile
                .session_limitation()
                .into_iter()
                .chain([
                    "the session is in-memory: restarting the server drops the snapshot unless a new ripr_refresh commits one",
                ])
                .collect::<Vec<_>>(),
        });
        // Additive (#6475): per-language completeness from the committed
        // snapshot's aggregate view. Absent without a snapshot or a view, so
        // consumers that ignore the field see the unchanged v1 shape.
        if let Some(view) = self
            .last_good
            .as_ref()
            .and_then(|snapshot| snapshot.language_view.as_ref())
        {
            document["language_completeness"] = language_completeness_document(view);
        }
        document
    }
}

/// `[{language, status}]` in label order, straight from the aggregate-owned
/// view: one row per canonical language label, with the closed status
/// spelling the aggregate records (`complete`, `complete_zero`, `partial`,
/// `unavailable`, `invalid`, `failed`, `unsupported`, `not_selected`,
/// `no_current_scope`).
fn language_completeness_document(
    view: &crate::analysis::language_outcome::LanguageCompletenessView,
) -> Value {
    Value::Array(
        view.rows
            .iter()
            .map(|row| json!({ "language": row.label, "status": row.status.as_str() }))
            .collect(),
    )
}

/// Guard that clears [`WorkspaceSession::in_flight`] on every terminal path.
/// rmcp awaits a handler future to completion on request cancellation, but
/// transport teardown can still drop the task while the analysis worker
/// runs; without the guard a dropped handler would leave `in_flight` set
/// and fail every later refresh closed with `analysis_in_flight`.
pub(crate) struct InFlightAttempt {
    session: Arc<Mutex<WorkspaceSession>>,
    committed: bool,
}

impl InFlightAttempt {
    pub(crate) fn new(session: Arc<Mutex<WorkspaceSession>>) -> Self {
        Self {
            session,
            committed: false,
        }
    }

    /// The handler committed the attempt outcome itself; `Drop` becomes a
    /// no-op and the normal path owns the state transition.
    pub(crate) fn disarm(&mut self) {
        self.committed = true;
    }
}

impl Drop for InFlightAttempt {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if let Ok(mut session) = self.session.try_lock() {
            session.in_flight = false;
            return;
        }
        // The lock is momentarily held by a concurrent projection; reset on
        // the runtime instead of leaving the session stuck in flight.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let session = self.session.clone();
            let _reset = runtime.spawn(async move {
                let mut session = session.lock().await;
                session.in_flight = false;
            });
        }
    }
}

/// The typed scope disclosure for one committed snapshot (#5995), mirroring
/// the LSP session's limits-note wording family: the refresh analyzes only
/// the committed default-branch diff, so when routed source or test files
/// carried uncommitted edits at analysis time (RIPR-SPEC-0112's producer
/// fact), those edits are outside every served document — a dirty-tree
/// `no_scope` with zero findings must never read as all-clear. When
/// untracked files exist, the note never offers bare `--worktree` as the
/// remedy: they are invisible to both the committed diff and `--worktree`
/// (#5258), so the disclosure names staging or an explicit diff instead,
/// the same contract as the human note. The in-protocol expansion is the
/// explicit `source: "worktree"` refresh argument (#7357).
fn scope_disclosure(snapshot: &Snapshot) -> Option<Value> {
    if snapshot.source == RefreshSource::Worktree {
        return Some(worktree_scope_disclosure(snapshot));
    }
    let mut disclosure = tracked_scope_disclosure(snapshot);
    if disclosure.is_none() {
        disclosure = explicit_base_scope_disclosure(snapshot);
    }
    let scope = &snapshot.scope;
    if scope.ignored.is_empty() {
        return disclosure;
    }
    const NAMED_PATHS: usize = 3;
    // #9604 batch G finding 34: the ignored-files wording names the languages
    // the snapshot actually analyzed, derived from the committed findings, so
    // a Python or five-language workspace is not mislabeled "Rust".
    let language_label = analyzed_language_label(&snapshot.findings);
    let ignored_edits = json!({
        "files": scope.ignored.iter().take(NAMED_PATHS).collect::<Vec<_>>(),
        "total": scope.ignored.len(),
        "more": scope.ignored.len().saturating_sub(NAMED_PATHS),
        "languages_analyzed": language_label,
        "remedy": format!("gitignored {language_label} files were excluded and not analyzed; neither the committed diff nor plain `--worktree` sees them. Stage them with `git add -f <paths>` (or `git add -f -N <paths>` force intent-to-add) and rerun `ripr check --worktree`, or pass an explicit `--diff`"),
    });
    let base = disclosure.get_or_insert_with(|| {
        json!({
            "analyzed": analyzed_label(snapshot),
            "ignored_files": "outside this analysis",
            "note": format!("gitignored {language_label} files were excluded and are not analyzed by this snapshot"),
        })
    });
    base["ignored_edits"] = ignored_edits;
    disclosure
}

/// The scope disclosure for a saved tracked-worktree snapshot (#7357). It
/// always exists: the snapshot never covers unsaved editor buffers or
/// gitignored files, and never analyzes untracked files as findings (the seam
/// inventory reads untracked Rust files and binds their bytes into the
/// commitment), so a clean or empty result is never an all-clear. When the findings and the seam inventory were shown to have
/// consumed the same Rust source bytes it says so and repair cards stay
/// available behind their per-item gates; otherwise it names why custody is
/// not established, withholds cards and claims no currentness beyond the
/// refresh that produced it.
fn worktree_scope_disclosure(snapshot: &Snapshot) -> Value {
    const NAMED_PATHS: usize = 3;
    let scope = &snapshot.scope;
    let analyzed = match &snapshot.base {
        Some(base) => format!("saved tracked-worktree diff against base `{base}`"),
        None => "saved tracked-worktree diff against the default branch".to_string(),
    };
    let mut disclosure = match &snapshot.custody {
        SourceCustody::Established { .. } => json!({
            "analyzed": analyzed,
            "uncommitted_edits": "saved tracked edits included",
            "note": "this snapshot analyzed saved staged and unstaged tracked edits. The findings producer and the seam inventory recorded the same raw Rust source bytes for the analyzed files, and that commitment is part of the snapshot identity, so a repair card or readiness never mixes two saved states; unsaved editor buffers and gitignored files are outside it, and untracked files are never analyzed as findings (the seam inventory reads untracked Rust files, so their bytes are bound into the commitment). The server does not watch the worktree: edits after the refresh are not detected, so refresh again",
            "consumed_source_commitment": "established",
            "repair_cards": "available",
        }),
        SourceCustody::NotEstablished { .. }
        | SourceCustody::NotApplicable
        | SourceCustody::CommittedOverUncommitted { .. } => json!({
            "analyzed": analyzed,
            "uncommitted_edits": "saved tracked edits included",
            "note": format!(
                "this snapshot analyzed saved staged and unstaged tracked edits as the producer read them during the refresh; unsaved editor buffers and gitignored files are outside it, and untracked files are never analyzed as findings. The consumed source bytes of the findings and the seam inventory were not shown to agree{}, so edits after the refresh are not detected (refresh again) and repair cards and repair readiness are withheld",
                match &snapshot.custody {
                    SourceCustody::NotEstablished { reason } => format!(" ({reason})"),
                    SourceCustody::Established { .. }
                    | SourceCustody::NotApplicable
                    | SourceCustody::CommittedOverUncommitted { .. } => String::new(),
                }
            ),
            "consumed_source_commitment": "not_established",
            "repair_cards": "withheld",
        }),
    };
    if !scope.untracked.is_empty() {
        let named = scope
            .untracked
            .iter()
            .take(NAMED_PATHS)
            .cloned()
            .collect::<Vec<_>>();
        let more = scope.untracked.len().saturating_sub(NAMED_PATHS);
        let listing = if more > 0 {
            format!("{} and {more} more", named.join(", "))
        } else {
            named.join(", ")
        };
        disclosure["untracked_edits"] = json!({
            "files": named,
            "total": scope.untracked.len(),
            "more": more,
            "listing_example": listing,
            "remedy": "untracked files are invisible to this analysis; stage them (`git add -N <paths>` intent-to-add is enough) and rerun ripr_refresh with source `worktree`",
        });
    }
    if !scope.ignored.is_empty() {
        let language_label = analyzed_language_label(&snapshot.findings);
        let named = scope.ignored.iter().take(NAMED_PATHS).collect::<Vec<_>>();
        disclosure["ignored_edits"] = json!({
            "files": named,
            "total": scope.ignored.len(),
            "more": scope.ignored.len().saturating_sub(NAMED_PATHS),
            "languages_analyzed": language_label,
            "remedy": format!("gitignored {language_label} files were excluded and not analyzed; stage them with `git add -f -N <paths>` (force intent-to-add) and rerun ripr_refresh with source `worktree`"),
        });
    }
    disclosure
}

/// The languages the snapshot actually analyzed, for scope-disclosure wording
/// (#9604 batch G finding 34): derived from the committed findings so a
/// Python-only or five-language workspace is not mislabeled "Rust". A snapshot
/// with zero findings cannot name a language from evidence; the wording falls
/// back to "source" rather than guessing.
fn analyzed_language_label(findings: &[crate::domain::Finding]) -> String {
    let mut languages = findings
        .iter()
        .filter_map(|finding| finding.language)
        .collect::<Vec<_>>();
    languages.sort_by_key(|language| language.as_str());
    languages.dedup();
    match languages.as_slice() {
        [] => "source".to_string(),
        [only] => only.display_name().to_string(),
        _ => "mixed-language".to_string(),
    }
}

/// What the snapshot analyzed: the default-branch diff, or the diff against
/// the explicit `base` the refresh requested.
fn analyzed_label(snapshot: &Snapshot) -> String {
    match &snapshot.base {
        Some(base) => format!("committed diff against base `{base}`"),
        None => "committed default-branch diff".to_string(),
    }
}

/// #9190: a clean committed snapshot still names the explicit base it analyzed
/// so refresh `scope` is not null when the client passed `base`.
fn explicit_base_scope_disclosure(snapshot: &Snapshot) -> Option<Value> {
    let base = snapshot.base.as_ref()?;
    Some(json!({
        "analyzed": analyzed_label(snapshot),
        "analyzed_base": base,
        "uncommitted_edits": "outside this analysis",
        "note": "this snapshot analyzed the committed diff against the named base; no tracked edits were outside that analysis",
    }))
}

fn tracked_scope_disclosure(snapshot: &Snapshot) -> Option<Value> {
    let facts = tracked_scope_facts_disclosure(snapshot);
    let SourceCustody::CommittedOverUncommitted { reason } = &snapshot.custody else {
        return facts;
    };
    // The checkout can change after the findings ran even when it was clean
    // then, so the withheld state is disclosed without an uncommitted-edit fact.
    let mut disclosure = facts.unwrap_or_else(|| {
        json!({
            "analyzed": analyzed_label(snapshot),
            "uncommitted_edits": "outside this analysis",
            "note": "this snapshot reads each file as committed at HEAD",
        })
    });
    let note = disclosure
        .get("note")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string();
    let withheld = format!(
        "Repair cards and repair readiness are withheld for this snapshot because the findings read committed content while the seam inventory reads the checkout's current Rust files ({reason}). {}",
        committed_withheld_remedy(reason)
    );
    let withheld_note = json!(if note.is_empty() {
        withheld
    } else {
        format!("{note}. {withheld}")
    });
    if let Some(object) = disclosure.as_object_mut() {
        object.insert("note".to_string(), withheld_note);
        object.insert(
            "consumed_source_commitment".to_string(),
            json!("not_established"),
        );
        object.insert("repair_cards".to_string(), json!("withheld"));
    }
    Some(disclosure)
}

fn tracked_scope_facts_disclosure(snapshot: &Snapshot) -> Option<Value> {
    let scope = &snapshot.scope;
    const NAMED_PATHS: usize = 3;
    if !scope.uncommitted_edits {
        return None;
    }
    let named = scope
        .untracked
        .iter()
        .take(NAMED_PATHS)
        .cloned()
        .collect::<Vec<_>>();
    let more = scope.untracked.len().saturating_sub(NAMED_PATHS);
    if scope.untracked.is_empty() {
        return Some(json!({
            "analyzed": analyzed_label(snapshot),
            "uncommitted_edits": "outside this analysis",
            "note": "staged and unstaged tracked edits are outside the analyzed scope of this snapshot; analyze them with ripr_refresh source `worktree` or `ripr check --worktree --format json` in the repository",
        }));
    }
    let listing = if more > 0 {
        format!("{} and {more} more", named.join(", "))
    } else {
        named.join(", ")
    };
    Some(json!({
        "analyzed": analyzed_label(snapshot),
        "uncommitted_edits": "outside this analysis",
        "note": "this snapshot reads each file as committed at HEAD; ripr_refresh source `worktree` (or `ripr check --worktree --format json`) adds staged and unstaged tracked edits only. Untracked files are invisible to both; stage them (`git add <paths>`, or `git add -N <paths>` intent-to-add makes a new file visible to `--worktree`) and rerun, or pass an explicit `--diff`",
        "untracked_edits": {
            "files": named,
            "total": scope.untracked.len(),
            "more": more,
            "listing_example": listing,
            "remedy": "stage them (`git add <paths>`, or `git add -N <paths>`) and rerun `ripr check --worktree`, or pass an explicit diff",
        },
    }))
}

/// Tag a snapshot summary with its captured source (#7357). Committed
/// summaries keep the unchanged v1 shape; only a worktree capture adds it.
fn tag_source(mut summary: Value, snapshot: &Snapshot) -> Value {
    if snapshot.source == RefreshSource::Worktree {
        summary["source"] = json!(RefreshSource::WORKTREE_NAME);
    }
    summary
}

/// A zero-item snapshot whose outcome kind says no behavior was examined
/// (`no_scope`, `no_changed_lines`, `no_behavioral_candidates`), whatever
/// its capture source. The `analysis_status`/`clean` fields on the refresh,
/// gap-list and status surfaces describe this outcome, not the source
/// (#13096, #13280): a complete-clean result and a filtered or past-end page
/// over a nonempty snapshot never qualify.
fn snapshot_examined_no_behavior(snapshot: &Snapshot) -> bool {
    snapshot.outcome.kind.is_empty_scope() && snapshot.items.is_empty()
}

/// #14138: the refresh and status snapshot summaries carry `finding_count`
/// (the producer count, withheld findings included) beside `total_items`
/// (served items only). Name the difference, and say a snapshot whose every
/// finding is withheld is not clean. Absent when nothing is withheld.
fn disclose_owner_opt_outs(summary: &mut Value, snapshot: &Snapshot) {
    if let Some(disclosure) = snapshot.owner_opt_out_disclosure() {
        if snapshot.items.is_empty() {
            summary["clean"] = json!(false);
        }
        summary["owner_opt_outs"] = disclosure;
    }
}

/// The committed variant of `snapshot_examined_no_behavior`: only a committed
/// capture carries the
/// `empty_scope_hint`, whose cause sentence and base/source retry wording
/// describe a committed diff. A worktree snapshot gets the primary fields
/// but never that hint.
fn snapshot_analyzed_no_behavior(snapshot: &Snapshot) -> bool {
    snapshot_examined_no_behavior(snapshot) && snapshot.source == RefreshSource::Committed
}

/// #11213: a committed snapshot that analyzed nothing (`no_scope`,
/// `no_changed_lines`, `no_behavioral_candidates` with zero items) reads like
/// an all-clear unless it says why and which arguments widen it. The hint is
/// additive and never changes the outcome kind or any verdict: it names the
/// two honest causes (the default base resolved to the analyzed commit, or the
/// diff holds no analyzable change) and the `base`/`source` arguments to pass.
fn empty_scope_hint(session: &WorkspaceSession) -> Option<Value> {
    let snapshot = session.last_good.as_ref()?;
    if !snapshot_analyzed_no_behavior(snapshot) {
        return None;
    }
    // #12416: the cause and retry wording live in the shared
    // `AnalysisOutcomeKind` owner; the LSP scope disclosure consumes the
    // same cause sentence, so the surfaces cannot drift. The bytes are the
    // pre-refactor hint wording, pinned by the tests below.
    // #13273: the sentence explains THIS snapshot's base, never a later
    // request's: a failed attempt can move `session.desired_base` while the
    // retained snapshot and its source stay unchanged. Same snapshot-first
    // rule as the `verify` route above. The failed request stays honest
    // through `requested_base` and `attempt.failure`, untouched here.
    let why = snapshot.outcome.kind.empty_scope_cause_sentence(
        snapshot.base.as_deref(),
        crate::analysis_outcome::EmptyScopeDiffAuthority::CommittedSnapshot,
    );
    let mut hint = json!({
        "why": why,
        "pass_base": AnalysisOutcomeKind::EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE,
        "pass_source": AnalysisOutcomeKind::EMPTY_SCOPE_MCP_SOURCE_RETRY_ROUTE,
    });
    // #13096: a base-less empty scope most often means the default base
    // resolved to the analyzed commit. Name the concrete last-commit retry so
    // the agent is told which base to pass. Nothing is inferred or run, and a
    // `HEAD~1` that does not exist fails closed with a typed base failure.
    if snapshot.base.is_none() && !snapshot.outcome.kind.is_no_behavioral_candidates() {
        hint["pass_base_last_commit"] =
            json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_LAST_COMMIT_RETRY_ROUTE);
    }
    Some(hint)
}

/// #13096 worktree leg: a worktree snapshot whose saved diff changed files
/// but held no behavior candidate (most often only tests were edited after
/// the production change was committed onto the base) says `not_analyzed`
/// with no route out. The CLI names the base retry for the same state
/// (#13036); this is the MCP counterpart. Additive, worktree-only, and it
/// never changes the outcome kind: the committed `empty_scope_hint` and its
/// source wording stay committed-only.
fn worktree_base_hint(session: &WorkspaceSession) -> Option<Value> {
    let snapshot = session.last_good.as_ref()?;
    if snapshot.source != RefreshSource::Worktree
        || !snapshot.items.is_empty()
        || !snapshot.outcome.kind.is_no_behavioral_candidates()
    {
        return None;
    }
    let why = snapshot.outcome.kind.empty_scope_cause_sentence(
        snapshot.base.as_deref(),
        crate::analysis_outcome::EmptyScopeDiffAuthority::SavedWorktree,
    );
    Some(json!({
        "why": why,
        "pass_base": AnalysisOutcomeKind::EMPTY_SCOPE_MCP_WORKTREE_BASE_RETRY_ROUTE,
    }))
}

/// The refresh-time attempt document returned by `ripr_refresh`.
pub(crate) fn refresh_document(session: &WorkspaceSession) -> Value {
    let snapshot = session.last_good.as_ref().map(|snapshot| {
        let mut summary = json!({
            "snapshot_id": snapshot.snapshot_id,
            "outcome_kind": snapshot.outcome.kind.as_str(),
            "finding_count": snapshot.outcome.counts.finding_count,
            "total_items": snapshot.selection.total_canonical_items,
            "list_route": "ripr_list_gaps",
            "snapshot_resource": format!("ripr://snapshot/{}", snapshot.snapshot_id),
        });
        // #13096: an empty-scope snapshot completed without examining any
        // behavior, from either capture source. Say so in the primary
        // fields an agent reads first, not only in the later
        // `empty_scope_hint` (which stays committed-only), so zero
        // findings never read as a clean result.
        if snapshot_examined_no_behavior(snapshot) {
            summary["analysis_status"] = json!("not_analyzed");
            summary["clean"] = json!(false);
        }
        disclose_owner_opt_outs(&mut summary, snapshot);
        tag_source(summary, snapshot)
    });
    // `requested_base` appears only when the request named one, so a base-less
    // refresh keeps the unchanged v1 shape.
    let mut document = json!({
        "schema_version": REFRESH_SCHEMA_VERSION,
        "attempt": {
            "state": session.attempt_state(),
            "failure": session
                .last_failure
                .as_ref()
                .map(|failure| failure.value())
                .unwrap_or(Value::Null),
        },
        "snapshot": snapshot,
        "scope": session
            .last_good
            .as_ref()
            .and_then(|snapshot| scope_disclosure(snapshot))
            .unwrap_or(Value::Null),
        "last_known_good": session
            .last_good
            .as_ref()
            .map(|snapshot| tag_source(json!({ "snapshot_id": snapshot.snapshot_id }), snapshot)),
        "claim_boundary": "One bounded static analysis attempt over the workspace diff. The server never edits source, executes verification or mutation commands, or loads project-local provider configuration.",
        "limitations": [
            "an attempt runs to a terminal state; MCP cancellation of the request does not roll back a running attempt and never manufactures a snapshot",
            "a cancelled refresh attempt still commits as a completed snapshot when it finishes; only transport teardown abandons an attempt before it commits",
        ],
    });
    // Top-level currentness so an agent need not parse `scope`: `true` only
    // when the snapshot's source is the saved worktree or the working tree
    // had no uncommitted edits outside the analysis; `false` after a failed
    // attempt or with edits the analysis cannot see; `null` with no snapshot
    // (audit finding 2).
    document["fresh_for_working_tree"] = match (&session.last_good, &session.last_failure) {
        (None, _) => Value::Null,
        (Some(_), Some(_)) => json!(false),
        (Some(snapshot), None) => {
            json!(snapshot.source == RefreshSource::Worktree || !snapshot.scope.uncommitted_edits)
        }
    };
    // The re-check follows the analysed subject: the retained snapshot's base,
    // else the caller's latest request (#13196).
    // Select the snapshot first and keep its `None`: a retained default-base
    // snapshot must not inherit a later failed request's base.
    document["verify"] =
        super::repair::verify_after_editing_tests(match session.last_good.as_ref() {
            Some(snapshot) => snapshot.base.as_deref(),
            None => session.desired_base.as_deref(),
        });
    if let Some(base) = &session.desired_base {
        document["requested_base"] = json!(base);
    }
    if let Some(hint) = empty_scope_hint(session) {
        document["empty_scope_hint"] = hint;
    }
    if let Some(hint) = worktree_base_hint(session) {
        document["worktree_base_hint"] = hint;
    }
    // #7357: requested and captured source are distinct facts. Both appear
    // only once a worktree source is involved, so source-less callers keep
    // the unchanged v1 shape.
    let captured_worktree = session
        .last_good
        .as_ref()
        .is_some_and(|snapshot| snapshot.source == RefreshSource::Worktree);
    if session.desired_source == RefreshSource::Worktree || captured_worktree {
        document["requested_source"] = if session.desired_source_defaulted {
            json!(RefreshSource::DEFAULT_REQUEST_NAME)
        } else {
            json!(session.desired_source.as_str())
        };
        document["captured_source"] = session
            .last_good
            .as_ref()
            .map_or(Value::Null, |snapshot| json!(snapshot.source.as_str()));
    }
    document
}

/// The resolved analysis-configuration posture of the session (#6825): which
/// configuration `ripr_refresh` will run under. The read-only boundary
/// (ADR 0022) is untouched — the server still edits nothing and loads no
/// *provider* configuration; honoring the workspace's analysis
/// configuration is the same `load_for_root` resolution the CLI uses.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SessionConfigPosture {
    /// A workspace `ripr.toml` was read and parsed; `identity` is the
    /// fingerprint of its exact text.
    Loaded { identity: String },
    /// A `ripr.toml` entry is present but could not be read or parsed;
    /// refresh fails closed with `config_invalid`.
    DetectedNotLoaded,
    /// No config resolved; refresh runs on built-in defaults (marker-based
    /// language auto-enable is disclosed through `languages`).
    BuiltInDefaults,
}

/// The analysis profile facts for the session block, resolved from the
/// workspace's own configuration (#6825).
#[derive(Clone, Debug)]
pub(crate) struct SessionProfile {
    mode: &'static str,
    languages: Vec<String>,
    posture: SessionConfigPosture,
}

impl SessionProfile {
    /// Resolve the profile from the analyzed root. `None` (an unavailable
    /// root) keeps the built-in-default profile.
    pub(crate) fn resolve(root: Option<&Path>) -> Self {
        let Some(root) = root else {
            return Self::built_in();
        };
        match crate::config::load_for_root(root) {
            Ok(config) => {
                let languages = config
                    .languages()
                    .enabled()
                    .iter()
                    .map(|language| language.as_str().to_string())
                    .collect();
                let posture = match crate::config::loaded_config_identity(&config) {
                    Some(identity) => SessionConfigPosture::Loaded { identity },
                    None => SessionConfigPosture::BuiltInDefaults,
                };
                // The effective mode the refresh runs, through the same
                // `[analysis] mode` the check input applies (#14347).
                let mode = config
                    .analysis()
                    .mode()
                    .map_or(crate::app::Mode::Draft.as_str(), |mode| mode.as_str());
                Self {
                    mode,
                    languages,
                    posture,
                }
            }
            // A load failure with no config entry anywhere (for example the
            // marker-based language auto-enable refusing an unavailable
            // language on a feature-restricted build) is a defaults
            // posture; only a present-but-unloadable entry is
            // detected-not-loaded (#6825).
            Err(_) if crate::config::config_discovered_for_root(root) => Self {
                posture: SessionConfigPosture::DetectedNotLoaded,
                ..Self::built_in()
            },
            Err(_) => Self::built_in(),
        }
    }

    /// The built-in-default profile (an unavailable root, or the defaults
    /// fallback when the workspace config cannot load).
    fn built_in() -> Self {
        let languages = crate::config::RiprConfig::default()
            .languages()
            .enabled()
            .iter()
            .map(|language| language.as_str().to_string())
            .collect();
        Self {
            mode: "draft",
            languages,
            posture: SessionConfigPosture::BuiltInDefaults,
        }
    }

    fn document(&self) -> Value {
        let (project_config, support) = match &self.posture {
            SessionConfigPosture::Loaded { .. } => ("loaded", "project_config"),
            SessionConfigPosture::DetectedNotLoaded => ("detected_not_loaded", "built_in_defaults"),
            SessionConfigPosture::BuiltInDefaults => ("built_in_defaults", "built_in_defaults"),
        };
        let mut document = json!({
            "mode": self.mode,
            "languages": self.languages,
            "project_config": project_config,
            "support": support,
        });
        if let SessionConfigPosture::Loaded { identity } = &self.posture {
            document["config_identity"] = Value::from(identity.clone());
        }
        document
    }

    /// The session-block limitation naming the configuration posture, so a
    /// zero finding count is never mistaken for a language gate (#6825).
    fn session_limitation(&self) -> Option<&'static str> {
        match self.posture {
            SessionConfigPosture::Loaded { .. } => Some(
                "this profile resolved ripr.toml at server startup; each ripr_refresh re-resolves it and binds the config identity it used in the snapshot outcome, so a post-startup ripr.toml edit is visible to the next refresh before it is visible here",
            ),
            SessionConfigPosture::DetectedNotLoaded => Some(
                "project-local ripr.toml is detected but could not be loaded; refresh fails closed with config_invalid until it parses",
            ),
            SessionConfigPosture::BuiltInDefaults => Some(
                "no workspace ripr.toml was loaded at server startup; each ripr_refresh re-resolves it, so a ripr.toml added after startup applies to the next refresh before it is visible here",
            ),
        }
    }
}

/// Recovery for an invalid `RIPR_GIT_TIMEOUT` in the MCP server's environment
/// (#14386). The value is process environment, so only a restart reads a fix.
const MCP_GIT_TIMEOUT_RECOVERY: &str = "set RIPR_GIT_TIMEOUT in the MCP server's environment to a whole number of seconds (0 disables the deadline) or remove it, then restart the server and retry ripr_refresh";

/// The per-invocation git deadline every MCP refresh path runs with:
/// `RIPR_GIT_TIMEOUT` when set, else the `ripr check` default (#14386).
pub(crate) fn mcp_git_timeout() -> Result<Option<std::time::Duration>, String> {
    crate::app::env_or_default_git_timeout(std::env::var("RIPR_GIT_TIMEOUT"))
}

/// Run one bounded analysis through the shared check authority and bind it
/// into a snapshot. This is the only bridge from the session to the
/// producer: read-only static analysis, identical to what `ripr check` and
/// the LSP run in-process. The workspace's own configuration is honored
/// through the same `load_for_root` resolution the CLI uses (#6825): a
/// config file is loaded, and a config-less root keeps built-in defaults
/// (with the zero-config marker-based language auto-enable), so a
/// Python-enabled workspace analyzes identically over MCP and CLI.
pub(crate) fn run_check(
    root: &Path,
    root_identity: Option<&str>,
    base: Option<&str>,
    source: RefreshSource,
) -> Result<Snapshot, AttemptFailure> {
    // Config refusal is a terminal attempt too: install its context before
    // loading configuration so a pending signal cannot poison later retries.
    let attempt = || -> Result<Snapshot, AttemptFailure> {
        let config = crate::config::load_for_root(root).map_err(|error| {
            // #14451: the source-free summary every other machine surface
            // uses (location plus the parser's reason, #14441). The raw
            // message carries the TOML source excerpt and a CLI-only
            // "fix the error above" trailer, and was cut mid-word by the
            // detail bound.
            AttemptFailure::new(
                CODE_CONFIG_INVALID,
                format!(
                    "the workspace configuration could not be loaded: {}",
                    crate::config::config_error_summary(&error)
                ),
                format!(
                    "fix ripr.toml at the location the detail names (the detail gives the cause), then {}",
                    check_retry_recovery(root, base, source)
                ),
            )
        })?;
        // `RIPR_GIT_TIMEOUT` from the server's environment bounds each git
        // invocation like it does for `ripr check`, through the same parser
        // and default (#14386); an invalid value refuses, never a silent
        // default.
        let git_timeout = mcp_git_timeout().map_err(|error| {
            AttemptFailure::new(CODE_CONFIG_INVALID, error, MCP_GIT_TIMEOUT_RECOVERY)
        })?;
        let mut input = crate::app::CheckInput {
            root: PathBuf::from(root),
            base: base.map(str::to_string),
            git_timeout,
            ..Default::default()
        };
        // The repo's `[analysis]` table (mode, include_unchanged_tests) goes
        // through the same owner `ripr check` and the LSP use (#14347). A
        // refresh takes no per-call mode, so nothing here is explicit.
        crate::config::apply_to_check_input(
            &mut input,
            &config,
            crate::config::CheckInputExplicit::default(),
        );
        if source == RefreshSource::Worktree {
            return run_worktree_check(input, &config, root_identity, base);
        }
        let (output, language_view, findings_sources) =
            crate::app::check_workspace_with_config_typed(input, &config)
                .map_err(|error| check_failure(&error, root, base, RefreshSource::Committed))?;
        // The seam inventory is gathered once inside this bounded attempt and
        // feeds both consumers: the shared repair validator that decides each
        // item's repair readiness (#8717) and the repair-card seam bindings
        // (RIPR-SPEC-0215). Readiness is projected before the snapshot identity
        // is computed, so the identity binds the admission decision.
        #[cfg(test)]
        after_worktree_findings_hook::run();
        let inventory = super::repair_card::gather_seam_inventory(root, &config, &output.findings)?;
        // A committed refresh reads committed content for the findings but live
        // files for the inventory (#7357); only the shared custody owner may
        // say they agree.
        if let Some(reason) =
            committed_over_uncommitted_refusal(&output, &findings_sources, &inventory, || {
                dirty_rust_routed_paths(Path::new(root), git_timeout)
            })
        {
            let admission = super::repair_admission::SeamAdmission::withheld(
                &output.findings,
                super::repair_admission::SEAM_WORKTREE_SOURCE,
                &committed_card_withheld_detail(&reason),
            );
            let mut snapshot = Snapshot::from_output_with_custody(
                &output,
                root_identity,
                &admission,
                RefreshSource::Committed,
                SourceCustody::CommittedOverUncommitted { reason },
            )?;
            snapshot.base = base.map(str::to_string);
            snapshot.language_view = language_view;
            return Ok(snapshot);
        }
        let admission = super::repair_admission::SeamAdmission::evaluate(
            &output.findings,
            &inventory.candidate_seams,
            crate::app::agent_brief::AgentBriefPolicy::from_config(&config),
            &inventory.completeness,
            Path::new(root),
        );
        let mut snapshot = Snapshot::from_output_admitted(
            &output,
            root_identity,
            &admission,
            RefreshSource::Committed,
        )?;
        snapshot.base = base.map(str::to_string);
        snapshot.language_view = language_view;
        // Bind the repair-card producers inside the same bounded attempt, after
        // the shared check authority completed: the snapshot commits complete —
        // items, findings, head, and card seams — or not at all (RIPR-SPEC-0215).
        // The card producers consume the same resolved workspace configuration
        // as the findings (#6825 review), so one committed snapshot cannot
        // disagree with itself across the two producers.
        super::repair_card::bind_snapshot_card_producers(root, inventory, &mut snapshot)?;
        Ok(snapshot)
    };
    #[cfg(unix)]
    if let Some(interrupted) = crate::cli::interrupt::server_interrupt_flag() {
        use crate::analysis::cancellation::{
            self, AnalysisAbortKind, AnalysisCancellation, AnalysisCancellationToken,
        };
        let token = AnalysisCancellationToken::with_server_interrupt(interrupted.clone());
        let result = cancellation::with_token(&token, attempt);
        // This exchange is the terminal boundary. A signal observed even after
        // the final child/checkpoint refuses success; a later signal remains
        // pending for the next attempt. Preserve a prior diagnostic on errors.
        return crate::cli::interrupt::settle_server_attempt(&interrupted, result, || {
            check_failure(
                &AnalysisCancellation {
                    kind: AnalysisAbortKind::Cancelled,
                }
                .into(),
                root,
                base,
                source,
            )
        });
    }
    attempt()
}

/// The saved tracked-worktree refresh (#7357): the shared worktree check
/// producer's findings, then the same seam inventory and card producers a
/// committed refresh binds, over one source the two producers must agree on.
///
/// The findings producer records the raw Rust bytes it consumed and the
/// inventory records the raw Rust bytes it read while each buffer was live;
/// [`crate::analysis::consumed_source::ConsumedRustSources::establish_agreement`]
/// compares the two carriers. Only an established agreement enables the shared
/// admission and card binding, and its commitment rides the snapshot identity.
/// Any missing, conflicting or moved observation, or a moved `HEAD`, keeps
/// readiness and cards withheld with the cause named. No digest is minted
/// from a later filesystem rescan or by this adapter.
fn run_worktree_check(
    input: crate::app::CheckInput,
    config: &crate::config::RiprConfig,
    root_identity: Option<&str>,
    base: Option<&str>,
) -> Result<Snapshot, AttemptFailure> {
    let root = input.root.clone();
    let (output, language_view, findings_sources) =
        crate::app::check_workspace_worktree_with_config_typed(input, config)
            .map_err(|error| check_failure(&error, &root, base, RefreshSource::Worktree))?;
    #[cfg(test)]
    after_worktree_findings_hook::run();
    // An inventory failure must not drop findings the producer already
    // computed: it degrades to a withheld custody carrying the cause.
    let custody = super::repair_card::gather_seam_inventory(&root, config, &output.findings)
        .map_err(|failure| {
            if crate::analysis::cancellation::current_abort_kind().is_some() {
                Err(failure)
            } else {
                Ok(format!(
                    "the seam inventory could not be gathered ({}): {}",
                    failure.code, failure.detail
                ))
            }
        });
    // A cancelled attempt still fails; any other inventory failure degrades.
    let custody = match custody {
        Err(Err(failure)) => return Err(failure),
        Err(Ok(reason)) => Err(reason),
        Ok(inventory) => worktree_custody(&output, &findings_sources, &inventory)
            .map(|commitment| (commitment, inventory)),
    };
    let mut snapshot = match custody {
        Ok((commitment, inventory)) => {
            let admission = super::repair_admission::SeamAdmission::evaluate(
                &output.findings,
                &inventory.candidate_seams,
                crate::app::agent_brief::AgentBriefPolicy::from_config(config),
                &inventory.completeness,
                &root,
            );
            let mut snapshot = Snapshot::from_output_with_custody(
                &output,
                root_identity,
                &admission,
                RefreshSource::Worktree,
                SourceCustody::Established { commitment },
            )?;
            snapshot.base = base.map(str::to_string);
            snapshot.language_view = language_view;
            super::repair_card::bind_snapshot_card_producers(&root, inventory, &mut snapshot)?;
            return Ok(snapshot);
        }
        Err(reason) => {
            let admission = super::repair_admission::SeamAdmission::withheld(
                &output.findings,
                super::repair_admission::SEAM_WORKTREE_SOURCE,
                &worktree_card_withheld_detail(&reason),
            );
            Snapshot::from_output_with_custody(
                &output,
                root_identity,
                &admission,
                RefreshSource::Worktree,
                SourceCustody::NotEstablished { reason },
            )?
        }
    };
    snapshot.base = base.map(str::to_string);
    snapshot.language_view = language_view;
    Ok(snapshot)
}

/// Compare what the findings producer and the seam inventory consumed.
/// `Ok` carries the established commitment; `Err` names why custody is not
/// established. Withholding is the default: nothing here upgrades weaker
/// evidence.
fn worktree_custody(
    output: &crate::app::CheckOutput,
    findings_sources: &crate::analysis::consumed_source::ConsumedRustSources,
    inventory: &super::repair_card::SeamInventory,
) -> Result<String, String> {
    if output.findings.is_empty() {
        return Err(
            "the refresh produced no findings, so no consumed-source claim was needed or bound"
                .to_string(),
        );
    }
    // The card binds the head the inventory resolved; the producer observed
    // its own. A head the producer did not observe, or one that moved between
    // the two, cannot be called coherent.
    let producer_head = output
        .analyzed_revisions
        .as_ref()
        .and_then(|revisions| revisions.head_commit.as_deref());
    if producer_head != Some(inventory.repository_head.as_str()) {
        return Err(
            "the repository head the findings producer observed does not match the head the seam inventory bound, or was not observed"
                .to_string(),
        );
    }
    crate::analysis::consumed_source::ConsumedRustSources::establish_agreement(
        findings_sources,
        &inventory.consumed_sources,
    )
    .map(|commitment| commitment.as_str().to_string())
    .map_err(|refusal| refusal.describe())
}

/// Why a committed refresh cannot vouch that its findings (committed content)
/// and its live-file seam inventory consumed the same Rust bytes (#7357), or
/// `None` when no finding needs a card or the producers agree.
///
/// The shared [`ConsumedRustSources::establish_agreement`] owner decides on
/// every committed refresh with findings, so a checkout that changed after the
/// findings ran is caught even when it was clean at that time, and it names the
/// moved path when it can. The agreement only covers paths the findings
/// consumed, but the inventory reads its own selected Rust files, so with
/// Rust findings any dirty tracked or untracked Rust-routed path also withholds
/// (`dirty_rust` lists them; it is evaluated only when needed and an
/// unestablishable list fails closed). Dirty non-Rust files never withhold.
/// Gitignored Rust files do withhold: discovery does not apply `.gitignore`, so
/// the inventory reads them while the findings carrier has no captured
/// observation of them (`establish_agreement` refuses, naming the path). A
/// head the findings producer observed that differs from the inventory's also
/// withholds; an unobserved head is not compared on the committed path.
///
/// [`ConsumedRustSources::establish_agreement`]: crate::analysis::consumed_source::ConsumedRustSources::establish_agreement
fn committed_over_uncommitted_refusal(
    output: &crate::app::CheckOutput,
    findings_sources: &crate::analysis::consumed_source::ConsumedRustSources,
    inventory: &super::repair_card::SeamInventory,
    dirty_rust: impl FnOnce() -> Result<Vec<String>, String>,
) -> Option<String> {
    use crate::analysis::consumed_source::{ConsumedRustSources, CustodyRefusal};
    if output.findings.is_empty() {
        return None;
    }
    let producer_head = output
        .analyzed_revisions
        .as_ref()
        .and_then(|revisions| revisions.head_commit.as_deref());
    if producer_head.is_some_and(|head| head != inventory.repository_head) {
        return Some(COMMITTED_HEAD_MOVED_REASON.to_string());
    }
    match ConsumedRustSources::establish_agreement(findings_sources, &inventory.consumed_sources) {
        Ok(_) | Err(CustodyRefusal::FindingsObservedNothing) => {}
        Err(refusal) => return Some(refusal.describe()),
    }
    let rust_findings = output
        .findings
        .iter()
        .any(|finding| finding.language == Some(crate::domain::LanguageId::Rust));
    if !rust_findings {
        return None;
    }
    match dirty_rust() {
        Err(error) => Some(format!("{COMMITTED_DIRTY_LIST_UNESTABLISHED} ({error})")),
        Ok(paths) if paths.is_empty() => None,
        Ok(paths) => {
            let named = paths.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let more = paths.len().saturating_sub(3);
            let listing = if more > 0 {
                format!("{named} and {more} more")
            } else {
                named
            };
            Some(format!(
                "uncommitted Rust source or test files ({listing}) are read by the seam inventory and the committed findings never saw them"
            ))
        }
    }
}

/// The dirty tracked and untracked Rust-routed paths of the checkout, from the
/// same committed-source probe the committed findings producer uses. Gitignored
/// files are excluded (see the comment below).
///
/// `git_timeout` is the deadline `run_check` already resolved for the findings
/// producer, so the probe and the check run under one value (#14386).
fn dirty_rust_routed_paths(
    root: &Path,
    git_timeout: Option<std::time::Duration>,
) -> Result<Vec<String>, String> {
    let overlay = crate::analysis::committed_source::probe(root, git_timeout)
        .map_err(|error| error.to_string())?;
    let Some(overlay) = overlay else {
        return Ok(Vec::new());
    };
    // Gitignored Rust files are deliberately not listed: the inventory can
    // read them, but their enumeration is capped and descends into skipped
    // directories, so including them would over-withhold clean checkouts. They
    // are a stated residual (RIPR-SPEC-0211), as in worktree mode.
    let mut paths = overlay.dirty_source_paths();
    paths.extend(overlay.untracked_source_paths());
    paths.retain(|path| {
        crate::analysis::language::route(Path::new(path)) == Some(crate::domain::LanguageId::Rust)
    });
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// The reason a committed refresh withholds when the head moved between the
/// findings and the inventory.
const COMMITTED_HEAD_MOVED_REASON: &str = "the repository head the findings producer observed does not match the head the seam inventory bound";

/// The reason prefix when the dirty Rust path list could not be established.
const COMMITTED_DIRTY_LIST_UNESTABLISHED: &str =
    "the checkout's uncommitted Rust files could not be established";

/// The recovery that matches a committed withheld reason: a moved head or an
/// unestablishable list needs another refresh, uncommitted Rust files need
/// committing first.
fn committed_withheld_remedy(reason: &str) -> &'static str {
    if reason == COMMITTED_HEAD_MOVED_REASON {
        "Run ripr_refresh again once the repository head settles"
    } else if reason.starts_with(COMMITTED_DIRTY_LIST_UNESTABLISHED) {
        "Run ripr_refresh again; if it keeps failing, check that git can read the repository"
    } else {
        "Commit the uncommitted Rust source or test files (untracked ones included; commit a gitignored Rust file with `git add -f`, or remove it) and run ripr_refresh again, or run ripr_refresh with source `worktree` to analyze saved edits"
    }
}

/// Why a committed snapshot whose findings and checkout were not shown to
/// agree carries no repair readiness or repair card (#7357).
pub(crate) fn committed_card_withheld_detail(reason: &str) -> String {
    format!(
        "this snapshot analyzed committed content, but its findings and the live seam inventory were not shown to have consumed the same Rust source bytes ({reason}), so repair readiness and cards are withheld rather than claimed current. {}",
        committed_withheld_remedy(reason)
    )
}

/// Test-only barrier between the findings producer and the seam inventory, so
/// a test can move the saved source exactly where a concurrent edit would.
#[cfg(test)]
pub(crate) mod after_worktree_findings_hook {
    use std::cell::RefCell;

    thread_local! {
        static HOOK: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    }

    pub(crate) fn install(hook: impl FnOnce() + 'static) {
        HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn run() {
        if let Some(hook) = HOOK.with(|slot| slot.borrow_mut().take()) {
            hook();
        }
    }
}

/// Why a saved tracked-worktree snapshot carries no repair readiness or
/// repair card when its source custody is not established (#7357).
pub(crate) fn worktree_card_withheld_detail(reason: &str) -> String {
    format!(
        "this snapshot analyzed saved tracked-worktree edits, but the findings and the live seam inventory were not shown to have consumed the same Rust source bytes ({reason}), so repair readiness and cards are withheld rather than claimed current. Edits settle by refreshing again; commit the change and run ripr_refresh with source `committed` for committed repair cards"
    )
}

/// Leads a shared-check detail that names the CLI's `--base` flag (#15105),
/// so an agent reading the detail alone maps it to this server.
const CLI_BASE_FLAG_NOTE: &str = "CLI wording: `--base <ref>` is ripr_refresh's `base` argument, `--worktree` is `source: \"worktree\"`, commands run outside MCP";

/// Project a shared-check refusal into the attempt failure. The recovery
/// names routes this server can actually take: base resolution is retried
/// through `ripr_refresh`'s own `base` argument (the CLI's `--base` is not
/// reachable from a running MCP session), and an unusable repository root
/// needs a server restart at a Git work tree.
fn check_failure(
    error: &crate::core_error::CoreError,
    root: &Path,
    base: Option<&str>,
    source: RefreshSource,
) -> AttemptFailure {
    // #15105: the shared authority words its repair for the CLI. A session
    // cannot pass a flag, so a detail that names one says once which tool
    // argument carries it; the shared wording itself keeps one owner. The
    // note leads, because the detail is cut at a fixed length and the
    // shared text varies with the repository's branch names.
    let shared = error.to_string();
    let detail = if shared.contains("--base") {
        format!("shared check authority failed ({CLI_BASE_FLAG_NOTE}): {shared}")
    } else {
        format!("shared check authority failed: {shared}")
    };
    // #13096: every retry names the source it was refused under. A
    // base-only retry would re-run the default input selection, which reads
    // saved tracked edits on a dirty tree even after an explicit committed
    // request, so committed and worktree recoveries share one builder.
    let retry = |base: Option<&str>| refresh_retry_arguments(base, source);
    let recovery = match (error.check_refusal().identity, base) {
        // A vanished root fails every kind that reaches this builder the same
        // way (configuration refusals raised before the analysis keep their
        // own recovery): no retry or other
        // `base` can succeed until the server restarts against a valid root,
        // so this filesystem fact outranks each typed route.
        _ if !root.is_dir() => RESTART_ROOT_GONE_RECOVERY.to_string(),
        ("base_unresolvable", None) => format!(
            "retry ripr_refresh with the `base` argument set to a branch, tag or commit this repository has (the detail names candidates), for example {}",
            retry(Some("<ref>"))
        ),
        ("base_unresolvable", Some(_)) => format!(
            "retry ripr_refresh with a different `base` that resolves to a commit in this repository, for example {}; or omit only `base` to use the default branch: {}",
            retry(Some("<ref>")),
            retry(None)
        ),
        ("repository_root_unusable", _) => format!(
            "restart the server with `ripr mcp --stdio --root <repository>` pointing inside a Git work tree, then retry ripr_refresh with {}",
            retry(base)
        ),
        // A kind with no typed route of its own: the retry is only honest when
        // the failure is not one that the same call reproduces. These arms
        // run only for the untyped `analysis_failed` family, so a typed
        // refusal keeps its own recovery. Both read the producing owner's
        // verdict from the innermost error text through that owner's own
        // predicate: a text contract, not a typed kind, and no second probe.
        //
        // The named diff-scope guard is deterministic for this base: the same
        // call hits the same limit. Every `diff_scope_oversized` limit is
        // parsed as a positive integer, so the only lever besides a nearer
        // base is a higher limit.
        (crate::core_error::ANALYSIS_FAILED_IDENTITY, _)
            if crate::analysis::is_diff_scope_oversized(&root_cause_text(error)) =>
        {
            format!(
                "do not retry the same ripr_refresh, it fails the same way; call ripr_refresh with a nearer `base`, a commit on HEAD's history after the current merge base (the comparison already starts at the merge base, so passing it changes nothing), for example {}, or, when no nearer commit narrows the diff enough, restart the server with a higher value in the environment variable the detail names",
                retry(Some("<nearer-ref>"))
            )
        }
        // The diff loader's no-merge-base diagnosis already decided whether a
        // shallow clone is the cause; only that verdict routes to the fetch.
        // Unrelated histories, a cancellation or another error on a shallow
        // clone keep the retry.
        (crate::core_error::ANALYSIS_FAILED_IDENTITY, _)
            if crate::analysis::names_shallow_no_merge_base(&root_cause_text(error)) =>
        {
            format!(
                "fetch the missing history with `{}` (in GitHub Actions, set `fetch-depth: 0` on actions/checkout), then retry ripr_refresh with {}; retrying before the fetch fails the same way",
                history_fetch_command(&root.to_string_lossy(), cfg!(windows)),
                retry(base)
            )
        }
        _ => check_retry_recovery(root, base, source),
    };
    AttemptFailure::new(CODE_ANALYSIS_FAILED, detail, recovery)
}

fn overflow_reason_as_str(reason: DiagnosticOverflowReason) -> &'static str {
    match reason {
        DiagnosticOverflowReason::DocumentItemLimit => "document_item_limit",
        DiagnosticOverflowReason::WorkspaceItemLimit => "workspace_item_limit",
        DiagnosticOverflowReason::SerializedByteLimit => "serialized_byte_limit",
        DiagnosticOverflowReason::InlineDetailLimit => "inline_detail_limit",
    }
}

fn omitted_reason_as_str(reason: OmittedDiagnosticReason) -> &'static str {
    match reason {
        OmittedDiagnosticReason::ProfileFiltered => "profile_filtered",
        OmittedDiagnosticReason::DocumentItemLimit => "document_item_limit",
        OmittedDiagnosticReason::WorkspaceItemLimit => "workspace_item_limit",
        OmittedDiagnosticReason::SerializedByteLimit => "serialized_byte_limit",
    }
}

/// Fail closed when even one bounded document cannot fit the wire cap: an
/// over-cap response would otherwise terminate the transport.
pub(crate) fn bounded_document(document: Value, recovery: &str) -> Result<Value, AttemptFailure> {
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
    serde_json::to_writer(&mut writer, &document).map_err(|error| {
        AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            format!("serialize document: {error}"),
            "retry with ripr_refresh",
        )
    })?;
    if writer.0 > super::MAX_RESPONSE_BYTES {
        return Err(AttemptFailure::new(
            CODE_RESULT_TOO_LARGE,
            format!(
                "document is {} bytes; the MCP response bound is {}",
                writer.0,
                super::MAX_RESPONSE_BYTES
            ),
            recovery,
        ));
    }
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeCounts, AnalysisRecovery,
        AnalysisRecoveryKind, AnalysisStage,
    };
    use std::path::PathBuf;

    #[test]
    fn history_fetch_command_spells_a_canonical_windows_root_as_a_plain_quoted_path() {
        // The drive letter is spliced in so the source holds no local path.
        let drive = 'D';
        let canonical = format!(r"\\?\{drive}:\work\repo shallow");
        assert_eq!(
            history_fetch_command(&canonical, true),
            format!("git -C \"{drive}:/work/repo shallow\" fetch --unshallow")
        );
        // Unix: the root is used as the filesystem spells it, single-quoted.
        assert_eq!(
            history_fetch_command("/srv/repo shallow", false),
            "git -C '/srv/repo shallow' fetch --unshallow"
        );
        // A backslash is a file-name character on Unix and is not rewritten.
        assert_eq!(
            history_fetch_command(r"/srv/odd\name", false),
            r"git -C '/srv/odd\name' fetch --unshallow"
        );
    }

    #[test]
    fn check_retry_recovery_remedy_is_the_tool_not_the_conditional_command() {
        // Real producer: the instructed step is `ripr_refresh`; the `ripr
        // check` command is only the `if the failure persists` fallback.
        let recovery = check_retry_recovery(Path::new("."), Some("main"), RefreshSource::Committed);
        let value = AttemptFailure::new("analysis_failed", "x", recovery).value();
        assert_eq!(value["remedy"]["kind"], "mcp_tool", "{value}");
        assert_eq!(value["remedy"]["tool"], "ripr_refresh", "{value}");
        assert_eq!(value["remedy"]["command"], Value::Null, "{value}");
        assert!(
            value["remedy"]["alternatives"]
                .as_array()
                .is_some_and(|alternatives| alternatives.len() == 1),
            "{value}"
        );
    }

    fn limitation(kind: AnalysisLimitationKind) -> Result<AnalysisLimitation, String> {
        Ok(AnalysisLimitation::new(
            kind,
            AnalysisStage::DiffParse,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "inspect the typed limitation before retrying",
            )?,
        ))
    }

    fn outcome(
        kind: AnalysisOutcomeKind,
        findings: u64,
        limitations: Vec<AnalysisLimitation>,
    ) -> Result<AnalysisOutcome, String> {
        AnalysisOutcome::new(
            kind,
            Default::default(),
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                candidate_line_count: 2,
                probe_count: 2,
                finding_count: findings,
            },
            limitations,
        )
    }

    /// A CheckOutput shell carrying only what snapshot binding reads. No
    /// analysis runs in these tests: the session contract is exercised
    /// against typed producer outcomes directly.
    fn output(
        kind: AnalysisOutcomeKind,
        findings: u64,
        limitations: Vec<AnalysisLimitation>,
    ) -> Result<crate::app::CheckOutput, String> {
        Ok(crate::app::CheckOutput {
            value_origins: Default::default(),
            schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
            harness_projections: Vec::new(),
            tool: "ripr".to_string(),
            mode: crate::app::Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            analysis_outcome: Some(outcome(kind, findings, limitations)?),
            summary: crate::domain::Summary::default(),
            findings: Vec::new(),
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        })
    }

    fn session_with(kind: AnalysisOutcomeKind, findings: u64) -> Result<WorkspaceSession, String> {
        let output = output(kind, findings, Vec::new())?;
        let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        Ok(WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        })
    }

    fn expect_code(result: Result<Value, AttemptFailure>, code: &str) -> Result<(), String> {
        match result {
            Ok(value) => Err(format!("expected {code}, got success: {value}")),
            Err(failure) if failure.code == code => Ok(()),
            Err(failure) => Err(format!("expected {code}, got {}", failure.code)),
        }
    }

    /// A session whose committed snapshot carries a producer view: rust ran
    /// to its boundary with nothing found, python was not selected.
    fn session_with_language_view() -> Result<WorkspaceSession, String> {
        use crate::analysis::language_outcome::{
            FixtureDiffResult, LanguageAggregate, LanguageAnalysisOutcomeV1,
            LanguageCompletenessView,
        };
        let touched = std::collections::BTreeSet::from(["rust".to_string()]);
        let mut aggregate = LanguageAggregate::new("full".to_string());
        for child in LanguageAnalysisOutcomeV1::from_diff_result(
            crate::domain::LanguageId::Rust,
            &FixtureDiffResult {
                changed_files: 1,
                ..FixtureDiffResult::default()
            },
            &[],
            &touched,
            "full",
        ) {
            aggregate.record(child);
        }
        aggregate.record(LanguageAnalysisOutcomeV1::not_selected(
            "python",
            1,
            "language not in the effective [languages].enabled set",
            "full",
        ));
        let view = LanguageCompletenessView::from_aggregate(&aggregate.finish());
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let mut snapshot = Snapshot::from_output(
            &output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?,
            Some("root:sha256:test"),
        )
        .map_err(|failure| failure.detail)?;
        snapshot.language_view = Some(view);
        session.last_good = Some(Arc::new(snapshot));
        Ok(session)
    }

    #[test]
    fn status_serves_per_language_completeness_from_the_view() -> Result<(), String> {
        let document = session_with_language_view()?.session_document(&SessionProfile::built_in());
        // Literal expectation, independent of the view code under test.
        assert_eq!(
            document["language_completeness"],
            json!([
                { "language": "python", "status": "not_selected" },
                { "language": "rust", "status": "complete_zero" }
            ])
        );
        Ok(())
    }

    #[test]
    fn status_without_a_view_keeps_the_unchanged_shape() -> Result<(), String> {
        for session in [
            WorkspaceSession::default(),
            session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?,
        ] {
            let document = session.session_document(&SessionProfile::built_in());
            assert!(
                document.get("language_completeness").is_none(),
                "{document}"
            );
        }
        Ok(())
    }

    #[test]
    fn every_emitted_session_key_is_declared_by_the_status_schema() -> Result<(), String> {
        let document = session_with_language_view()?.session_document(&SessionProfile::built_in());
        let schema = super::super::protocol::status_success_schema();
        let declared = schema["properties"]["session"]["properties"]
            .as_object()
            .ok_or("session schema must declare properties")?;
        let required = schema["properties"]["session"]["required"]
            .as_array()
            .ok_or("session schema must declare required")?;
        for key in document
            .as_object()
            .ok_or("session must be an object")?
            .keys()
        {
            assert!(declared.contains_key(key), "undeclared session key {key}");
        }
        // The addition is optional: absent from `required`, so a document
        // without it (no snapshot) still satisfies the closed schema.
        assert!(!required.contains(&json!("language_completeness")));
        let item = &declared["language_completeness"]["items"];
        for row in document["language_completeness"]
            .as_array()
            .ok_or("language_completeness must be an array")?
        {
            let status = row["status"].as_str().ok_or("status must be a string")?;
            assert!(
                item["properties"]["status"]["enum"]
                    .as_array()
                    .ok_or("status enum")?
                    .iter()
                    .any(|allowed| allowed == status),
                "{status}"
            );
        }
        Ok(())
    }

    /// #6475: MCP carries no per-language state of its own. What it commits
    /// and serves (the typed outcome and its limitations) must agree with
    /// the aggregate-owned view on every shared mixed-language fixture.
    /// Expectations are literal and independent of the view code.
    #[test]
    fn committed_snapshot_agrees_with_the_language_completeness_view() -> Result<(), String> {
        use crate::analysis::language_outcome::{DiffCompleteness, LanguageCompletenessView};
        use crate::output::language_view_agreement_tests as shared;
        // (fixture, committed limitation kinds); `None` = refused as unsupported.
        let expected: [(&str, Option<&[&str]>); 9] = [
            ("complete", Some(&[])),
            ("complete_zero", Some(&[])),
            ("partial", Some(&["producer_failure"])),
            ("unavailable", Some(&["language_adapter_unavailable"])),
            ("invalid", Some(&["language_adapter_unavailable"])),
            ("failed", Some(&["producer_failure"])),
            ("unsupported", None),
            (
                "repo_partial_with_not_selected",
                Some(&["language_adapter_unavailable"]),
            ),
            (
                "configured_uncompiled_perl_dual_row",
                Some(&["language_adapter_unavailable"]),
            ),
        ];
        let fixtures = shared::fixtures()?;
        assert_eq!(fixtures.len(), expected.len());
        for (name, kinds) in expected {
            let fixture = fixtures
                .iter()
                .find(|fixture| fixture.name == name)
                .ok_or_else(|| format!("missing fixture {name}"))?;
            let aggregate = shared::aggregate_for(fixture);
            let view = LanguageCompletenessView::from_aggregate(&aggregate);
            let produced = view.total_findings;
            let findings = (0..produced)
                .map(|_| shared::rust_finding())
                .collect::<Result<Vec<_>, _>>()?;
            let outcome = shared::analysis_outcome(fixture, produced as u64)?;
            let output = shared::check_output(findings, view.public_runs.clone(), outcome);
            let committed = Snapshot::from_output(&output, Some("root:sha256:test"));
            match (kinds, committed) {
                (None, Err(failure)) => {
                    assert_eq!(failure.code, CODE_UNSUPPORTED_PROFILE, "{name}");
                    assert!(
                        failure.detail.contains("language_scope_unsupported"),
                        "{name}: {}",
                        failure.detail
                    );
                }
                (Some(kinds), Ok(snapshot)) => {
                    let served: Vec<String> = serde_json::to_value(&snapshot.outcome)
                        .map_err(|error| format!("{name}: {error}"))?["limitations"]
                        .as_array()
                        .map(|limitations| {
                            limitations
                                .iter()
                                .filter_map(|item| item["kind"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    assert_eq!(served, kinds, "{name}");
                    // The view calls a run incomplete exactly when MCP serves
                    // a non-complete outcome.
                    assert_eq!(
                        view.completeness == DiffCompleteness::Incomplete,
                        !snapshot.outcome.kind.is_complete(),
                        "{name}"
                    );
                }
                (None, Ok(_)) => return Err(format!("{name}: unsupported input was committed")),
                (Some(_), Err(failure)) => {
                    return Err(format!("{name}: refused: {}", failure.detail));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn complete_zero_and_incomplete_zero_stay_distinct() -> Result<(), String> {
        let complete = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let limited = output(
            AnalysisOutcomeKind::PartialWithLimitations,
            0,
            vec![limitation(AnalysisLimitationKind::ProducerFailure)?],
        )?;
        let limited_snapshot = Snapshot::from_output(&limited, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let incomplete = WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(limited_snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        };
        let _ = complete
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let incomplete_doc = incomplete
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let complete_snapshot = complete
            .last_good
            .as_ref()
            .ok_or_else(|| "complete session lost its snapshot".to_string())?;
        let incomplete_snapshot = incomplete
            .last_good
            .as_ref()
            .ok_or_else(|| "incomplete session lost its snapshot".to_string())?;
        if complete_snapshot.snapshot_id == incomplete_snapshot.snapshot_id {
            return Err(
                "complete-zero and incomplete-zero must not share a snapshot identity".to_string(),
            );
        }
        if complete_snapshot.outcome.kind == incomplete_snapshot.outcome.kind {
            return Err(
                "complete-zero and incomplete-zero must keep distinct outcome kinds".to_string(),
            );
        }
        let incomplete_list = incomplete_doc
            .pointer("/items")
            .and_then(Value::as_array)
            .ok_or_else(|| "incomplete-zero list lost its items array".to_string())?;
        if !incomplete_list.is_empty() {
            return Err("incomplete-zero must not project phantom items".to_string());
        }
        Ok(())
    }

    #[test]
    fn unsupported_input_never_becomes_a_snapshot() -> Result<(), String> {
        let unsupported = output(
            AnalysisOutcomeKind::UnsupportedInput,
            0,
            vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
        )?;
        let failure = Snapshot::from_output(&unsupported, None)
            .err()
            .ok_or_else(|| "unsupported input must fail closed".to_string())?;
        if failure.code != CODE_UNSUPPORTED_PROFILE {
            return Err(format!("unexpected failure code: {}", failure.code));
        }
        Ok(())
    }

    #[test]
    fn list_get_snapshot_before_any_refresh_fail_closed() -> Result<(), String> {
        let session = WorkspaceSession::default();
        expect_code(
            session.list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            ),
            CODE_NO_SNAPSHOT,
        )?;
        expect_code(session.get_gap("gap:any", None), CODE_NO_SNAPSHOT)?;
        expect_code(
            session.snapshot_document("snapshot:sha256:none"),
            CODE_NO_SNAPSHOT,
        )?;
        let document = session.session_document(&SessionProfile::built_in());
        if document.pointer("/attempt_state").and_then(Value::as_str) != Some("no_snapshot") {
            return Err(format!("fresh session must be no_snapshot: {document}"));
        }
        Ok(())
    }

    #[test]
    fn in_flight_session_reports_analysis_in_flight() -> Result<(), String> {
        let session = WorkspaceSession {
            in_flight: true,
            ..Default::default()
        };
        expect_code(
            session.list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            ),
            CODE_ANALYSIS_IN_FLIGHT,
        )?;
        expect_code(session.get_gap("gap:any", None), CODE_ANALYSIS_IN_FLIGHT)?;
        expect_code(
            session.snapshot_document("snapshot:sha256:any"),
            CODE_ANALYSIS_IN_FLIGHT,
        )?;
        let document = session.session_document(&SessionProfile::built_in());
        if document.pointer("/attempt_state").and_then(Value::as_str) != Some("in_flight") {
            return Err(format!("in-flight session state drifted: {document}"));
        }
        Ok(())
    }

    #[test]
    fn stale_snapshot_identity_fails_closed_with_current_identity() -> Result<(), String> {
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let current = session
            .last_good
            .as_ref()
            .ok_or_else(|| "missing snapshot".to_string())?
            .snapshot_id
            .clone();
        match session.list_gaps(
            Some("snapshot:sha256:old"),
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        ) {
            Ok(value) => Err(format!("stale snapshot must fail closed: {value}")),
            Err(failure) if failure.code != CODE_STALE_SNAPSHOT => {
                Err(format!("unexpected failure code: {}", failure.code))
            }
            Err(failure) => {
                if failure
                    .data
                    .pointer("/current_snapshot_id")
                    .and_then(Value::as_str)
                    != Some(current.as_str())
                {
                    return Err(format!(
                        "stale failure lost the current identity: {}",
                        failure.data
                    ));
                }
                Ok(())
            }
        }
    }

    #[test]
    fn a_missing_stale_or_unknown_limitation_read_never_yields_a_limitation_document()
    -> Result<(), String> {
        // #11821: the limitation read is committed-facts only. Every state in
        // which the item's limitation cannot be established answers with a
        // typed failure (and its recovery), never with a limitation document a
        // client could read as "no limitation, so a repair route".
        expect_code(
            WorkspaceSession::default().get_limitation("gap:any", None),
            CODE_NO_SNAPSHOT,
        )?;
        expect_code(
            WorkspaceSession {
                in_flight: true,
                ..Default::default()
            }
            .get_limitation("gap:any", None),
            CODE_ANALYSIS_IN_FLIGHT,
        )?;
        let session = session_with_findings(1)?;
        expect_code(
            session.get_limitation("gap:any", Some("snapshot:sha256:old")),
            CODE_STALE_SNAPSHOT,
        )?;
        expect_code(
            session.get_limitation("gap:does-not-exist", None),
            CODE_ITEM_NOT_FOUND,
        )?;
        Ok(())
    }

    /// A snapshot carrying `count` distinct canonical items, built from the
    /// shared gaps test finding with per-index identities. No analysis runs:
    /// the session contract is exercised against typed producer output.
    fn session_with_findings(count: usize) -> Result<WorkspaceSession, String> {
        session_with_padded_findings(count, 0)
    }

    /// Like [`session_with_findings`], with `id_pad` filler bytes in every
    /// canonical gap identity so omission windows can be byte-bound.
    fn session_with_padded_findings(
        count: usize,
        id_pad: usize,
    ) -> Result<WorkspaceSession, String> {
        let findings = (0..count)
            .map(|index| {
                let mut finding = gaps::test_finding()?;
                finding.id = format!("finding:test:{index}");
                if let Some(gap) = finding.canonical_gap.as_mut() {
                    gap.id = format!("gap:test:{index}:{}", "x".repeat(id_pad));
                }
                finding.probe.id = crate::domain::ProbeId(format!("probe:test:{index}"));
                // Distinct files: the shared budget caps items per document,
                // and this fixture needs a workspace-scale selection.
                finding.probe.location =
                    crate::domain::SourceLocation::new(format!("src/module{index}.rs"), 12, 5);
                Ok(finding)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let output = crate::app::CheckOutput {
            value_origins: Default::default(),
            schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
            harness_projections: Vec::new(),
            tool: "ripr".to_string(),
            mode: crate::app::Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            analysis_outcome: Some(outcome(
                AnalysisOutcomeKind::CompleteWithFindings,
                count as u64,
                Vec::new(),
            )?),
            summary: crate::domain::Summary::default(),
            findings,
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };
        let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        Ok(WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        })
    }

    /// A session with four deterministically varied canonical items for the
    /// #7464 filter proof: distinct files, classes, languages, and
    /// commit-time repair readiness. No analysis runs.
    fn session_with_varied_findings() -> Result<WorkspaceSession, String> {
        session_with_varied_findings_plus(Vec::new())
    }

    fn session_with_varied_findings_plus(
        extra: Vec<crate::domain::Finding>,
    ) -> Result<WorkspaceSession, String> {
        let mut ready = gaps::test_finding()?;
        ready.id = "finding:test:ready".to_string();
        if let Some(gap) = ready.canonical_gap.as_mut() {
            gap.id = "gap:test:ready".to_string();
        }
        ready.probe.id = crate::domain::ProbeId("probe:test:ready".to_string());
        ready.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", 12, 5);

        let mut exposed_python = gaps::test_finding()?;
        exposed_python.id = "finding:test:exposed-python".to_string();
        if let Some(gap) = exposed_python.canonical_gap.as_mut() {
            gap.id = "gap:test:exposed-python".to_string();
        }
        exposed_python.probe.id = crate::domain::ProbeId("probe:test:exposed-python".to_string());
        exposed_python.probe.location = crate::domain::SourceLocation::new("src/cart.py", 7, 1);
        exposed_python.class = crate::domain::ExposureClass::Exposed;
        exposed_python.language = Some(crate::domain::LanguageId::Python);

        let mut unready = gaps::test_finding()?;
        unready.id = "finding:test:unready".to_string();
        unready.canonical_gap = None;
        unready.probe.id = crate::domain::ProbeId("probe:test:unready".to_string());
        unready.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", 30, 1);
        unready.class = crate::domain::ExposureClass::ReachableUnrevealed;

        let mut unlocalized = gaps::test_finding()?;
        unlocalized.id = "finding:test:unlocalized".to_string();
        if let Some(gap) = unlocalized.canonical_gap.as_mut() {
            gap.id = "gap:test:unlocalized".to_string();
        }
        unlocalized.probe.id = crate::domain::ProbeId("probe:test:unlocalized".to_string());
        unlocalized.probe.location = crate::domain::SourceLocation::new("src/limits.rs", 3, 1);
        unlocalized.class = crate::domain::ExposureClass::NoStaticPath;
        unlocalized.language = None;

        let mut findings = vec![ready, exposed_python, unready, unlocalized];
        findings.extend(extra);
        let output = crate::app::CheckOutput {
            value_origins: Default::default(),
            schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
            harness_projections: Vec::new(),
            tool: "ripr".to_string(),
            mode: crate::app::Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            analysis_outcome: Some(outcome(
                AnalysisOutcomeKind::CompleteWithFindings,
                findings.len() as u64,
                Vec::new(),
            )?),
            summary: crate::domain::Summary::default(),
            findings,
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };
        let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        Ok(WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        })
    }

    fn gap_ids(document: &Value) -> Result<Vec<String>, String> {
        document
            .pointer("/items")
            .and_then(Value::as_array)
            .ok_or_else(|| "list lost its items array".to_string())?
            .iter()
            .map(|item| {
                item.pointer("/canonical_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| "item summary lost its identity".to_string())
            })
            .collect()
    }

    /// #7464: every list summary projects the commit-time repair-readiness
    /// fact, and the projected `repair_packet_ready` bit matches the same
    /// item's `ripr_get_gap` readiness block — so agents can sort actionable
    /// items without one evidence call per candidate.
    #[test]
    fn gap_list_summaries_project_readiness_matching_get_gap() -> Result<(), String> {
        let session = session_with_varied_findings()?;
        let document = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if document.pointer("/selected").and_then(Value::as_u64) != Some(4) {
            return Err(format!("varied fixture must select four items: {document}"));
        }
        let items = document
            .pointer("/items")
            .and_then(Value::as_array)
            .ok_or_else(|| "list lost its items array".to_string())?;
        for item in items {
            let id = item
                .pointer("/canonical_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "item summary lost its identity".to_string())?;
            let summary_ready = item
                .pointer("/repair_packet_ready")
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("summary {id} lost its readiness projection"))?;
            let ineligibility = item
                .get("repair_ineligibility")
                .ok_or_else(|| format!("summary {id} lost its ineligibility projection"))?;
            if summary_ready != ineligibility.is_null() {
                return Err(format!(
                    "summary {id} must carry a null ineligibility exactly when ready: {item}"
                ));
            }
            let gap = session
                .get_gap(id, None)
                .map_err(|failure| failure.detail)?;
            let gap_ready = gap
                .pointer("/item/readiness/repair_packet_ready")
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("gap {id} lost its readiness block"))?;
            if summary_ready != gap_ready {
                return Err(format!(
                    "summary readiness ({summary_ready}) must match get_gap ({gap_ready}) for {id}"
                ));
            }
        }
        let by_id = |id: &str| {
            items
                .iter()
                .find(|item| item.pointer("/canonical_id").and_then(Value::as_str) == Some(id))
                .ok_or_else(|| format!("missing summary {id}"))
        };
        if by_id("gap:test:ready")?.pointer("/repair_packet_ready") != Some(&Value::Bool(true))
            || by_id("gap:test:ready")?.get("repair_ineligibility") != Some(&Value::Null)
        {
            return Err(
                "the established finding must project ready with null ineligibility".to_string(),
            );
        }
        if by_id("finding:test:unready")?.pointer("/repair_packet_ready")
            != Some(&Value::Bool(false))
            || by_id("finding:test:unready")?
                .pointer("/repair_ineligibility")
                .and_then(Value::as_str)
                != Some("discriminator_not_populated_for_language")
        {
            return Err(format!(
                "the gapless finding must project the typed refusal: {}",
                by_id("finding:test:unready")?
            ));
        }
        Ok(())
    }

    /// #9604 batch G finding 29: a gap list over a partial run must disclose
    /// the run's outcome, not read as clean. The block embeds the snapshot's
    /// typed outcome kind, a plain label, and the limitation kinds — and stays
    /// consistent with the snapshot resource.
    #[test]
    fn gap_list_discloses_the_snapshots_analysis_outcome() -> Result<(), String> {
        let session = session_with_varied_findings()?;
        let document = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let snapshot_id = document
            .pointer("/snapshot_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("gap list lost its snapshot identity: {document}"))?
            .to_string();
        let snapshot = session
            .snapshot_document(&snapshot_id)
            .map_err(|failure| failure.detail)?;
        let snapshot_kind = snapshot
            .pointer("/outcome/kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("snapshot resource lost its outcome kind: {snapshot}"))?;
        let list_kind = document
            .pointer("/outcome/kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("gap list omitted the run outcome: {document}"))?;
        if list_kind != snapshot_kind {
            return Err(format!(
                "gap list outcome ({list_kind}) must match the snapshot resource ({snapshot_kind})"
            ));
        }
        if document
            .pointer("/outcome/label")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err(format!("gap list outcome lost its plain label: {document}"));
        }
        let outcome_limitations = document
            .pointer("/outcome/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("gap list outcome lost its limitations array: {document}"))?;
        let snapshot_limitations = snapshot
            .pointer("/outcome/limitations")
            .and_then(Value::as_array)
            .map(|limitations| limitations.len())
            .unwrap_or(0);
        if outcome_limitations.len() != snapshot_limitations {
            return Err(format!(
                "gap list carried {} outcome limitations where the snapshot carries {snapshot_limitations}",
                outcome_limitations.len()
            ));
        }
        Ok(())
    }

    /// #13280: a zero-item snapshot that examined no behavior says
    /// `not_analyzed` and not clean in the gap list too, whatever its source;
    /// complete-clean and nonempty-but-filtered-to-zero lists never do. The
    /// fields describe the outcome kind, not the capture source: the
    /// committed-specific explanation stays in `empty_scope_hint`, which a
    /// worktree snapshot still never carries (#13096 worktree leg).
    #[test]
    fn gap_list_says_not_analyzed_for_an_empty_scope_snapshot() -> Result<(), String> {
        let list = |session: &WorkspaceSession, filter: &GapListFilter| {
            session
                .list_gaps(
                    None,
                    GapListWindow::default(),
                    filter,
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        for kind in [
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeKind::NoChangedLines,
            AnalysisOutcomeKind::NoBehavioralCandidates,
        ] {
            let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
                AnalysisOutcomeCounts {
                    changed_file_count: 1,
                    changed_line_count: 2,
                    ..Default::default()
                }
            } else {
                AnalysisOutcomeCounts::default()
            };
            let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
            empty.analysis_outcome = Some(AnalysisOutcome::new(
                kind,
                Default::default(),
                counts,
                Vec::new(),
            )?);
            let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
                .map_err(|failure| failure.detail)?;
            let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
            session.last_good = Some(Arc::new(snapshot));
            let document = list(&session, &GapListFilter::default())?;
            assert_eq!(document["total"], json!(0), "{kind:?}: {document}");
            assert_eq!(
                document["outcome"]["kind"],
                json!(kind.as_str()),
                "{document}"
            );
            assert_eq!(
                document["outcome"]["analysis_status"],
                json!("not_analyzed"),
                "{kind:?} list must say not_analyzed: {document}"
            );
            assert_eq!(document["outcome"]["clean"], json!(false), "{document}");
            // #13096 worktree leg: the same zero-item snapshot from a
            // worktree source examined no saved behavior either, so the
            // source-neutral fields apply to it as well. Only the
            // committed-specific `empty_scope_hint` stays withheld (pinned
            // in the refresh test below).
            let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
                .map_err(|failure| failure.detail)?;
            worktree.source = RefreshSource::Worktree;
            session.last_good = Some(Arc::new(worktree));
            let document = list(&session, &GapListFilter::default())?;
            assert_eq!(
                document["outcome"]["analysis_status"],
                json!("not_analyzed"),
                "{kind:?} worktree list must say not_analyzed: {document}"
            );
            assert_eq!(document["outcome"]["clean"], json!(false), "{document}");
        }
        // Control: a complete-clean zero-item snapshot is a decision, not an
        // unexamined scope.
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let document = list(&session, &GapListFilter::default())?;
        assert!(
            document["outcome"].get("analysis_status").is_none()
                && document["outcome"].get("clean").is_none(),
            "complete-clean must not say not_analyzed: {document}"
        );
        Ok(())
    }

    /// #9604 batch G finding 34: ignored-file disclosure must name the
    /// languages the snapshot actually analyzed, not hardcode Rust.
    #[test]
    fn analyzed_language_label_follows_the_committed_findings() -> Result<(), String> {
        let rust_only = vec![gaps::test_finding()?];
        assert_eq!(analyzed_language_label(&rust_only), "Rust");
        let mut python = gaps::test_finding()?;
        python.language = Some(crate::domain::LanguageId::Python);
        assert_eq!(analyzed_language_label(&[python]), "Python");
        let mut typescript = gaps::test_finding()?;
        typescript.language = Some(crate::domain::LanguageId::TypeScript);
        let mixed = vec![rust_only[0].clone(), typescript];
        assert_eq!(analyzed_language_label(&mixed), "mixed-language");
        let no_language: Vec<crate::domain::Finding> = Vec::new();
        assert_eq!(analyzed_language_label(&no_language), "source");
        Ok(())
    }
    /// Closed gap: when every selected item is an already-gripped `exposed`
    /// item the empty default list says "no test gap found", not "findings
    /// below"; one open (non-exposed) item keeps the original label.
    #[test]
    fn closed_gap_list_label_says_no_test_gap_found() -> Result<(), String> {
        let list_with = |all_exposed: bool,
                         budget_omission: bool,
                         ineligibility: &'static str,
                         withheld: bool,
                         filter: GapListFilter|
         -> Result<Value, String> {
            let mut session = session_with_findings(2)?;
            let snapshot = session
                .last_good
                .as_mut()
                .and_then(Arc::get_mut)
                .ok_or("fixture snapshot must be uniquely owned")?;
            for (index, item) in snapshot.items.iter_mut().enumerate() {
                if all_exposed || index == 0 {
                    item.class = crate::domain::ExposureClass::Exposed.as_str().to_string();
                    item.repair_readiness.ineligibility = Some(ineligibility);
                }
            }
            if budget_omission {
                snapshot
                    .selection
                    .omitted
                    .push(crate::lsp::diagnostic_budget::OmittedDiagnosticItem {
                    canonical_id: "gap:test:budget-omitted".to_string(),
                    reason:
                        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::DocumentItemLimit,
                });
            }
            if withheld {
                snapshot.withheld.push(WithheldItem {
                    canonical_id: "gap:test:owner-opted-out".to_string(),
                    finding_id: "finding:test:owner-opted-out".to_string(),
                    owner: Some("skipped_owner".to_string()),
                });
            }
            session
                .list_gaps(
                    None,
                    GapListWindow::default(),
                    &filter,
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        let list = |all_exposed: bool, budget_omission: bool, filter: GapListFilter| {
            list_with(
                all_exposed,
                budget_omission,
                crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
                false,
                filter,
            )
        };
        let closed = list(true, false, GapListFilter::default())?;
        assert_eq!(closed["items"], json!([]), "{closed}");
        assert_eq!(closed["exposed_omitted"], json!(2), "{closed}");
        assert!(
            closed["outcome"]["label"]
                .as_str()
                .is_some_and(|label| label.starts_with("no test gap found")),
            "{closed}"
        );
        let keeps_label =
            |document: &Value| document["outcome"]["label"] == json!("findings below");
        // Negative control: one open item keeps the typed outcome's label.
        let open = list(false, false, GapListFilter::default())?;
        assert_eq!(open["exposed_omitted"], json!(1), "{open}");
        assert!(keeps_label(&open), "{open}");
        // Exposed but refused for another cause: listed as open, never closed.
        let truncated = list_with(
            true,
            false,
            crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED,
            false,
            GapListFilter::default(),
        )?;
        assert!(keeps_label(&truncated), "{truncated}");
        assert_eq!(
            truncated["items"].as_array().map(Vec::len),
            Some(2),
            "{truncated}"
        );
        // Budget-omitted items are unseen and may be open: never an all-clear.
        let overflow = list(true, true, GapListFilter::default())?;
        assert_eq!(overflow["exposed_omitted"], json!(2), "{overflow}");
        assert!(keeps_label(&overflow), "{overflow}");
        // An owner opt-out withholds a finding the list never serves: every
        // served item closed is still not an all-clear, and the disclosure stays.
        let opted_out = list_with(
            true,
            false,
            crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
            true,
            GapListFilter::default(),
        )?;
        assert_eq!(opted_out["items"], json!([]), "{opted_out}");
        assert_eq!(opted_out["exposed_omitted"], json!(2), "{opted_out}");
        assert!(keeps_label(&opted_out), "{opted_out}");
        assert!(
            opted_out.to_string().contains("\"withheld\":1"),
            "owner opt-out disclosure must stay: {opted_out}"
        );
        // A narrowed list says nothing about the rest of the snapshot.
        let by_file = list(
            true,
            false,
            GapListFilter {
                file: Some("src/module0.rs".to_string()),
                ..Default::default()
            },
        )?;
        assert_eq!(by_file["exposed_omitted"], json!(1), "{by_file}");
        assert!(keeps_label(&by_file), "{by_file}");
        let by_language = list(
            true,
            false,
            GapListFilter {
                language: Some("rust".to_string()),
                ..Default::default()
            },
        )?;
        assert!(
            by_language["exposed_omitted"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "{by_language}"
        );
        assert!(keeps_label(&by_language), "{by_language}");
        // An explicit class lists the exposed items and omits none.
        let by_class = list(
            true,
            false,
            GapListFilter {
                class: Some("exposed".to_string()),
                ..Default::default()
            },
        )?;
        assert!(keeps_label(&by_class), "{by_class}");
        let by_ready = list(
            true,
            false,
            GapListFilter {
                repair_ready: Some(true),
                ..Default::default()
            },
        )?;
        assert!(
            by_ready["exposed_omitted"].as_u64().is_some_and(|n| n > 0),
            "{by_ready}"
        );
        assert!(keeps_label(&by_ready), "{by_ready}");
        Ok(())
    }

    /// #14327: with no `class` filter the list leaves out `exposed` items the
    /// shared seam gate refused as `seam_already_gripped` and discloses them as
    /// `exposed_omitted`. An `exposed` item refused for limited evidence (a
    /// truncated seam inventory) and a repair-ready `exposed` item stay listed;
    /// an explicit class lists them all, and whole-snapshot counts do not
    /// shrink.
    #[test]
    fn default_gap_list_omits_exposed_and_discloses_the_count() -> Result<(), String> {
        let exposed_unready = |name: &str, line: usize| -> Result<crate::domain::Finding, String> {
            let mut finding = gaps::test_finding()?;
            finding.id = format!("finding:test:exposed-{name}");
            finding.canonical_gap = None;
            finding.probe.id = crate::domain::ProbeId(format!("probe:test:exposed-{name}"));
            finding.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", line, 1);
            finding.class = crate::domain::ExposureClass::Exposed;
            Ok(finding)
        };
        let mut session = session_with_varied_findings_plus(vec![
            exposed_unready("gripped", 40)?,
            exposed_unready("truncated", 50)?,
        ])?;
        // Bind the shared seam gate's verdicts the way commit does
        // (`RepairReadiness::with_seam_verdict`): no analysis runs here.
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        for (id, code) in [
            (
                "finding:test:exposed-gripped",
                crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
            ),
            (
                "finding:test:exposed-truncated",
                crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED,
            ),
        ] {
            let item = snapshot
                .items
                .iter_mut()
                .find(|item| item.finding_id == id)
                .ok_or_else(|| format!("fixture lost {id}"))?;
            assert!(!item.repair_ready(), "precondition: {id} starts unready");
            item.repair_readiness.ineligibility = Some(code);
        }
        let list = |filter: &GapListFilter| {
            session
                .list_gaps(
                    None,
                    GapListWindow::default(),
                    filter,
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        let default = list(&GapListFilter::default())?;
        let mut ids = gap_ids(&default)?;
        ids.sort();
        assert_eq!(
            ids,
            vec![
                "finding:test:exposed-truncated".to_string(),
                "finding:test:unready".to_string(),
                "gap:test:exposed-python".to_string(),
                "gap:test:ready".to_string(),
                "gap:test:unlocalized".to_string(),
            ],
            "{default}"
        );
        assert_eq!(default["exposed_omitted"], json!(1), "{default}");
        assert!(
            default["exposed_route"]
                .as_str()
                .is_some_and(|route| route.contains("class: \"exposed\"")),
            "{default}"
        );
        assert_eq!(default["filtered"], json!(5), "{default}");
        assert_eq!(default["selected"], json!(6), "{default}");
        assert_eq!(default["total"], json!(6), "{default}");
        assert_eq!(default["page"]["returned"], json!(5), "{default}");
        assert_eq!(default["filters"]["class"], Value::Null, "{default}");

        let exposed = list(&GapListFilter {
            class: Some("exposed".to_string()),
            ..Default::default()
        })?;
        let mut ids = gap_ids(&exposed)?;
        ids.sort();
        assert_eq!(
            ids,
            vec![
                "finding:test:exposed-gripped".to_string(),
                "finding:test:exposed-truncated".to_string(),
                "gap:test:exposed-python".to_string(),
            ],
            "{exposed}"
        );
        assert!(exposed.get("exposed_omitted").is_none(), "{exposed}");
        assert!(exposed.get("exposed_route").is_none(), "{exposed}");
        assert_eq!(exposed["filtered"], json!(3), "{exposed}");

        // Another explicit class neither lists nor counts exposed items.
        let weak = list(&GapListFilter {
            class: Some("weakly_exposed".to_string()),
            ..Default::default()
        })?;
        assert!(weak.get("exposed_omitted").is_none(), "{weak}");

        // The count follows the other dimensions: this file holds the one
        // gripped exposed item, so a file-narrowed default still discloses it.
        let narrowed = list(&GapListFilter {
            file: Some("src/limits.rs".to_string()),
            ..Default::default()
        })?;
        assert!(narrowed.get("exposed_omitted").is_none(), "{narrowed}");
        let checkout = list(&GapListFilter {
            file: Some("src/checkout.rs".to_string()),
            ..Default::default()
        })?;
        assert_eq!(checkout["exposed_omitted"], json!(1), "{checkout}");
        assert_eq!(checkout["filtered"], json!(3), "{checkout}");
        Ok(())
    }

    /// dimensions combine conjunctively, and `offset`/`limit` page the
    /// narrowed set — while `selected` stays the full stored-selection count
    /// and `filters` echoes the request.
    #[test]
    fn gap_list_filters_narrow_each_dimension_then_combine_before_paging() -> Result<(), String> {
        let session = session_with_varied_findings()?;
        let filtered = |filter: &GapListFilter| {
            session
                .list_gaps(
                    None,
                    GapListWindow::default(),
                    filter,
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        let file = |value: &str| GapListFilter {
            file: Some(value.to_string()),
            ..Default::default()
        };
        let class = |value: &str| GapListFilter {
            class: Some(value.to_string()),
            ..Default::default()
        };
        let language = |value: &str| GapListFilter {
            language: Some(value.to_string()),
            ..Default::default()
        };
        let ready = |value: bool| GapListFilter {
            repair_ready: Some(value),
            ..Default::default()
        };

        // One dimension at a time.
        let cases: &[(&str, GapListFilter, &[&str])] = &[
            ("class", class("exposed"), &["gap:test:exposed-python"]),
            ("language", language("python"), &["gap:test:exposed-python"]),
            (
                "language rust",
                language("rust"),
                &["gap:test:ready", "finding:test:unready"],
            ),
            (
                "file exact",
                file("./src/checkout.rs"),
                &["gap:test:ready", "finding:test:unready"],
            ),
            (
                "file bare",
                file("src/checkout.rs"),
                &["gap:test:ready", "finding:test:unready"],
            ),
            (
                "file basename",
                file("checkout.rs"),
                &["gap:test:ready", "finding:test:unready"],
            ),
            (
                "file prefix",
                file("src/"),
                &[
                    "gap:test:ready",
                    "gap:test:exposed-python",
                    "finding:test:unready",
                    "gap:test:unlocalized",
                ],
            ),
            (
                "ready true",
                ready(true),
                &[
                    "gap:test:ready",
                    "gap:test:exposed-python",
                    "gap:test:unlocalized",
                ],
            ),
            ("ready false", ready(false), &["finding:test:unready"]),
        ];
        for (name, filter, expected) in cases {
            let document = filtered(filter)?;
            let mut ids = gap_ids(&document)?;
            ids.sort();
            let mut expected = expected.to_vec();
            expected.sort();
            if ids != expected {
                return Err(format!("{name} narrowed to {ids:?}, expected {expected:?}"));
            }
            if document.pointer("/filtered").and_then(Value::as_u64) != Some(expected.len() as u64)
            {
                return Err(format!("{name} lost its filtered count: {document}"));
            }
            if document.pointer("/selected").and_then(Value::as_u64) != Some(4) {
                return Err(format!(
                    "{name} must not rewrite the stored-selection count: {document}"
                ));
            }
        }

        // `selected` stays the budget count while `filtered` counts the
        // narrowed set, and the request is echoed for audit.
        let document = filtered(&file("src/checkout.rs"))?;
        if document.pointer("/filters/file").and_then(Value::as_str) != Some("src/checkout.rs")
            || document.pointer("/filters/class") != Some(&Value::Null)
            || document.pointer("/filters/language") != Some(&Value::Null)
            || document.pointer("/filters/repair_ready") != Some(&Value::Null)
        {
            return Err(format!("narrowed list must echo its filters: {document}"));
        }

        // Dimensions combine conjunctively.
        let combined = filtered(&GapListFilter {
            file: Some("src/checkout.rs".to_string()),
            repair_ready: Some(false),
            ..Default::default()
        })?;
        if gap_ids(&combined)? != vec!["finding:test:unready".to_string()] {
            return Err(format!("combined filters must conjoin: {combined}"));
        }
        let combined = filtered(&GapListFilter {
            class: Some("weakly_exposed".to_string()),
            repair_ready: Some(true),
            ..Default::default()
        })?;
        if gap_ids(&combined)? != vec!["gap:test:ready".to_string()] {
            return Err(format!("combined filters must conjoin: {combined}"));
        }

        // An unknown value narrows to an empty disclosed page, not an error.
        let empty = filtered(&class("bogus"))?;
        if !gap_ids(&empty)?.is_empty()
            || empty.pointer("/filtered").and_then(Value::as_u64) != Some(0)
            || empty.pointer("/page/returned").and_then(Value::as_u64) != Some(0)
            || empty.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
            || empty.pointer("/selected").and_then(Value::as_u64) != Some(4)
        {
            return Err(format!(
                "unknown filter value must be an empty disclosed page: {empty}"
            ));
        }

        // Filter-then-page: the window walks the narrowed set, and the bound
        // continuation resumes narrowed.
        let first = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: 0,
                    limit: Some(1),
                    ..GapListWindow::default()
                },
                &file("src/checkout.rs"),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if first.pointer("/page/returned").and_then(Value::as_u64) != Some(1)
            || first.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
            || first.pointer("/page/next_offset").and_then(Value::as_u64) != Some(1)
            || first.pointer("/filtered").and_then(Value::as_u64) != Some(2)
        {
            return Err(format!(
                "first narrowed page must disclose its window: {first}"
            ));
        }
        if first
            .pointer("/continuation/next_page/arguments/file")
            .and_then(Value::as_str)
            != Some("src/checkout.rs")
            || first
                .pointer("/continuation/next_page/arguments/offset")
                .and_then(Value::as_u64)
                != Some(1)
            || first
                .pointer("/continuation/next_page/arguments/limit")
                .and_then(Value::as_u64)
                != Some(1)
        {
            return Err(format!(
                "the bound continuation must pin the narrowed walk: {first}"
            ));
        }
        let second = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: 1,
                    limit: Some(1),
                    ..GapListWindow::default()
                },
                &file("src/checkout.rs"),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if second.pointer("/page/has_more").and_then(Value::as_bool) != Some(false) {
            return Err(format!("second narrowed page must terminate: {second}"));
        }
        let mut walked = gap_ids(&first)?;
        walked.extend(gap_ids(&second)?);
        walked.sort();
        if walked
            != vec![
                "finding:test:unready".to_string(),
                "gap:test:ready".to_string(),
            ]
        {
            return Err(format!(
                "paged walk must cover the narrowed set once: {walked:?}"
            ));
        }
        Ok(())
    }

    /// #7464: the file matcher accepts exact, prefix, and trailing-segment
    /// spellings across the `./` boundary, and refuses partial-segment
    /// prefixes and empty filters.
    #[test]
    fn gap_file_filter_matching_is_segment_bounded() {
        for filter in [
            "./src/checkout.rs",
            "src/checkout.rs",
            "checkout.rs",
            "./src",
            "src",
            "src/",
        ] {
            assert!(
                gap_file_matches("./src/checkout.rs", filter),
                "{filter} must match ./src/checkout.rs"
            );
        }
        for filter in [
            "src/check",
            "src/checkout",
            "checkout.r",
            "src/other.rs",
            "src/checkout.rs/",
            "",
        ] {
            assert!(
                !gap_file_matches("./src/checkout.rs", filter),
                "{filter} must not match ./src/checkout.rs"
            );
        }
        assert!(!gap_file_matches("./src/checkout.rs", "./src/checkout.rs/"));
    }

    /// The shared recovery owner emits a bounded failure without cutting an
    /// executable command, even for a pathological captured root spelling.
    #[test]
    fn oversized_gap_item_recovery_leaves_mcp() -> Result<(), String> {
        let mut output = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        output.root = PathBuf::from("captured repository with spaces");
        output.base = Some("nondefault-base".to_string());
        let recovery = gap_item_recovery(&output, RefreshSource::Worktree);
        let document = json!({"evidence": "x".repeat(crate::mcp::MAX_RESPONSE_BYTES)});
        let Err(failure) = bounded_document(document, &recovery) else {
            return Err("an oversized gap item was accepted".to_string());
        };
        assert_eq!(failure.code, CODE_RESULT_TOO_LARGE);
        assert!(failure.recovery.contains("--worktree --json"));
        assert!(
            failure
                .recovery
                .contains("related tests are capped per finding")
        );
        assert!(!failure.recovery.contains("one item through ripr_get_gap"));
        output.root = PathBuf::from("\"\\".repeat(MAX_FAILURE_RECOVERY_BYTES));
        let long = gap_item_recovery(&output, RefreshSource::Worktree);
        assert_eq!(long, RECOVERY_TOO_LONG);
        assert!(!long.contains("ripr check"));
        assert!(long.len() <= MAX_FAILURE_RECOVERY_BYTES);
        Ok(())
    }

    #[test]
    fn generic_check_failure_recovery_binds_requested_root_base_and_source() -> Result<(), String> {
        // An existing root: a vanished one takes the restart recovery instead.
        let root = std::env::temp_dir().join("captured failure root");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        for source in [RefreshSource::Committed, RefreshSource::Worktree] {
            let failure = check_failure(
                &crate::core_error::CoreError::message("an untyped diagnostic"),
                &root,
                Some("captured-base"),
                source,
            );
            assert!(failure.recovery.contains("captured failure root"));
            assert!(failure.recovery.contains("--root "));
            assert!(failure.recovery.contains("captured-base"));
            assert!(failure.recovery.contains("--base "));
            let (expected, wrong) = match source {
                RefreshSource::Committed => ("--committed --json", "--worktree"),
                RefreshSource::Worktree => ("--worktree --json", "--committed"),
            };
            assert!(failure.recovery.contains(expected), "{}", failure.recovery);
            assert!(!failure.recovery.contains(wrong), "{}", failure.recovery);
            let begin = failure
                .recovery
                .find('{')
                .ok_or_else(|| format!("missing JSON retry: {}", failure.recovery))?;
            let end = failure.recovery[begin..]
                .find('}')
                .map(|end| begin + end + 1);
            let end = end.ok_or_else(|| format!("unfinished JSON retry: {}", failure.recovery))?;
            let arguments: Value = serde_json::from_str(&failure.recovery[begin..end])
                .map_err(|error| format!("invalid retry JSON: {error}"))?;
            assert_eq!(arguments["base"], "captured-base");
            // #13096: the retry always names its source, because an omitted
            // source follows the tree's current state.
            assert_eq!(arguments["source"], source.as_str());
        }
        Ok(())
    }

    /// #15105: the shared authority's base repairs are worded for the CLI
    /// (`--base trunk`, `--base HEAD --worktree`). The MCP detail keeps that
    /// wording and says once, ahead of it, which tool argument carries the
    /// flag; a detail that names no flag is left alone.
    #[test]
    fn check_failure_detail_maps_a_cli_base_flag_to_the_tool_argument() {
        use crate::core_error::CoreError;
        let root = std::env::temp_dir().join("flag note root");
        let shared = "could not resolve a default base. Other branches here: `trunk`; for example `--base trunk`.";
        for error in [
            CoreError::base_unresolvable(shared),
            CoreError::message(format!("wrapped: {shared}")),
        ] {
            let failure = check_failure(&error, &root, None, RefreshSource::Committed);
            assert!(
                failure.detail.ends_with("for example `--base trunk`."),
                "{}",
                failure.detail
            );
            assert!(
                failure.detail.starts_with(&format!(
                    "shared check authority failed ({CLI_BASE_FLAG_NOTE}): "
                )),
                "{}",
                failure.detail
            );
            assert_eq!(failure.detail.matches(CLI_BASE_FLAG_NOTE).count(), 1);
        }
        assert!(CLI_BASE_FLAG_NOTE.contains("ripr_refresh's `base` argument"));
        assert!(CLI_BASE_FLAG_NOTE.contains(r#"`--worktree` is `source: "worktree"`"#));
        let plain = check_failure(
            &CoreError::base_unresolvable("the base does not resolve"),
            &root,
            Some("gone"),
            RefreshSource::Committed,
        );
        assert_eq!(
            plain.detail,
            "shared check authority failed: the base does not resolve"
        );
    }

    /// A refresh failure whose retry cannot succeed must not say retry: a
    /// vanished root needs a restart, a shallow clone needs the history
    /// fetch, and an untyped failure on a healthy repository still retries.
    #[test]
    fn check_failure_recovery_follows_the_cause_not_a_generic_retry() -> Result<(), String> {
        use crate::core_error::CoreError;
        let dir = std::env::temp_dir().join(format!("ripr-recovery-cause-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let git = |args: &[&str]| -> Result<(), String> {
            // The production Git runner: no second process owner in tests.
            let output = crate::git::run_git_output_with_deadline(
                &dir,
                args,
                Some(std::time::Duration::from_secs(30)),
            )
            .map_err(|error| error.to_string())?;
            output
                .status
                .success()
                .then_some(())
                .ok_or_else(|| format!("git {args:?} failed"))
        };
        git(&["init", "-q", "-b", "main"])?;
        let untyped = CoreError::message("git diff failed: transient");

        // Control: healthy, full-history repository keeps the retry route.
        let healthy = check_failure(&untyped, &dir, Some("main"), RefreshSource::Committed);
        assert!(
            healthy.recovery.starts_with("retry ripr_refresh"),
            "{}",
            healthy.recovery
        );

        // Shallow clone: the fetch comes first and the retry is conditional.
        std::fs::write(dir.join(".git").join("shallow"), "0".repeat(40) + "\n")
            .map_err(|error| error.to_string())?;
        // The loader's own verdict, as its producers end their errors.
        let (diagnosis, is_shallow) =
            crate::analysis::no_merge_base_diagnosis(&dir, "main", "HEAD", None);
        assert!(
            is_shallow,
            "the fixture must be a shallow clone: {diagnosis}"
        );
        let shallow_text =
            format!("git diff failed: fatal: main...HEAD: no merge base. {diagnosis}");
        let no_base = CoreError::message(shallow_text.as_str());
        let shallow = check_failure(&no_base, &dir, Some("main"), RefreshSource::Committed);
        assert!(
            shallow.recovery.starts_with("fetch the missing history"),
            "{}",
            shallow.recovery
        );
        assert!(
            shallow.recovery.contains("fetch --unshallow"),
            "{}",
            shallow.recovery
        );
        assert!(
            shallow.recovery.contains(r#""base":"main""#),
            "{}",
            shallow.recovery
        );

        // Oversized diff scope: a nearer base, never the identical call.
        let oversized = CoreError::message(
            "diff_scope_oversized: at least 100001 changed lines exceed the RIPR_MAX_DIFF_CHANGED_LINES limit (100000)",
        );
        let big = check_failure(&oversized, &dir, Some("HEAD~200"), RefreshSource::Committed);
        assert!(big.recovery.contains("nearer `base`"), "{}", big.recovery);
        assert!(
            big.recovery.contains("fails the same way"),
            "{}",
            big.recovery
        );
        // The merge base is where the comparison already starts, so it is
        // never offered as the nearer base, and the structured remedy says
        // no retry rather than leaving it unknown.
        assert!(
            !big.recovery.contains("the merge base of your branch"),
            "{}",
            big.recovery
        );
        assert!(
            big.recovery.contains("after the current merge base"),
            "{}",
            big.recovery
        );
        assert_eq!(
            crate::domain::RefusalRemedy::from_prose(&big.recovery).retry_stated,
            Some(false),
            "{}",
            big.recovery
        );

        // Not the missing-history failure: a cancellation or an unrelated
        // untyped error on a shallow clone keeps the plain retry.
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        git(&["init", "-q", "-b", "main"])?;
        std::fs::write(dir.join(".git").join("shallow"), "0".repeat(40) + "\n")
            .map_err(|error| error.to_string())?;
        let cancelled: CoreError = crate::analysis::cancellation::AnalysisCancellation {
            kind: crate::analysis::cancellation::AnalysisAbortKind::Cancelled,
        }
        .into();
        // Git's bare wording with no shallow verdict, and the unclassified
        // hint whose root path embeds the phrase, are not the verdict.
        let bare = CoreError::message("git diff failed: fatal: main...HEAD: no merge base");
        let root_phrase = CoreError::message(
            "git diff failed: fatal: bad object. Re-run `git -C /no merge base/This is a shallow clone, so diff main...HEAD` to see Git's full error.",
        );
        for error in [
            &cancelled,
            &CoreError::message("unrelated io failure"),
            &bare,
            &root_phrase,
        ] {
            let failure = check_failure(error, &dir, Some("main"), RefreshSource::Committed);
            assert!(
                failure.recovery.starts_with("retry ripr_refresh"),
                "{}",
                failure.recovery
            );
        }
        // The real wording, through the real Context wrapper, still matches.
        let wrapped = CoreError::message(shallow_text.as_str()).with_context("loading diff");
        let failure = check_failure(&wrapped, &dir, Some("main"), RefreshSource::Committed);
        assert!(
            failure.recovery.starts_with("fetch the missing history"),
            "{}",
            failure.recovery
        );
        // A typed kind wins over the shallow clone.
        let typed = check_failure(
            &CoreError::base_unresolvable("no such base"),
            &dir,
            Some("gone"),
            RefreshSource::Committed,
        );
        assert!(
            typed.recovery.contains("different `base`"),
            "{}",
            typed.recovery
        );
        // The oversized guard matches through a Context wrapper too.
        let wrapped_big = CoreError::message(
            "diff_scope_oversized: at least 100001 changed lines exceed the limit",
        )
        .with_context("loading diff");
        let failure = check_failure(&wrapped_big, &dir, Some("main"), RefreshSource::Committed);
        assert!(
            failure.recovery.contains("nearer `base`"),
            "{}",
            failure.recovery
        );

        // Unrelated histories on a full clone: the loader says no shallow
        // clone, so the verdict tail is absent and the retry stays.
        let _ = std::fs::remove_file(dir.join(".git").join("shallow"));
        let (unrelated, is_shallow) =
            crate::analysis::no_merge_base_diagnosis(&dir, "main", "HEAD", None);
        assert!(!is_shallow, "{unrelated}");
        let failure = check_failure(
            &CoreError::message(format!("git diff failed: no merge base. {unrelated}")),
            &dir,
            Some("main"),
            RefreshSource::Committed,
        );
        assert!(
            failure.recovery.starts_with("retry ripr_refresh"),
            "{}",
            failure.recovery
        );

        // Deleted root: restart, never retry, for the untyped family and for
        // every typed kind that would otherwise retry or change `base`.
        std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
        for error in [
            untyped,
            CoreError::base_unresolvable("no such base"),
            CoreError::analysis_timeout("deadline passed"),
            CoreError::git_invocation_timeout("git diff", 1000, true),
            CoreError::message(shallow_text.as_str()),
        ] {
            let gone = check_failure(&error, &dir, Some("main"), RefreshSource::Committed);
            assert_eq!(gone.recovery, RESTART_ROOT_GONE_RECOVERY, "{error}");
        }
        assert!(RESTART_ROOT_GONE_RECOVERY.contains("--root"));
        assert_eq!(
            crate::domain::RefusalRemedy::from_prose(RESTART_ROOT_GONE_RECOVERY).retry_stated,
            Some(false)
        );
        assert!(!RESTART_ROOT_GONE_RECOVERY.starts_with("retry"));
        Ok(())
    }

    /// #15105 review: the detail is cut at `MAX_FAILURE_DETAIL_CHARS`, and the
    /// default-base text lists up to five branch names. With the producer's
    /// own wording and long branch names the cut lands inside the shared
    /// text, never inside the mapping.
    #[test]
    fn a_truncated_check_failure_detail_keeps_the_whole_flag_mapping() {
        use crate::core_error::CoreError;
        let branches = [
            "develop/platform-runtime",
            "release/2026-q1-platform",
            "release/2026-q2-platform",
            "release/2026-q3-platform",
            "release/2026-q4-platform",
        ]
        .map(|name| format!("`{name}`"))
        .join(", ");
        let shared = format!(
            "could not resolve a default base (no origin/main, origin/master, or local main/master found). Other branches here: {branches}; for example `--base develop/platform-runtime`. Pass `--base <ref>` to diff against a specific ref, or run `ripr pilot --root .` for whole-repository exploration."
        );
        let root = std::env::temp_dir().join("long flag note root");
        let failure = check_failure(
            &CoreError::base_unresolvable(shared.as_str()),
            &root,
            None,
            RefreshSource::Committed,
        );
        assert!(
            shared.chars().count() + CLI_BASE_FLAG_NOTE.chars().count() > MAX_FAILURE_DETAIL_CHARS,
            "the fixture must exceed the bound to exercise the cut"
        );
        assert!(failure.detail.ends_with('…'), "{}", failure.detail);
        assert!(
            failure.detail.contains(CLI_BASE_FLAG_NOTE),
            "{}",
            failure.detail
        );
        assert!(
            failure.detail.contains("`release/2026-q4-platform`"),
            "the candidate list must survive the cut: {}",
            failure.detail
        );
    }

    /// #13096: a base refusal under an explicit committed request names
    /// `source: "committed"` in every retry it prints. A base-only retry would
    /// take the default input selection, which reads saved tracked edits on a
    /// dirty tree and so analyzes different input than the refused request.
    #[test]
    fn base_refusal_retries_keep_the_requested_source() -> Result<(), String> {
        let root = std::env::temp_dir().join("base refusal root");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        for source in [RefreshSource::Committed, RefreshSource::Worktree] {
            for base in [None, Some("missing-base")] {
                let failure = check_failure(
                    &crate::core_error::CoreError::base_unresolvable("no such ref"),
                    &root,
                    base,
                    source,
                );
                let retries: Vec<Value> = failure
                    .recovery
                    .match_indices('{')
                    .filter_map(|(begin, _)| {
                        let end = failure.recovery[begin..].find('}')? + begin + 1;
                        serde_json::from_str(&failure.recovery[begin..end]).ok()
                    })
                    .collect();
                if retries.is_empty() {
                    return Err(format!("no JSON retry: {}", failure.recovery));
                }
                for retry in retries {
                    assert_eq!(retry["source"], source.as_str(), "{}", failure.recovery);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn refused_output_recovery_preserves_root_base_and_source() -> Result<(), String> {
        for source in [RefreshSource::Committed, RefreshSource::Worktree] {
            for (kind, limitation_kind) in [
                (
                    AnalysisOutcomeKind::AnalysisFailed,
                    AnalysisLimitationKind::ProducerFailure,
                ),
                (
                    AnalysisOutcomeKind::UnsupportedInput,
                    AnalysisLimitationKind::CombinedHunkUnsupported,
                ),
            ] {
                let mut output = output(kind, 0, vec![limitation(limitation_kind)?])?;
                output.root = std::env::temp_dir().join("refused output root");
                output.base = Some("refused-output-base".to_string());
                let failure = Snapshot::from_output_admitted(
                    &output,
                    None,
                    &super::super::repair_admission::SeamAdmission::unevaluated(),
                    source,
                )
                .err()
                .ok_or("a refused producer outcome became a snapshot")?;
                assert!(
                    failure.recovery.contains("refused output root"),
                    "{}",
                    failure.recovery
                );
                assert!(
                    failure.recovery.contains("refused-output-base"),
                    "{}",
                    failure.recovery
                );
                let expected = if source == RefreshSource::Worktree {
                    "--worktree --json"
                } else {
                    "--committed --json"
                };
                assert!(failure.recovery.contains(expected), "{}", failure.recovery);
                let begin = failure.recovery.find('{').ok_or("missing MCP retry")?;
                let end = failure.recovery[begin..]
                    .find('}')
                    .map(|end| begin + end + 1)
                    .ok_or("unfinished MCP retry")?;
                let arguments: Value = serde_json::from_str(&failure.recovery[begin..end])
                    .map_err(|error| error.to_string())?;
                assert_eq!(arguments["source"], source.as_str());
                if kind == AnalysisOutcomeKind::AnalysisFailed {
                    assert_eq!(arguments["base"], "refused-output-base");
                } else {
                    assert_eq!(arguments["base"], "<revision>");
                }
            }
        }
        Ok(())
    }

    /// #9360: the omission disclosure pages on its own axis. A selection with
    /// more omitted identities than one window used to render all of them
    /// inside the non-pageable shell, so enough omissions failed the whole
    /// listing with `result_too_large`. Now each response carries at most
    /// [`OMITTED_WINDOW`] identities and `omitted_page` walks the rest
    /// exactly once.
    #[test]
    fn omission_disclosure_pages_independently_of_items() -> Result<(), String> {
        let session = session_with_findings(700)?;
        let list = |omitted_offset: usize| -> Result<Value, String> {
            session
                .list_gaps(
                    None,
                    GapListWindow {
                        limit: Some(1),
                        omitted_offset,
                        ..GapListWindow::default()
                    },
                    &GapListFilter::default(),
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        let first = list(0)?;
        let total = first["omitted"].as_u64().ok_or("missing omitted count")? as usize;
        if total <= OMITTED_WINDOW {
            return Err(format!(
                "fixture must omit more than one window ({OMITTED_WINDOW}), got {total}"
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut document = first;
        let mut windows = 0usize;
        loop {
            let ids = document["omitted_items"]
                .as_array()
                .ok_or("omitted_items must be an array")?;
            if ids.len() > OMITTED_WINDOW {
                return Err(format!("window exceeded the cap: {}", ids.len()));
            }
            if document["omitted_page"]["returned"] != json!(ids.len()) {
                return Err(format!("returned must count the window: {document}"));
            }
            for item in ids {
                let id = item["canonical_id"].as_str().ok_or("omitted id")?;
                if !seen.insert(id.to_string()) {
                    return Err(format!("omitted identity repeated across windows: {id}"));
                }
            }
            windows += 1;
            let page = &document["omitted_page"];
            match page["next_offset"].as_u64() {
                Some(next) => {
                    if page["has_more"] != json!(true)
                        || document["continuation"]["next_omitted_page"]["arguments"]["omitted_offset"]
                            != json!(next)
                    {
                        return Err(format!(
                            "continuation must name the next window: {document}"
                        ));
                    }
                    document = list(next as usize)?;
                }
                None => {
                    if page["has_more"] != json!(false)
                        || !document["continuation"]["next_omitted_page"].is_null()
                    {
                        return Err(format!("last window must close the route: {document}"));
                    }
                    break;
                }
            }
        }
        if seen.len() != total || windows < 2 {
            return Err(format!(
                "walk must cover every omission once: saw {} of {total} in {windows} windows",
                seen.len()
            ));
        }
        // A past-end window is an empty disclosed window at the echoed offset.
        let past = list(total + 50)?;
        if past["omitted_items"] != json!([])
            || past["omitted_page"]["offset"] != json!(total + 50)
            || past["omitted_page"]["has_more"] != json!(false)
        {
            return Err(format!("past-end window must be empty and closed: {past}"));
        }
        Ok(())
    }

    /// #9360 review: the omission window is byte-bound as well as
    /// count-bound. Long canonical identities used to make a 200-entry
    /// window outgrow the document ceiling; now the window stops at its byte
    /// budget and the walk still covers every omission once.
    #[test]
    fn long_omitted_identities_are_byte_fitted_and_fully_walked() -> Result<(), String> {
        let session = session_with_padded_findings(700, 600)?;
        let list = |omitted_offset: usize| -> Result<Value, String> {
            session
                .list_gaps(
                    None,
                    GapListWindow {
                        limit: Some(1),
                        omitted_offset,
                        ..GapListWindow::default()
                    },
                    &GapListFilter::default(),
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| format!("window at {omitted_offset} failed: {}", failure.detail))
        };
        let mut document = list(0)?;
        let total = document["omitted"]
            .as_u64()
            .ok_or("missing omitted count")?;
        let mut seen = std::collections::BTreeSet::new();
        let mut shortened = false;
        loop {
            let ids = document["omitted_items"]
                .as_array()
                .ok_or("omitted_items must be an array")?;
            if ids.is_empty() {
                return Err(format!("a window must make progress: {document}"));
            }
            shortened |=
                ids.len() < OMITTED_WINDOW && document["omitted_page"]["has_more"] == json!(true);
            for item in ids {
                let id = item["canonical_id"].as_str().ok_or("omitted id")?;
                if !seen.insert(id.to_string()) {
                    return Err(format!("omitted identity repeated: {id}"));
                }
            }
            match document["omitted_page"]["next_offset"].as_u64() {
                Some(next) => {
                    let next = usize::try_from(next).map_err(|error| error.to_string())?;
                    document = list(next)?;
                }
                None => break,
            }
        }
        if !shortened {
            return Err("fixture must exercise the byte budget, not only the count cap".into());
        }
        if seen.len() as u64 != total {
            return Err(format!("walk saw {} of {total} omissions", seen.len()));
        }
        Ok(())
    }

    /// #9360 review: each continuation route replays the whole request and
    /// advances only its own axis. Following `next_page` keeps the requested
    /// omission window; following `next_omitted_page` keeps the filters and
    /// item window.
    #[test]
    fn continuation_routes_preserve_the_other_axis() -> Result<(), String> {
        let session = session_with_findings(700)?;
        let filter = GapListFilter {
            file: Some("src".to_string()),
            ..GapListFilter::default()
        };
        let document = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: 1,
                    limit: Some(2),
                    omitted_offset: 5,
                    ..GapListWindow::default()
                },
                &filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let next_page = &document["continuation"]["next_page"]["arguments"];
        if next_page["omitted_offset"] != json!(5) || next_page["file"] != json!("src") {
            return Err(format!(
                "next_page lost the omission window or filter: {next_page}"
            ));
        }
        let next_omitted = &document["continuation"]["next_omitted_page"]["arguments"];
        if next_omitted["offset"] != json!(1)
            || next_omitted["limit"] != json!(2)
            || next_omitted["file"] != json!("src")
            || next_omitted["snapshot_id"] != document["snapshot_id"]
        {
            return Err(format!(
                "next_omitted_page lost the item window or filter: {next_omitted}"
            ));
        }
        Ok(())
    }

    /// Following both opt-in routes walks each axis once, with no cross-axis
    /// inventory replay. The expected identities come from the stored selection.
    #[test]
    fn independent_continuations_cover_both_axes_without_replay() -> Result<(), String> {
        use std::collections::BTreeSet;

        let session = session_with_findings(700)?;
        let snapshot = session
            .active_snapshot(None)
            .map_err(|failure| failure.detail)?;
        let expected_items: BTreeSet<String> = snapshot
            .selection
            .selected_ids()
            .map(str::to_string)
            .collect();
        let expected_omitted: BTreeSet<String> = snapshot
            .selection
            .omitted
            .iter()
            .map(|item| item.canonical_id.clone())
            .collect();
        if expected_items.len() < 3 || expected_omitted.len() <= OMITTED_WINDOW {
            return Err("fixture must cover multiple item and omission pages".into());
        }
        let filter = GapListFilter {
            file: Some("src".to_string()),
            ..GapListFilter::default()
        };
        let list = |args: &Value| -> Result<Value, String> {
            if args["snapshot_id"] != json!(snapshot.snapshot_id)
                || args["file"] != json!("src")
                || args["limit"] != json!(2)
                || args["independent_pages"] != json!(true)
            {
                return Err(format!("continuation lost a binding: {args}"));
            }
            let offset = args["offset"].as_u64().ok_or("missing offset")? as usize;
            let omitted_offset = args
                .get("omitted_offset")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            session
                .list_gaps(
                    Some(&snapshot.snapshot_id),
                    GapListWindow {
                        offset,
                        omitted_offset,
                        limit: Some(2),
                        independent_pages: true,
                    },
                    &filter,
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)
        };
        let first = list(&json!({
            "snapshot_id": snapshot.snapshot_id,
            "file": "src",
            "limit": 2,
            "offset": 0,
            "independent_pages": true,
        }))?;
        let mut items = BTreeSet::new();
        let mut omitted = BTreeSet::new();
        let collect =
            |document: &Value, key: &str, seen: &mut BTreeSet<String>| -> Result<(), String> {
                for entry in document[key].as_array().ok_or("missing array")? {
                    let id = entry["canonical_id"].as_str().ok_or("missing id")?;
                    if !seen.insert(id.to_string()) {
                        return Err(format!("repeated {key}: {id}"));
                    }
                }
                Ok(())
            };
        collect(&first, "items", &mut items)?;
        collect(&first, "omitted_items", &mut omitted)?;
        let mut item_route = first.pointer("/continuation/next_page/arguments").cloned();
        let mut omission_route = first
            .pointer("/continuation/next_omitted_page/arguments")
            .cloned();
        let mut item_pages = 0;
        while let Some(args) = item_route {
            let doc = list(&args)?;
            if doc["omitted_items"] != json!([]) || doc["omitted_page"]["has_more"] != json!(false)
            {
                return Err(format!("item continuation replayed omissions: {doc}"));
            }
            collect(&doc, "items", &mut items)?;
            item_route = doc.pointer("/continuation/next_page/arguments").cloned();
            item_pages += 1;
            if item_pages > expected_items.len() {
                return Err("item walk did not terminate".into());
            }
        }
        let mut omission_pages = 0;
        while let Some(args) = omission_route {
            let doc = list(&args)?;
            if doc["items"] != json!([]) || doc["page"]["has_more"] != json!(false) {
                return Err(format!("omission continuation replayed items: {doc}"));
            }
            collect(&doc, "omitted_items", &mut omitted)?;
            omission_route = doc
                .pointer("/continuation/next_omitted_page/arguments")
                .cloned();
            omission_pages += 1;
            if omission_pages > expected_omitted.len() {
                return Err("omission walk did not terminate".into());
            }
        }
        if item_pages == 0
            || omission_pages == 0
            || items != expected_items
            || omitted != expected_omitted
        {
            return Err(format!(
                "walk coverage mismatch: items {} / {}, omissions {} / {}",
                items.len(),
                expected_items.len(),
                omitted.len(),
                expected_omitted.len()
            ));
        }
        let changed = session_with_findings(701)?;
        let failure = changed
            .list_gaps(
                Some(&snapshot.snapshot_id),
                GapListWindow {
                    independent_pages: true,
                    ..GapListWindow::default()
                },
                &filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .err()
            .ok_or("stale pin accepted")?;
        if failure.code != CODE_STALE_SNAPSHOT {
            return Err(format!("wrong stale refusal: {failure:?}"));
        }
        Ok(())
    }

    #[test]
    fn independent_omission_route_uses_filtered_end_and_respects_envelope() -> Result<(), String> {
        let session = session_with_findings(700)?;
        let snapshot = session
            .active_snapshot(None)
            .map_err(|failure| failure.detail)?;
        let selected: std::collections::BTreeSet<&str> =
            snapshot.selection.selected_ids().collect();
        let file = snapshot
            .items
            .iter()
            .find(|item| selected.contains(item.canonical_id.as_str()))
            .ok_or("no selected item")?
            .file
            .clone();
        let filter = GapListFilter {
            file: Some(file),
            ..GapListFilter::default()
        };
        let window = GapListWindow {
            limit: Some(1),
            independent_pages: true,
            ..GapListWindow::default()
        };
        let page = session
            .list_gaps(
                Some(&snapshot.snapshot_id),
                window,
                &filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let filtered = page["filtered"].as_u64().ok_or("missing filtered count")?;
        if filtered == 0 || filtered >= selected.len() as u64 {
            return Err(format!(
                "fixture must select a strict nonempty subset: {page}"
            ));
        }
        let args = &page["continuation"]["next_omitted_page"]["arguments"];
        if args["offset"] != json!(filtered)
            || args["file"] != json!(filter.file)
            || args["snapshot_id"] != json!(snapshot.snapshot_id)
            || args["independent_pages"] != json!(true)
        {
            return Err(format!(
                "omission route lost filtered end or binding: {args}"
            ));
        }
        let size = crate::mcp::protocol::structured_envelope_bytes(&page)?;
        let fit = session
            .list_gaps(Some(&snapshot.snapshot_id), window, &filter, size)
            .map_err(|failure| format!("exact-fit envelope refused: {}", failure.detail))?;
        let fitted_size = crate::mcp::protocol::structured_envelope_bytes(&fit)?;
        if fitted_size > size {
            return Err("fitted envelope exceeded budget".into());
        }
        match session.list_gaps(
            Some(&snapshot.snapshot_id),
            window,
            &filter,
            size.saturating_sub(1),
        ) {
            Ok(smaller) => {
                let actual = crate::mcp::protocol::structured_envelope_bytes(&smaller)?;
                if actual >= size {
                    return Err("smaller budget admitted oversized envelope".into());
                }
            }
            Err(failure) if failure.code == CODE_RESULT_TOO_LARGE => {}
            Err(failure) => return Err(format!("unexpected boundary refusal: {failure:?}")),
        }
        Ok(())
    }

    /// #6021: an aggregate listing too large for one wire response degrades
    /// to disclosed pages. The old behavior returned the whole budget-
    /// approved document and let the tool envelope fail `result_too_large`
    /// after approval — the approved-then-dead sequence. Now the default
    /// call byte-fills one wire-fitting page, discloses the window, and
    /// walking `page.next_offset` covers the selection exactly once.
    #[test]
    fn oversized_aggregate_listing_pages_instead_of_dying_after_budget_approval()
    -> Result<(), String> {
        let session = session_with_findings(700)?;
        let document = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;

        // The page itself must fit the wire envelope end to end, with the
        // advertised structured copy intact: the tool declares an
        // outputSchema, so a paged success may not drop structuredContent
        // (#6021 review).
        let envelope =
            crate::mcp::protocol::tool_result(document.clone(), crate::mcp::MAX_RESPONSE_BYTES)
                .map_err(|error| format!("paged listing must ship: {error}"))?;
        let envelope_bytes = serde_json::to_vec(&envelope).map_err(|error| error.to_string())?;
        if envelope_bytes.len() > crate::mcp::MAX_RESPONSE_BYTES {
            return Err(format!(
                "the paged envelope must fit the wire bound, got {} bytes",
                envelope_bytes.len()
            ));
        }
        if envelope.get("structuredContent").is_none() {
            return Err(
                "a paged listing must keep its structured result; the page trim must size the \
                 double envelope, not fall back to text-only"
                    .to_string(),
            );
        }
        // A byte-filled page must actually sit at the tool document ceiling.
        let document_bytes = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
        if document_bytes.len() > crate::mcp::MAX_TOOL_DOCUMENT_BYTES {
            return Err(format!(
                "the default page must respect the tool document ceiling, got {} bytes",
                document_bytes.len()
            ));
        }

        let selected = document
            .pointer("/selected")
            .and_then(Value::as_u64)
            .ok_or_else(|| "list lost its selected count".to_string())?;
        let returned = document
            .pointer("/page/returned")
            .and_then(Value::as_u64)
            .ok_or_else(|| "list lost its page window".to_string())?;
        if returned == 0 || returned >= selected {
            return Err(format!(
                "a byte-filled page must be partial: returned {returned} of {selected}"
            ));
        }
        if document.pointer("/page/has_more").and_then(Value::as_bool) != Some(true) {
            return Err("a partial page must disclose has_more".to_string());
        }
        if document
            .pointer("/page/next_offset")
            .and_then(Value::as_u64)
            != Some(returned)
        {
            return Err("next_offset must resume after the returned page".to_string());
        }
        if document
            .pointer("/items")
            .and_then(Value::as_array)
            .map(|items| items.len())
            != Some(returned as usize)
        {
            return Err("items must carry exactly the returned page".to_string());
        }
        if document
            .pointer("/continuation/next_page/tool")
            .and_then(Value::as_str)
            != Some("ripr_list_gaps")
        {
            return Err("a partial page must name the next-page route".to_string());
        }
        // The generated next-page route pins the snapshot identity, so a
        // refresh between pages fails closed with stale_snapshot instead of
        // silently mixing snapshots (#6021 review).
        let snapshot_id = document
            .pointer("/snapshot_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "list lost its snapshot identity".to_string())?
            .to_string();
        if document
            .pointer("/continuation/next_page/arguments/snapshot_id")
            .and_then(Value::as_str)
            != Some(snapshot_id.as_str())
        {
            return Err(format!(
                "next_page must pin the snapshot identity {snapshot_id}: {document}"
            ));
        }

        // Walking next_offset covers the selection exactly once, in order,
        // ending in a disclosed final page.
        let mut seen = std::collections::BTreeSet::new();
        let mut pages = 0usize;
        let mut offset = 0usize;
        loop {
            let document = session
                .list_gaps(
                    None,
                    GapListWindow {
                        offset,
                        limit: None,
                        ..GapListWindow::default()
                    },
                    &GapListFilter::default(),
                    crate::mcp::MAX_RESPONSE_BYTES,
                )
                .map_err(|failure| failure.detail)?;
            let ids = document
                .pointer("/items")
                .and_then(Value::as_array)
                .ok_or_else(|| "page lost its items".to_string())?;
            if ids.is_empty() {
                return Err(format!("page at offset {offset} returned no items"));
            }
            for id in ids {
                let id = id
                    .pointer("/canonical_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "item summary lost its identity".to_string())?;
                if !seen.insert(id.to_string()) {
                    return Err(format!("identity {id} appeared on two pages"));
                }
            }
            pages += 1;
            match document.pointer("/page/has_more").and_then(Value::as_bool) {
                Some(true) => {
                    offset = document
                        .pointer("/page/next_offset")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| "has_more without next_offset".to_string())?
                        as usize;
                }
                Some(false) => break,
                other => return Err(format!("page lost has_more: {other:?}")),
            }
            if pages > selected as usize {
                return Err("paging must terminate".to_string());
            }
        }
        if seen.len() != selected as usize {
            return Err(format!(
                "walked {} identities but the selection holds {selected}",
                seen.len()
            ));
        }

        // An explicit limit caps the page and is disclosed.
        let limited = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: 0,
                    limit: Some(1),
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if limited.pointer("/page/limit").and_then(Value::as_u64) != Some(1)
            || limited.pointer("/page/returned").and_then(Value::as_u64) != Some(1)
            || limited.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
        {
            return Err(format!(
                "an explicit limit must cap and disclose: {limited}"
            ));
        }
        // An offset past the selection is an empty disclosed page, not an
        // error, and the window echoes the requested offset rather than the
        // clamped slice start (#6021 review).
        let requested_offset = selected as usize + 5;
        let beyond = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: requested_offset,
                    limit: None,
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if beyond
            .pointer("/items")
            .and_then(Value::as_array)
            .map(|items| !items.is_empty())
            != Some(false)
            || beyond.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
            || beyond.pointer("/page/next_offset") != Some(&Value::Null)
            || beyond.pointer("/page/offset").and_then(Value::as_u64)
                != Some(requested_offset as u64)
        {
            return Err(format!(
                "an offset past the selection must be an empty final page echoing the request: {beyond}"
            ));
        }
        Ok(())
    }

    /// #6021: below the wire ceiling the default listing still ships the
    /// whole selection in one page — the small-workspace contract is
    /// unchanged apart from the added page disclosure.
    #[test]
    fn fitting_listing_ships_whole_with_a_closed_page_window() -> Result<(), String> {
        let session = session_with_findings(3)?;
        let document = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        if document.pointer("/selected").and_then(Value::as_u64) != Some(3)
            || document
                .pointer("/items")
                .and_then(Value::as_array)
                .map(|items| items.len())
                != Some(3)
        {
            return Err(format!("small selection must ship whole: {document}"));
        }
        if document.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
            || document.pointer("/page/next_offset") != Some(&Value::Null)
            || document.pointer("/page/returned").and_then(Value::as_u64) != Some(3)
        {
            return Err(format!(
                "a complete listing must close its window: {document}"
            ));
        }
        let envelope = crate::mcp::protocol::tool_result(document, crate::mcp::MAX_RESPONSE_BYTES)
            .map_err(|error| format!("small listing must ship: {error}"))?;
        if envelope.get("structuredContent").is_none() {
            return Err("a fitting listing must keep structuredContent".to_string());
        }
        Ok(())
    }

    /// #9895: the refusal recovery names what the caller can change. A
    /// shell that overflows only because of the echoed filter value names
    /// the filter; a shell that overflows on its own keeps the snapshot
    /// identity route.
    #[test]
    fn list_gaps_overflow_recovery_names_the_shrinkable_cause() -> Result<(), String> {
        let session = session_with_findings(2)?;
        // An empty page at a past-end offset with no filter echo IS the
        // no-echo shell probe: its envelope sizes every later comparison.
        let shell_probe = session
            .list_gaps(
                None,
                GapListWindow {
                    offset: 10,
                    limit: None,
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let shell_envelope = crate::mcp::protocol::structured_envelope_bytes(&shell_probe)
            .map_err(|error| error.to_string())?;
        // A budget the no-echo shell fits with slack to spare: only the
        // echoed filter can push the with-filter shell past it.
        let filter_budget = shell_envelope + 64;
        let huge_echo = GapListFilter {
            file: Some("x".repeat(4_000)),
            ..GapListFilter::default()
        };
        let filter_refusal: AttemptFailure = match session.list_gaps(
            None,
            GapListWindow::default(),
            &huge_echo,
            filter_budget,
        ) {
            Ok(value) => {
                return Err(format!(
                    "a 4000-character filter echo must overflow the {filter_budget}-byte budget: {value}"
                ));
            }
            Err(failure) => failure,
        };
        if filter_refusal.code != CODE_RESULT_TOO_LARGE
            || filter_refusal.recovery != RECOVERY_GAP_LIST_FILTER_TOO_LARGE
        {
            return Err(format!(
                "filter-driven overflow must name the filter: {filter_refusal:?}"
            ));
        }
        // No filter echo at all: a budget a few bytes below the same shell
        // refuses with the identity route, because nothing caller-side can
        // shrink the disclosure. (The probe's past-end offset renders one
        // byte longer than the default window's, hence the margin.)
        let identity_refusal = match session.list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            shell_envelope.saturating_sub(4),
        ) {
            Ok(value) => {
                return Err(format!(
                    "a budget below the empty shell must refuse: {value}"
                ));
            }
            Err(failure) => failure,
        };
        if identity_refusal.code != CODE_RESULT_TOO_LARGE
            || identity_refusal.recovery != RECOVERY_GAP_LIST_IDENTITY_ROUTE
        {
            return Err(format!(
                "shell-driven overflow must keep the identity route: {identity_refusal:?}"
            ));
        }
        Ok(())
    }

    /// #9895 review: the document-branch attribution charges the same
    /// `reserve` margin the page budget charges. A shell that fits raw at
    /// the zero offset but overflows once the echoed window gains a digit
    /// (a past-end offset renders longer than the zero-page shell probe) is
    /// still echo-driven and must name the filter, not the identity route.
    /// The reserve-only negative control — shell plus reserve over the
    /// ceiling, the final rendered document under it — must keep shipping.
    #[test]
    fn document_branch_attribution_charges_the_page_metadata_reserve() -> Result<(), String> {
        let session = session_with_findings(2)?;
        let window = |offset: usize| GapListWindow {
            offset,
            limit: None,
            ..GapListWindow::default()
        };
        let echo = |len: usize| GapListFilter {
            file: Some("x".repeat(len)),
            ..GapListFilter::default()
        };
        let refuses_at_offset_zero = |len: usize| -> Result<bool, String> {
            match session.list_gaps(None, window(0), &echo(len), crate::mcp::MAX_RESPONSE_BYTES) {
                Ok(_) => Ok(false),
                Err(failure) if failure.code == CODE_RESULT_TOO_LARGE => Ok(true),
                Err(failure) => Err(format!("unexpected refusal: {failure:?}")),
            }
        };
        // Largest echo whose zero-offset page still ships: the document
        // guard measures the raw document against MAX_TOOL_DOCUMENT_BYTES,
        // and the envelope stays clear (the double envelope only exceeds the
        // wire budget well above the document ceiling), so the search edge
        // sits exactly at the document ceiling.
        let (mut low, mut high) = (0usize, 70_000usize);
        while low < high {
            let mid = (low + high).div_ceil(2);
            if refuses_at_offset_zero(mid)? {
                high = mid - 1;
            } else {
                low = mid;
            }
        }
        let edge_echo = low;
        if session
            .list_gaps(
                None,
                window(0),
                &echo(edge_echo),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .is_err()
        {
            return Err("the edge echo must still ship at offset zero".to_string());
        }
        // One more window digit (offset ten renders two digits) pushes the
        // final document past the ceiling; without the echo the shell fits
        // with reserve to spare, so the attribution must name the filter.
        let metadata_refusal = match session.list_gaps(
            None,
            window(10),
            &echo(edge_echo),
            crate::mcp::MAX_RESPONSE_BYTES,
        ) {
            Ok(value) => {
                return Err(format!(
                    "the echoed window metadata must tip the edge echo over: {value}"
                ));
            }
            Err(failure) => failure,
        };
        if metadata_refusal.code != CODE_RESULT_TOO_LARGE
            || metadata_refusal.recovery != RECOVERY_GAP_LIST_FILTER_TOO_LARGE
        {
            return Err(format!(
                "echo-driven document overflow must name the filter: {metadata_refusal:?}"
            ));
        }
        // Reserve-only negative control: 255 fewer echo bytes leave the
        // shell plus reserve under the ceiling even though the shell alone
        // is within 256 bytes of it; the widest window echo (20 digits)
        // must still ship.
        let reserve_echo = edge_echo.saturating_sub(255);
        if session
            .list_gaps(
                None,
                window(usize::MAX),
                &echo(reserve_echo),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .is_err()
        {
            return Err(
                "reserve exhaustion alone must not refuse: the rendered document fits".to_string(),
            );
        }
        Ok(())
    }

    /// #7768: the pager's structured-envelope fit decision runs on the
    /// caller's id-aware budget. One byte below the empty-page envelope
    /// (the minimum page) refuses typed with the current snapshot bound;
    /// one byte below the whole listing bisects to a smaller structured
    /// page with its continuation intact instead of shipping an envelope
    /// the wire must replace.
    #[test]
    fn list_gaps_honors_the_id_aware_envelope_budget() -> Result<(), String> {
        let session = session_with_findings(4)?;
        let whole = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let whole_items = whole
            .pointer("/items")
            .and_then(Value::as_array)
            .ok_or_else(|| "whole listing lost its items".to_string())?
            .len();
        let snapshot_id = whole["snapshot_id"]
            .as_str()
            .ok_or("whole listing lost its snapshot identity")?
            .to_string();
        let no_match = GapListFilter {
            file: Some("src/no-such-file.rs".to_string()),
            ..GapListFilter::default()
        };
        let empty = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &no_match,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let empty_bytes = crate::mcp::protocol::structured_envelope_bytes(&empty)
            .map_err(|error| error.to_string())?;
        let refusal = session.list_gaps(None, GapListWindow::default(), &no_match, empty_bytes - 1);
        let checked: Result<(), String> = match refusal {
            Ok(value) => Err(format!(
                "a budget below the empty page must refuse typed: {value}"
            )),
            Err(failure) => {
                if failure.code != CODE_RESULT_TOO_LARGE
                    || !failure.detail.contains("even one page")
                    || !failure.detail.contains(&(empty_bytes - 1).to_string())
                    || failure
                        .data
                        .pointer("/current_snapshot_id")
                        .and_then(Value::as_str)
                        != Some(snapshot_id.as_str())
                {
                    return Err(format!(
                        "the empty-page refusal lost its typed shape or identity: {failure:?}"
                    ));
                }
                Ok(())
            }
        };
        checked?;
        let whole_bytes = crate::mcp::protocol::structured_envelope_bytes(&whole)
            .map_err(|error| error.to_string())?;
        let truncated = session
            .list_gaps(
                None,
                GapListWindow::default(),
                &GapListFilter::default(),
                whole_bytes - 1,
            )
            .map_err(|failure| {
                format!("a one-byte-narrower budget must still page: {failure:?}")
            })?;
        let returned = truncated
            .pointer("/page/returned")
            .and_then(Value::as_u64)
            .ok_or("truncated page lost its window")?;
        if returned == 0
            || returned as usize >= whole_items
            || truncated.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
            || truncated.pointer("/page/next_offset").is_none()
            || truncated
                .pointer("/items")
                .and_then(Value::as_array)
                .is_none()
        {
            return Err(format!(
                "the truncated page must make progress and disclose the window: {truncated}"
            ));
        }
        let truncated_bytes = crate::mcp::protocol::structured_envelope_bytes(&truncated)
            .map_err(|error| error.to_string())?;
        if truncated_bytes > whole_bytes - 1 {
            return Err(format!(
                "the truncated page must fit the narrowed budget: {truncated_bytes} > {}",
                whole_bytes - 1
            ));
        }
        Ok(())
    }

    #[test]
    fn snapshot_resource_binds_identity_and_typed_outcome() -> Result<(), String> {
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let current = session
            .last_good
            .as_ref()
            .ok_or_else(|| "missing snapshot".to_string())?
            .snapshot_id
            .clone();
        let document = session
            .snapshot_document(&current)
            .map_err(|failure| failure.detail)?;
        if document.pointer("/schema_version").and_then(Value::as_str)
            != Some(SNAPSHOT_SCHEMA_VERSION)
        {
            return Err(format!("snapshot resource lost its schema: {document}"));
        }
        if document.pointer("/snapshot_id").and_then(Value::as_str) != Some(current.as_str()) {
            return Err("snapshot resource lost its identity".to_string());
        }
        if document.pointer("/outcome/kind").and_then(Value::as_str) != Some("complete_no_findings")
        {
            return Err(format!(
                "snapshot resource lost the typed outcome: {document}"
            ));
        }
        Ok(())
    }

    #[test]
    fn unknown_item_fails_closed_and_never_fabricates_evidence() -> Result<(), String> {
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        expect_code(session.get_gap("gap:missing", None), CODE_ITEM_NOT_FOUND)?;
        Ok(())
    }

    #[test]
    fn session_document_projects_attempt_state_and_built_in_profile() -> Result<(), String> {
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let document = session.session_document(&SessionProfile::built_in());
        if document.pointer("/attempt_state").and_then(Value::as_str) != Some("completed") {
            return Err(format!("completed session state drifted: {document}"));
        }
        if document
            .pointer("/profile/project_config")
            .and_then(Value::as_str)
            != Some("built_in_defaults")
        {
            return Err(format!(
                "built-in profile must disclose its defaults posture: {document}"
            ));
        }
        if document.pointer("/profile/support").and_then(Value::as_str) != Some("built_in_defaults")
        {
            return Err(format!(
                "built-in profile lost its support fact: {document}"
            ));
        }
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "session lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        if !text.contains("no workspace ripr.toml was loaded") {
            return Err(format!(
                "a defaults session must disclose the missing config: {text}"
            ));
        }
        if document
            .pointer("/last_completed_snapshot/snapshot_id")
            .is_none()
        {
            return Err("session lost its last completed snapshot identity".to_string());
        }
        if document.pointer("/analysis_outcome/kind").is_none() {
            return Err("session lost its typed analysis outcome".to_string());
        }
        let profile = SessionProfile::built_in();
        if profile.languages.is_empty() {
            return Err("built-in profile must name at least one language".to_string());
        }
        Ok(())
    }

    /// #6825: the session profile resolves the workspace's own
    /// configuration, so a Python-enabled workspace discloses `loaded` with
    /// its config identity and the enabled language — never a rust-only
    /// built-in default.
    #[test]
    fn session_profile_resolves_the_workspace_configuration() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-mcp-profile-resolve-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;

        // No config: built-in defaults (no python markers in an empty root).
        let defaults = SessionProfile::resolve(Some(&root));
        if defaults.languages != vec!["rust".to_string()]
            || defaults.posture != SessionConfigPosture::BuiltInDefaults
        {
            return Err(format!(
                "a config-less empty root must keep built-in defaults: {defaults:?}"
            ));
        }
        let document =
            crate::mcp::workspace::WorkspaceSession::default().session_document(&defaults);
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "session lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        if !text.contains("no workspace ripr.toml was loaded") {
            return Err(format!("defaults posture must be disclosed: {text}"));
        }

        // A python-enabled workspace: loaded posture with the config
        // identity and the enabled language. Python-only (#4252): a build
        // without `lang-python` refuses the enabled language at load, so
        // the loaded posture is not observable there.
        #[cfg(feature = "lang-python")]
        {
            std::fs::write(
                root.join("ripr.toml"),
                "[languages]\nenabled = [\"python\"]\n",
            )
            .map_err(|error| error.to_string())?;
            let loaded = SessionProfile::resolve(Some(&root));
            match &loaded.posture {
                SessionConfigPosture::Loaded { identity }
                    if identity.starts_with("fnv1a64:") && loaded.languages == vec!["python"] => {}
                other => {
                    return Err(format!(
                        "a python-enabled workspace must project loaded with its language: {other:?}"
                    ));
                }
            }
            let document =
                crate::mcp::workspace::WorkspaceSession::default().session_document(&loaded);
            if document.pointer("/profile/config_identity").is_none() {
                return Err(format!(
                    "a loaded profile must publish its config identity: {document}"
                ));
            }
            let limitations = document
                .pointer("/limitations")
                .and_then(Value::as_array)
                .ok_or_else(|| "session lost its limitations".to_string())?;
            let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
            if text.contains("could not be loaded") || !text.contains("re-resolves") {
                return Err(format!(
                    "a loaded profile must carry only the startup-freshness disclosure: {text}"
                ));
            }
        }

        // A present but unparseable config: detected-not-loaded, refresh
        // fails closed with config_invalid.
        std::fs::write(root.join("ripr.toml"), "not valid toml =\n")
            .map_err(|error| error.to_string())?;
        let detected = SessionProfile::resolve(Some(&root));
        if detected.posture != SessionConfigPosture::DetectedNotLoaded
            || detected.languages != vec!["rust".to_string()]
        {
            return Err(format!(
                "an unparseable ripr.toml must project detected-not-loaded: {detected:?}"
            ));
        }
        let document =
            crate::mcp::workspace::WorkspaceSession::default().session_document(&detected);
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "session lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        if !text.contains("config_invalid") {
            return Err(format!(
                "detected-not-loaded must name the refresh failure: {text}"
            ));
        }

        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn failure_detail_is_bounded_and_documents_carry_schema() -> Result<(), String> {
        let long = "x".repeat(MAX_FAILURE_DETAIL_CHARS * 2);
        let failure = AttemptFailure::new(CODE_ANALYSIS_FAILED, long, "retry");
        if failure.detail.chars().count() > MAX_FAILURE_DETAIL_CHARS + 1 {
            return Err(format!(
                "failure detail was not bounded: {}",
                failure.detail.len()
            ));
        }
        let document = failure.document(REFRESH_SCHEMA_VERSION);
        if document.pointer("/schema_version").and_then(Value::as_str)
            != Some(REFRESH_SCHEMA_VERSION)
            || document.pointer("/failure/code").and_then(Value::as_str)
                != Some(CODE_ANALYSIS_FAILED)
        {
            return Err(format!("failure document lost its contract: {document}"));
        }
        Ok(())
    }

    #[test]
    fn refresh_limitations_distinguish_cancel_commit_from_teardown_abandon() -> Result<(), String> {
        // A cancel notification does not stop a running attempt: it still
        // commits as completed. Only transport teardown abandons an attempt
        // before commit (#5254 item 2).
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let document = refresh_document(&session);
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "refresh document lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        if !text.contains("still commits as a completed snapshot")
            || !text.contains("only transport teardown abandons an attempt before it commits")
        {
            return Err(format!("cancel/commit limitations drifted: {text}"));
        }
        if text.contains("is never committed as a completed snapshot") {
            return Err(format!("false never-committed claim remained: {text}"));
        }
        Ok(())
    }

    #[test]
    fn refresh_limitations_contain_no_internal_issue_references() -> Result<(), String> {
        use crate::mcp::agent_facing_text_tests::assert_agent_text_has_no_internal_issue_or_adr_references;
        let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let document = refresh_document(&session);
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "refresh document lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        assert_agent_text_has_no_internal_issue_or_adr_references(&text)
    }

    #[test]
    fn refresh_document_reports_failure_without_dropping_last_known_good() -> Result<(), String> {
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        let failure = AttemptFailure::new(CODE_ANALYSIS_FAILED, "producer hiccup", "retry");
        session.last_failure = Some(failure);
        let document = refresh_document(&session);
        if document.pointer("/attempt/state").and_then(Value::as_str) != Some("failed") {
            return Err(format!("failed attempt state drifted: {document}"));
        }
        if document
            .pointer("/attempt/failure/code")
            .and_then(Value::as_str)
            != Some(CODE_ANALYSIS_FAILED)
        {
            return Err("failed attempt lost its typed failure".to_string());
        }
        if document.pointer("/last_known_good/snapshot_id").is_none() {
            return Err("a failed refresh must not drop the last-known-good snapshot".to_string());
        }
        if document.pointer("/snapshot/snapshot_id").is_none() {
            return Err("the committed snapshot summary must survive a later failure".to_string());
        }
        Ok(())
    }

    /// #5995: the refresh analyzes only the committed default-branch diff.
    /// On a dirty tracked file it reports `no_scope` with zero findings
    /// while `ripr check --worktree` and an LSP session both report the
    /// finding — so the refresh result and the workspace status must carry
    /// the producer's unanalyzed-working-tree fact as a typed scope
    /// disclosure naming the `--worktree` route, and must stay silent on a
    /// clean tracked tree. Without it, `no_scope` reads as all-clear.
    #[test]
    fn dirty_tree_refresh_and_status_disclose_the_committed_diff_scope() -> Result<(), String> {
        let mut dirty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        // The issue's shape verbatim: `no_scope` with every count zero.
        dirty.analysis_outcome = Some(AnalysisOutcome::new(
            AnalysisOutcomeKind::NoScope,
            Default::default(),
            AnalysisOutcomeCounts::default(),
            Vec::new(),
        )?);
        dirty.unanalyzed_working_tree = true;
        let snapshot =
            Snapshot::from_output(&dirty, Some("root:sha256:test")).map_err(|f| f.detail)?;
        assert!(
            snapshot.scope.uncommitted_edits,
            "the producer fact must bind onto the snapshot"
        );
        let session = WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        };

        let refresh = refresh_document(&session);
        // The audit's silent-staleness case: an uncommitted edit the analysis
        // cannot see is a top-level `false`, with the worktree re-check named.
        if refresh["fresh_for_working_tree"] != json!(false)
            || refresh["verify"]["mcp"]["arguments"]["source"] != "worktree"
        {
            return Err(format!(
                "a dirty-tree committed refresh must say it is not fresh: {refresh}"
            ));
        }
        if refresh.pointer("/scope/analyzed").and_then(Value::as_str)
            != Some("committed default-branch diff")
        {
            return Err(format!(
                "refresh must disclose the analyzed scope: {refresh}"
            ));
        }
        if refresh
            .pointer("/scope/uncommitted_edits")
            .and_then(Value::as_str)
            != Some("outside this analysis")
        {
            return Err(format!(
                "refresh must disclose the excluded edits: {refresh}"
            ));
        }
        let note = refresh
            .pointer("/scope/note")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("scope disclosure must name the repair route: {refresh}"))?;
        if !note.contains("--worktree") {
            return Err(format!(
                "scope note must name `ripr check --worktree`: {note}"
            ));
        }

        let status = session.session_document(&SessionProfile::built_in());
        if status.pointer("/scope/analyzed").and_then(Value::as_str)
            != Some("committed default-branch diff")
        {
            return Err(format!("status must disclose the analyzed scope: {status}"));
        }
        if !status
            .pointer("/scope/note")
            .and_then(Value::as_str)
            .is_some_and(|note| note.contains("--worktree"))
        {
            return Err(format!(
                "status scope note must name the worktree route: {status}"
            ));
        }

        // A clean tracked tree carries no exclusion to disclose.
        let clean = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        if !refresh_document(&clean)["scope"].is_null() {
            return Err("a clean tree must not invent a scope exclusion".to_string());
        }
        if !clean.session_document(&SessionProfile::built_in())["scope"].is_null() {
            return Err("a clean tree must not invent a scope exclusion".to_string());
        }

        // #5995 review: an untracked-only tree must not receive the bare
        // `--worktree` remedy — untracked files are invisible to it (#5258).
        // The disclosure names staging or an explicit diff instead.
        let mut untracked_only = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        untracked_only.analysis_outcome = dirty.analysis_outcome.clone();
        untracked_only.unanalyzed_working_tree = true;
        untracked_only.untracked_working_tree_source_paths =
            vec!["src/new.rs".to_string(), "src/other_new.rs".to_string()];
        let untracked_snapshot = Snapshot::from_output(&untracked_only, Some("root:sha256:test"))
            .map_err(|f| f.detail)?;
        let untracked_session = WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(untracked_snapshot)),
            last_failure: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
        };
        let untracked_refresh = refresh_document(&untracked_session);
        let note = untracked_refresh
            .pointer("/scope/note")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("untracked disclosure must carry a note: {untracked_refresh}")
            })?;
        if !note.contains("staged and unstaged tracked edits only") {
            return Err(format!(
                "an untracked tree must bound the worktree remedy: {note}"
            ));
        }
        if !note.contains("stage them") {
            return Err(format!(
                "an untracked tree must name the staging remedy: {note}"
            ));
        }
        let files = untracked_refresh
            .pointer("/scope/untracked_edits/files")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("untracked disclosure must name the files: {untracked_refresh}")
            })?;
        if files.len() != 2 {
            return Err(format!(
                "the disclosure must name both untracked files: {files:?}"
            ));
        }
        if untracked_refresh
            .pointer("/scope/untracked_edits/total")
            .and_then(Value::as_u64)
            != Some(2)
        {
            return Err(format!(
                "untracked disclosure must carry the total: {untracked_refresh}"
            ));
        }

        Ok(())
    }

    /// #5995 review: the scope facts change what the served documents
    /// disclose, so two otherwise identical snapshots with different
    /// exclusions must not share a snapshot identity.
    #[test]
    fn snapshot_identity_distinguishes_excluded_edit_facts() -> Result<(), String> {
        let no_scope_outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::NoScope,
            Default::default(),
            AnalysisOutcomeCounts::default(),
            Vec::new(),
        )?;
        let mut clean = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        clean.analysis_outcome = Some(no_scope_outcome.clone());
        let mut dirty = clean.clone();
        dirty.unanalyzed_working_tree = true;
        let clean_snapshot =
            Snapshot::from_output(&clean, Some("root:sha256:test")).map_err(|f| f.detail)?;
        let dirty_snapshot =
            Snapshot::from_output(&dirty, Some("root:sha256:test")).map_err(|f| f.detail)?;
        if clean_snapshot.snapshot_id == dirty_snapshot.snapshot_id {
            return Err(
                "two snapshots differing only in the excluded-edit facts must not share an id"
                    .to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn portable_snapshot_identity_ignores_the_concrete_root() -> Result<(), String> {
        let first = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        let second = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        let one = Snapshot::from_output(&first, Some("root:sha256:one")).map_err(|f| f.detail)?;
        let two = Snapshot::from_output(&second, Some("root:sha256:two")).map_err(|f| f.detail)?;
        if one.snapshot_id != two.snapshot_id {
            return Err(
                "equivalent roots must preserve one portable snapshot identity".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn related_test_totals_change_snapshot_identity_without_changing_rows() -> Result<(), String> {
        let mut before = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        let mut finding = gaps::test_finding()?;
        finding.related_tests = vec![finding.related_tests[0].clone(); 8];
        finding.related_tests_matched_total = Some(12);
        before.findings.push(finding);
        let mut after = before.clone();
        after.findings[0].related_tests_matched_total = Some(13);
        let twelve =
            Snapshot::from_output(&before, Some("root:sha256:test")).map_err(|f| f.detail)?;
        let thirteen =
            Snapshot::from_output(&after, Some("root:sha256:test")).map_err(|f| f.detail)?;
        assert_eq!(twelve.items.len(), 1);
        assert_eq!(thirteen.items.len(), 1);
        assert_eq!(
            twelve.items[0].evidence_core["related_tests"],
            thirteen.items[0].evidence_core["related_tests"]
        );
        assert_eq!(
            twelve.items[0].evidence_bytes,
            thirteen.items[0].evidence_bytes
        );
        assert_ne!(
            twelve.items[0].evidence_sha256,
            thirteen.items[0].evidence_sha256
        );
        assert_ne!(twelve.snapshot_id, thirteen.snapshot_id);
        Ok(())
    }

    /// #7357: identical producer output captured under the committed and the
    /// saved-worktree source must never share a snapshot identity, the
    /// committed identity stays the unchanged pre-source payload, and a
    /// worktree snapshot discloses its limits and refuses repair readiness.
    #[test]
    fn worktree_source_tags_identity_and_withholds_repair_claims() -> Result<(), String> {
        let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        equal.findings.push(gaps::test_finding()?);
        let committed = Snapshot::from_output(&equal, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let admission = super::super::repair_admission::SeamAdmission::withheld(
            &equal.findings,
            super::super::repair_admission::SEAM_WORKTREE_SOURCE,
            &worktree_card_withheld_detail("test: agreement not evaluated"),
        );
        let worktree = Snapshot::from_output_admitted(
            &equal,
            Some("root:sha256:test"),
            &admission,
            RefreshSource::Worktree,
        )
        .map_err(|failure| failure.detail)?;
        assert_eq!(worktree.source, RefreshSource::Worktree);
        assert_eq!(committed.source, RefreshSource::Committed);
        assert_eq!(committed.items.len(), worktree.items.len());
        assert_ne!(
            committed.snapshot_id, worktree.snapshot_id,
            "equal findings under different sources must not share an identity"
        );
        // The committed payload carries no source key, so existing committed
        // identities do not move.
        let outcome_digest = committed.outcome.semantic_digest()?;
        let expected = json!({
            "outcome_digest": outcome_digest,
            "items": committed.items.iter().map(|item| item.canonical_id.as_str()).collect::<Vec<_>>(),
            "evidence": committed.items.iter().map(|item| item.evidence_sha256.as_str()).collect::<Vec<_>>(),
            "scope": committed.scope.identity_key(),
        });
        let bytes = serde_json::to_vec(&expected).map_err(|error| error.to_string())?;
        assert_eq!(
            committed.snapshot_id,
            format!("snapshot:sha256:{}", sha256_hex(&bytes))
        );
        let scope = scope_disclosure(&worktree).ok_or("a worktree snapshot always discloses")?;
        assert_eq!(scope["consumed_source_commitment"], "not_established");
        assert_eq!(scope["repair_cards"], "withheld");
        assert_eq!(scope["uncommitted_edits"], "saved tracked edits included");
        assert!(
            scope["analyzed"]
                .as_str()
                .is_some_and(|analyzed| analyzed.starts_with("saved tracked-worktree diff"))
        );
        assert!(scope_disclosure(&committed).is_none());
        assert!(
            worktree
                .items
                .iter()
                .all(|item| !item.repair_readiness.ready
                    && item.repair_readiness.ineligibility.is_some()),
            "no worktree item is repair ready"
        );
        assert!(worktree.card_producers.is_none());
        Ok(())
    }

    fn refusal_inputs(
        language: crate::domain::LanguageId,
        producer_head: Option<&str>,
        findings_digest: &[u8],
        inventory_digest: &[u8],
    ) -> Result<
        (
            crate::app::CheckOutput,
            crate::analysis::consumed_source::ConsumedRustSources,
            super::super::repair_card::SeamInventory,
        ),
        String,
    > {
        let mut out = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        let mut finding = crate::mcp::gaps::test_finding()?;
        finding.language = Some(language);
        out.findings = vec![finding];
        out.analyzed_revisions = producer_head.map(|head| crate::analysis::AnalyzedRevisions {
            head_commit: Some(head.to_string()),
            ..Default::default()
        });
        let mut findings = crate::analysis::consumed_source::ConsumedRustSources::default();
        findings.record(Path::new("src/lib.rs"), Some(findings_digest));
        let mut inventory_sources =
            crate::analysis::consumed_source::ConsumedRustSources::default();
        inventory_sources.record(Path::new("src/lib.rs"), Some(inventory_digest));
        let inventory = super::super::repair_card::SeamInventory {
            repository_head: "head-a".to_string(),
            candidate_seams: Vec::new(),
            completeness: Default::default(),
            config: crate::config::RiprConfig::default(),
            consumed_sources: inventory_sources,
        };
        Ok((out, findings, inventory))
    }

    /// #7357: the committed custody decision itself, with the agreement Ok so
    /// the dirty-Rust rule is the only thing that can withhold.
    #[test]
    fn committed_refusal_dirty_rust_rule_is_isolated_from_the_agreement() -> Result<(), String> {
        use crate::domain::LanguageId::{Python, Rust};
        let reason = |language, head, dirty: Result<Vec<String>, String>| {
            let (out, findings, inventory) = refusal_inputs(language, head, b"a", b"a")?;
            Ok::<_, String>(committed_over_uncommitted_refusal(
                &out,
                &findings,
                &inventory,
                || dirty,
            ))
        };
        // Agreement Ok, a dirty Rust path: withheld by the dirty rule's own text.
        let dirty = reason(Rust, Some("head-a"), Ok(vec!["src/h.rs".to_string()]))?
            .ok_or("a dirty Rust path must withhold")?;
        if !dirty.contains("uncommitted Rust source or test files") || !dirty.contains("src/h.rs") {
            return Err(format!("unexpected dirty reason: {dirty}"));
        }
        // An unestablishable list fails closed.
        let failed = reason(Rust, Some("head-a"), Err("git failed".to_string()))?
            .ok_or("an unestablishable dirty list must withhold")?;
        if !failed.contains("could not be established")
            || committed_withheld_remedy(&failed).contains("Commit the uncommitted")
        {
            return Err(format!("unexpected probe-failure reason: {failed}"));
        }
        // Rust findings and no dirty path: no withholding.
        if reason(Rust, Some("head-a"), Ok(Vec::new()))?.is_some() {
            return Err("a clean Rust checkout must not withhold".to_string());
        }
        // An unobserved producer head is not compared.
        if reason(Rust, None, Ok(Vec::new()))?.is_some() {
            return Err("an unobserved head is not a mismatch".to_string());
        }
        // A producer head that differs from the inventory's withholds.
        let moved =
            reason(Rust, Some("head-b"), Ok(Vec::new()))?.ok_or("a moved head must withhold")?;
        if moved != COMMITTED_HEAD_MOVED_REASON
            || committed_withheld_remedy(&moved).contains("Commit the uncommitted")
        {
            return Err(format!("the head remedy must be a plain refresh: {moved}"));
        }
        // Non-Rust findings never consult the dirty list.
        let (out, findings, inventory) = refusal_inputs(Python, Some("head-a"), b"a", b"a")?;
        let consulted = std::cell::Cell::new(false);
        let python = committed_over_uncommitted_refusal(&out, &findings, &inventory, || {
            consulted.set(true);
            Ok(vec!["src/h.rs".to_string()])
        });
        if python.is_some() || consulted.get() {
            return Err("non-Rust findings must not consult the dirty-Rust list".to_string());
        }
        // No findings never consult it either.
        let (mut out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
        out.findings.clear();
        let none = committed_over_uncommitted_refusal(&out, &findings, &inventory, || {
            consulted.set(true);
            Ok(vec!["src/h.rs".to_string()])
        });
        if none.is_some() || consulted.get() {
            return Err("no findings must not consult the dirty-Rust list".to_string());
        }
        // The agreement still names a moved consumed path first.
        let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"b")?;
        let moved_path =
            committed_over_uncommitted_refusal(&out, &findings, &inventory, || Ok(Vec::new()))
                .ok_or("a moved consumed path must withhold")?;
        if !moved_path.contains("src/lib.rs") || !moved_path.contains("changed between") {
            return Err(format!("the owner must name the moved path: {moved_path}"));
        }
        Ok(())
    }

    /// #7357: an established consumed-source commitment is load-bearing
    /// snapshot identity; absent, the payload is the unchanged worktree one.
    #[test]
    fn established_custody_commitment_is_load_bearing_snapshot_identity() -> Result<(), String> {
        let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        equal.findings.push(gaps::test_finding()?);
        let snapshot = Snapshot::from_output(&equal, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let id = |commitment: Option<&str>| {
            snapshot_identity(
                &snapshot.outcome,
                &snapshot.items,
                &snapshot.withheld,
                &snapshot.scope,
                RefreshSource::Worktree,
                commitment,
            )
        };
        let none = id(None)?;
        let one = id(Some("sha256:one"))?;
        let two = id(Some("sha256:two"))?;
        assert_ne!(none, one, "an established commitment must move identity");
        assert_ne!(one, two, "different commitments must not share identity");
        assert_eq!(one, id(Some("sha256:one"))?, "identity is deterministic");
        Ok(())
    }

    #[test]
    fn portable_snapshot_identity_survives_distinct_absolute_checkouts() -> Result<(), String> {
        // #5254 item 6: the same finding content committed from two checkouts
        // at different absolute roots must share one snapshot identity, since
        // every served file renders root-relative. Absolute host paths in
        // evidence would fork the identity per checkout. Host-native roots
        // (no filesystem touch) so the pin holds on every host.
        let one_root = std::env::temp_dir().join("ripr-portable-one");
        let two_root = std::env::temp_dir().join("ripr-portable-two");
        let mut first = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        first.root = one_root.clone();
        let mut first_finding = gaps::test_finding()?;
        first_finding.probe.location.file = one_root.join("src/lib.rs");
        first_finding.related_tests[0].file = one_root.join("tests/checkout.rs");
        first.findings.push(first_finding);

        let mut second = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        second.root = two_root.clone();
        let mut second_finding = gaps::test_finding()?;
        second_finding.probe.location.file = two_root.join("src/lib.rs");
        second_finding.related_tests[0].file = two_root.join("tests/checkout.rs");
        second.findings.push(second_finding);

        let one = Snapshot::from_output(&first, Some("root:sha256:test")).map_err(|f| f.detail)?;
        let two = Snapshot::from_output(&second, Some("root:sha256:test")).map_err(|f| f.detail)?;
        if one.snapshot_id != two.snapshot_id {
            return Err(format!(
                "distinct checkouts must share one portable snapshot identity: {} vs {}",
                one.snapshot_id, two.snapshot_id
            ));
        }
        Ok(())
    }

    #[test]
    fn snapshot_identity_binds_same_length_evidence_with_the_original_digest() -> Result<(), String>
    {
        let mut before = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        let mut finding = gaps::test_finding()?;
        finding.recommended_next_step = Some("assert boundary a".to_string());
        before.findings.push(finding);
        let before_snapshot =
            Snapshot::from_output(&before, Some("root:sha256:test")).map_err(|f| f.detail)?;

        let mut after = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
        let mut finding = gaps::test_finding()?;
        finding.recommended_next_step = Some("assert boundary b".to_string());
        after.findings.push(finding);
        let after_snapshot =
            Snapshot::from_output(&after, Some("root:sha256:test")).map_err(|f| f.detail)?;

        let before_id = before_snapshot.snapshot_id.clone();
        let after_id = after_snapshot.snapshot_id.clone();
        let mut lengths = Vec::new();
        for snapshot in [before_snapshot, after_snapshot] {
            assert_eq!(
                snapshot.items.len(),
                1,
                "the snapshot must contain evidence"
            );
            let mut original_items = snapshot
                .findings
                .iter()
                // Same root the `output()` shell commits with, so the
                // re-projection reproduces the committed bytes exactly.
                .map(|finding| GapItem::from_finding(finding, Path::new(".")))
                .collect::<Result<Vec<_>, _>>()?;
            for item in &mut original_items {
                let bytes = serde_json::to_vec(&item.evidence_core).map_err(|e| e.to_string())?;
                item.evidence_bytes = bytes.len();
                item.evidence_sha256 = sha256_hex(&bytes);
                lengths.push(bytes.len());
            }
            let original_id = snapshot_identity(
                &snapshot.outcome,
                &original_items,
                &snapshot.withheld,
                &snapshot.scope,
                RefreshSource::Committed,
                None,
            )?;
            assert_eq!(snapshot.snapshot_id, original_id.as_str());

            let session = WorkspaceSession {
                in_flight: false,
                last_good: Some(Arc::new(snapshot)),
                last_failure: None,
                workspace_failure: None,
                repairs: std::collections::BTreeMap::new(),
                superseded_attempts: std::collections::BTreeMap::new(),
                desired_base: None,
                desired_source: RefreshSource::Committed,
                desired_source_defaulted: false,
                superseded_order: std::collections::VecDeque::new(),
            };
            let item = original_items
                .first()
                .ok_or_else(|| "the original item oracle must not be empty".to_string())?;
            let document = session
                .get_gap(&item.canonical_id, Some(original_id.as_str()))
                .map_err(|f| f.detail)?;
            assert_eq!(document, item.document(original_id.as_str()));
        }
        assert_eq!(lengths.len(), 2);
        assert_eq!(
            lengths[0], lengths[1],
            "the changed evidence has equal length"
        );
        assert_ne!(before_id, after_id);
        Ok(())
    }

    #[test]
    fn reserved_failure_vocabulary_stays_named() -> Result<(), String> {
        for code in RESERVED_FAILURE_CODES {
            if code.is_empty() || code.contains(' ') {
                return Err(format!("reserved code is not a wire token: {code}"));
            }
        }
        Ok(())
    }

    /// #9190: an explicit-base committed refresh names the analyzed base in
    /// `scope` even when the worktree is clean.
    #[test]
    fn explicit_base_scope_disclosure_on_clean_committed_snapshot() -> Result<(), String> {
        let mut snapshot = Snapshot::from_output(
            &output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?,
            Some("root:sha256:test"),
        )
        .map_err(|failure| failure.detail)?;
        assert!(scope_disclosure(&snapshot).is_none());
        snapshot.base = Some("trunk".to_string());
        let disclosure = scope_disclosure(&snapshot).ok_or("explicit base must disclose")?;
        assert_eq!(disclosure.get("analyzed_base"), Some(&json!("trunk")));
        assert_eq!(
            disclosure.get("uncommitted_edits"),
            Some(&json!("outside this analysis"))
        );
        Ok(())
    }

    /// #7467 review: gitignored exclusions ride the snapshot identity and
    /// are disclosed even when no tracked or untracked edit exists.
    #[test]
    fn ignored_only_exclusions_change_identity_and_are_disclosed() -> Result<(), String> {
        let snap = |paths: &[&str]| -> Result<Snapshot, String> {
            let mut out = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
            out.ignored_working_tree_source_paths = paths.iter().map(|p| p.to_string()).collect();
            Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)
        };
        let a = snap(&["src/gen_a.rs"])?;
        let b = snap(&["src/gen_b.rs"])?;
        let a2 = snap(&["src/gen_a.rs"])?;
        let none = snap(&[])?;
        assert_ne!(a.snapshot_id, b.snapshot_id, "different ignored sets");
        assert_eq!(
            a.snapshot_id, a2.snapshot_id,
            "identical sets keep identity"
        );
        assert_ne!(a.snapshot_id, none.snapshot_id);
        assert!(scope_disclosure(&none).is_none());
        let disclosure = scope_disclosure(&a).ok_or("ignored-only must disclose")?;
        let text = disclosure.to_string();
        assert!(text.contains("src/gen_a.rs"), "{text}");
        assert!(text.contains("not analyzed"), "{text}");
        assert!(text.contains("git add -f"), "{text}");
        // Dirty + untracked + ignored keeps both exclusions disclosed.
        let mut out = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        out.unanalyzed_working_tree = true;
        out.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
        out.ignored_working_tree_source_paths = vec!["src/gen_a.rs".to_string()];
        let both = Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)?;
        let both = scope_disclosure(&both).ok_or("dirty must disclose")?;
        assert!(both.pointer("/untracked_edits/files").is_some(), "{both}");
        assert_eq!(
            both.pointer("/ignored_edits/total"),
            Some(&json!(1)),
            "{both}"
        );
        out.untracked_working_tree_source_paths.clear();
        let dirty = Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)?;
        let dirty = scope_disclosure(&dirty).ok_or("dirty must disclose")?;
        assert_eq!(
            dirty.pointer("/ignored_edits/total"),
            Some(&json!(1)),
            "{dirty}"
        );
        Ok(())
    }

    /// #11213: an empty committed snapshot says why and what to pass; a
    /// populated or complete-clean one invents no hint.
    #[test]
    fn refresh_document_explains_an_empty_scope() -> Result<(), String> {
        for kind in [
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeKind::NoChangedLines,
            AnalysisOutcomeKind::NoBehavioralCandidates,
        ] {
            let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
                AnalysisOutcomeCounts {
                    changed_file_count: 1,
                    changed_line_count: 2,
                    ..Default::default()
                }
            } else {
                AnalysisOutcomeCounts::default()
            };
            let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
            empty.analysis_outcome = Some(AnalysisOutcome::new(
                kind,
                Default::default(),
                counts,
                Vec::new(),
            )?);
            let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
                .map_err(|failure| failure.detail)?;
            let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
            session.last_good = Some(Arc::new(snapshot));
            let document = refresh_document(&session);
            let hint = document
                .get("empty_scope_hint")
                .ok_or_else(|| format!("{kind:?} must carry a hint: {document}"))?;
            let text = hint.to_string();
            if !text.contains("default base")
                || !text.contains("\\\"base\\\"")
                || !text.contains("worktree")
            {
                return Err(format!("hint must name why, base and source: {text}"));
            }
            // #13096: the primary snapshot fields disclose the empty scope.
            if document["snapshot"]["analysis_status"] != json!("not_analyzed")
                || document["snapshot"]["clean"] != json!(false)
            {
                return Err(format!(
                    "{kind:?} snapshot must say not_analyzed and not clean: {document}"
                ));
            }
            let default_why = document["empty_scope_hint"]["why"].to_string();
            if (kind == AnalysisOutcomeKind::NoBehavioralCandidates)
                == default_why.contains("the diff is empty")
            {
                return Err(format!("why must match the outcome kind: {default_why}"));
            }
            // #13096: the last-commit retry is named only for the kinds whose
            // default base resolved to the analyzed commit.
            let last_commit = document["empty_scope_hint"].get("pass_base_last_commit");
            let expected = (kind != AnalysisOutcomeKind::NoBehavioralCandidates)
                .then(|| json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_LAST_COMMIT_RETRY_ROUTE));
            if last_commit != expected.as_ref()
                || last_commit.is_some_and(|route| !route.to_string().contains("HEAD~1"))
            {
                return Err(format!("{kind:?} last-commit retry mismatch: {document}"));
            }
            // #13273: a later request names a newer base and fails; the
            // retained snapshot still analyzed the default base, so its hint
            // must keep saying so. This is the removal control: deriving the
            // sentence from `session.desired_base` again names `origin/main`
            // here and fails this assertion.
            session.desired_base = Some("origin/main".to_string());
            session.last_failure = Some(AttemptFailure::new(
                CODE_CONFIG_INVALID,
                "the workspace configuration could not be loaded: malformed ripr.toml",
                "fix ripr.toml and retry ripr_refresh",
            ));
            let retained = refresh_document(&session);
            let retained_why = retained["empty_scope_hint"]["why"].to_string();
            if retained_why.contains("origin/main") || !retained_why.contains("default base") {
                return Err(format!(
                    "retained default-base snapshot inherited the failed request's base: {retained_why}"
                ));
            }
            // The failed request stays honest about what IT asked for and why
            // it failed; only the retained snapshot's explanation is
            // snapshot-first.
            if retained.get("requested_base") != Some(&json!("origin/main")) {
                return Err(format!(
                    "the failed request's requested_base must stay named: {retained}"
                ));
            }
            if retained.pointer("/attempt/state") != Some(&json!("failed"))
                || retained.pointer("/attempt/failure/code") != Some(&json!(CODE_CONFIG_INVALID))
            {
                return Err(format!(
                    "the typed attempt failure must survive untouched: {retained}"
                ));
            }
            // #13196: the post-edit re-check follows the retained snapshot's
            // base, never a later request's.
            // Retained default-base snapshot (`base: None`) keeps the base-less
            // route even though a later (failed) request named a base.
            let retained_none = retained["verify"]["mcp"]["arguments"].clone();
            if retained_none != json!({ "source": "worktree" }) {
                return Err(format!(
                    "retained default-base snapshot inherited the request base: {retained_none}"
                ));
            }
            // Retained explicit-base snapshot keeps its own base in every
            // snapshot-derived surface: the hint's cause sentence and the
            // verify route, never the later request's.
            let snapshot = session
                .last_good
                .as_mut()
                .and_then(Arc::get_mut)
                .ok_or("snapshot should be uniquely owned in the test")?;
            snapshot.base = Some("snapshot-base".to_string());
            let named = refresh_document(&session);
            let named_why = named["empty_scope_hint"]["why"].to_string();
            if !named_why.contains("snapshot-base") || named_why.contains("origin/main") {
                return Err(format!(
                    "retained explicit-base snapshot must explain its own base: {named_why}"
                ));
            }
            // A snapshot analyzed against an explicit base never offers the
            // default-base last-commit retry.
            if named["empty_scope_hint"]
                .get("pass_base_last_commit")
                .is_some()
            {
                return Err(format!("explicit-base hint offered HEAD~1: {named}"));
            }
            let retained_some = named["verify"]["mcp"]["arguments"].clone();
            if retained_some != json!({ "source": "worktree", "base": "snapshot-base" }) {
                return Err(format!(
                    "retained snapshot base was replaced: {retained_some}"
                ));
            }
            // No last-good snapshot: no hint at all, even with a desired base
            // pending; only the verify route falls back to the request's base.
            let snapshot_slot = session.last_good.take();
            let no_snapshot_doc = refresh_document(&session);
            if no_snapshot_doc.get("empty_scope_hint").is_some() {
                return Err(format!(
                    "no last-good snapshot must yield no hint: {no_snapshot_doc}"
                ));
            }
            let no_snapshot = no_snapshot_doc["verify"]["mcp"]["arguments"].clone();
            if no_snapshot != json!({ "source": "worktree", "base": "origin/main" }) {
                return Err(format!(
                    "no-snapshot fallback lost the request base: {no_snapshot}"
                ));
            }
            session.last_good = snapshot_slot;
            session.last_failure = None;
            if let Some(snapshot) = session.last_good.as_mut().and_then(Arc::get_mut) {
                snapshot.base = None;
            }
        }
        for (kind, findings) in [
            (AnalysisOutcomeKind::CompleteNoFindings, 0),
            (AnalysisOutcomeKind::CompleteWithFindings, 1),
        ] {
            let document = refresh_document(&session_with(kind, findings)?);
            if document["snapshot"].get("analysis_status").is_some() {
                return Err(format!(
                    "{kind:?} must not carry analysis_status: {document}"
                ));
            }
            if document.get("empty_scope_hint").is_some() {
                return Err(format!("{kind:?} must not carry a hint: {document}"));
            }
        }
        // #13096 worktree leg: a worktree-source empty-scope snapshot gets
        // the same source-neutral primary fields, but never the
        // committed-specific hint (its base/source retry wording describes
        // a committed capture).
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            AnalysisOutcomeKind::NoScope,
            Default::default(),
            Default::default(),
            Vec::new(),
        )?);
        let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        worktree.source = RefreshSource::Worktree;
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(worktree));
        let document = refresh_document(&session);
        if document["snapshot"]["analysis_status"] != json!("not_analyzed")
            || document["snapshot"]["clean"] != json!(false)
        {
            return Err(format!(
                "worktree empty-scope snapshot must say not_analyzed and not clean: {document}"
            ));
        }
        if document.get("empty_scope_hint").is_some() {
            return Err(format!(
                "worktree snapshot must not carry the committed hint: {document}"
            ));
        }
        Ok(())
    }

    /// #13096 worktree leg: a worktree snapshot whose saved diff changed
    /// files but held no behavior candidate names the base retry. Controls:
    /// the same snapshot from a committed source, the other empty-scope
    /// kinds, and a snapshot with findings carry no such hint.
    #[test]
    fn worktree_tests_only_snapshot_names_the_base_retry() -> Result<(), String> {
        let snapshot_for = |kind: AnalysisOutcomeKind,
                            changed_files: u64,
                            source: RefreshSource,
                            base: Option<&str>|
         -> Result<WorkspaceSession, String> {
            let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
            empty.analysis_outcome = Some(AnalysisOutcome::new(
                kind,
                Default::default(),
                AnalysisOutcomeCounts {
                    changed_file_count: changed_files,
                    changed_line_count: changed_files * 2,
                    ..Default::default()
                },
                Vec::new(),
            )?);
            let mut snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
                .map_err(|failure| failure.detail)?;
            snapshot.source = source;
            snapshot.base = base.map(str::to_string);
            let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
            session.last_good = Some(Arc::new(snapshot));
            Ok(session)
        };
        let tests_only = refresh_document(&snapshot_for(
            AnalysisOutcomeKind::NoBehavioralCandidates,
            1,
            RefreshSource::Worktree,
            None,
        )?);
        assert_eq!(
            tests_only["worktree_base_hint"]["pass_base"],
            json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_WORKTREE_BASE_RETRY_ROUTE),
            "{tests_only}"
        );
        let why = tests_only["worktree_base_hint"]["why"].to_string();
        assert!(
            why.contains("changed lines but none holds a behavior candidate"),
            "{why}"
        );
        assert!(tests_only.get("empty_scope_hint").is_none(), "{tests_only}");
        let named = refresh_document(&snapshot_for(
            AnalysisOutcomeKind::NoBehavioralCandidates,
            1,
            RefreshSource::Worktree,
            Some("main"),
        )?);
        assert!(
            named["worktree_base_hint"]["why"]
                .to_string()
                .contains("the saved diff against requested base `main`"),
            "{named}"
        );
        for (kind, changed_files, source) in [
            (
                AnalysisOutcomeKind::NoBehavioralCandidates,
                1,
                RefreshSource::Committed,
            ),
            (AnalysisOutcomeKind::NoScope, 0, RefreshSource::Worktree),
            (
                AnalysisOutcomeKind::NoChangedLines,
                0,
                RefreshSource::Worktree,
            ),
        ] {
            let document = refresh_document(&snapshot_for(kind, changed_files, source, None)?);
            assert!(
                document.get("worktree_base_hint").is_none(),
                "{kind:?} {changed_files} {source:?}: {document}"
            );
        }
        let mut with_findings = session_with(AnalysisOutcomeKind::CompleteWithFindings, 1)?;
        if let Some(snapshot) = with_findings.last_good.as_mut().and_then(Arc::get_mut) {
            snapshot.source = RefreshSource::Worktree;
        }
        assert!(
            refresh_document(&with_findings)
                .get("worktree_base_hint")
                .is_none()
        );
        Ok(())
    }

    /// #13096: the `ripr_workspace_status` session block must not present a
    /// zero-item empty-scope snapshot as a bare `finding_count: 0`.
    #[test]
    fn session_last_completed_snapshot_says_not_analyzed_for_an_empty_scope() -> Result<(), String>
    {
        for kind in [
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeKind::NoChangedLines,
            AnalysisOutcomeKind::NoBehavioralCandidates,
        ] {
            let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
                AnalysisOutcomeCounts {
                    changed_file_count: 1,
                    changed_line_count: 2,
                    ..Default::default()
                }
            } else {
                AnalysisOutcomeCounts::default()
            };
            let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
            empty.analysis_outcome = Some(AnalysisOutcome::new(
                kind,
                Default::default(),
                counts,
                Vec::new(),
            )?);
            let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
                .map_err(|failure| failure.detail)?;
            let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
            session.last_good = Some(Arc::new(snapshot));
            // Fixture construction: the retained snapshot is the zero-item
            // committed empty-scope kind under test.
            let retained = session.last_good.as_ref().ok_or("snapshot retained")?;
            if retained.outcome.kind != kind || !retained.items.is_empty() {
                return Err(format!("fixture must be an empty {kind:?} snapshot"));
            }
            let document = session.session_document(&SessionProfile::built_in());
            let completed = &document["last_completed_snapshot"];
            if completed["analysis_status"] != json!("not_analyzed")
                || completed["clean"] != json!(false)
                || completed["finding_count"] != json!(0)
            {
                return Err(format!(
                    "{kind:?} status must say not_analyzed: {completed}"
                ));
            }
        }
        // Complete-clean zero findings is a real analysis: no disclosure.
        let clean = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?
            .session_document(&SessionProfile::built_in());
        let completed = &clean["last_completed_snapshot"];
        if completed["outcome_kind"] != json!("complete_no_findings")
            || completed.get("analysis_status").is_some()
            || completed.get("clean").is_some()
        {
            return Err(format!("complete-clean must stay undisclosed: {completed}"));
        }
        // #13096 worktree leg: the same empty scope captured from the
        // worktree is disclosed in the status block too.
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            AnalysisOutcomeKind::NoScope,
            Default::default(),
            Default::default(),
            Vec::new(),
        )?);
        let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        worktree.source = RefreshSource::Worktree;
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(worktree));
        let document = session.session_document(&SessionProfile::built_in());
        let completed = &document["last_completed_snapshot"];
        if completed["analysis_status"] != json!("not_analyzed")
            || completed["clean"] != json!(false)
            || completed["finding_count"] != json!(0)
        {
            return Err(format!(
                "worktree empty-scope status must say not_analyzed: {completed}"
            ));
        }
        Ok(())
    }

    #[test]
    fn failure_detail_bound_is_exact_character_counted_and_marks_truncation() {
        let exact = "x".repeat(MAX_FAILURE_DETAIL_CHARS);
        assert_eq!(bounded_detail(exact.clone()), exact);
        let over = "x".repeat(MAX_FAILURE_DETAIL_CHARS + 1);
        let truncated = bounded_detail(over);
        assert_eq!(
            truncated,
            format!("{}…", "x".repeat(MAX_FAILURE_DETAIL_CHARS))
        );
        // The bound counts characters, not bytes: a multibyte detail at the
        // character limit is whole, and one more character truncates cleanly.
        let wide = "é".repeat(MAX_FAILURE_DETAIL_CHARS);
        assert_eq!(bounded_detail(wide.clone()), wide);
        let wide_over = bounded_detail("é".repeat(MAX_FAILURE_DETAIL_CHARS + 1));
        assert_eq!(wide_over.chars().count(), MAX_FAILURE_DETAIL_CHARS + 1);
        assert!(wide_over.ends_with('…'));
        assert!(wide_over.starts_with(&wide));
    }

    #[test]
    fn failure_recovery_bound_is_exact_byte_counted_and_never_truncated() {
        let exact = "r".repeat(MAX_FAILURE_RECOVERY_BYTES);
        assert_eq!(bounded_recovery(exact.clone()), exact);
        assert_eq!(
            bounded_recovery("r".repeat(MAX_FAILURE_RECOVERY_BYTES + 1)),
            RECOVERY_TOO_LONG
        );
        // Bytes, not characters: 2049 two-byte characters are 4098 bytes.
        assert_eq!(
            bounded_recovery("é".repeat(MAX_FAILURE_RECOVERY_BYTES / 2 + 1)),
            RECOVERY_TOO_LONG
        );
        let kept = "é".repeat(MAX_FAILURE_RECOVERY_BYTES / 2);
        assert_eq!(bounded_recovery(kept.clone()), kept);
        // The constructor applies both bounds and the value block carries the
        // typed code, the bounded text and the (default empty) data object.
        let failure = AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            "d".repeat(MAX_FAILURE_DETAIL_CHARS + 1),
            "r".repeat(MAX_FAILURE_RECOVERY_BYTES + 1),
        );
        let value = failure.value();
        assert_eq!(value["code"], CODE_ANALYSIS_FAILED);
        assert_eq!(value["recovery"], RECOVERY_TOO_LONG);
        assert_eq!(value["data"], json!({}));
        assert!(
            value["detail"]
                .as_str()
                .is_some_and(|detail| detail.ends_with('…'))
        );
        let with_data = failure.with_data(json!({"current_snapshot_id": "snapshot:x"}));
        assert_eq!(
            with_data.value()["data"]["current_snapshot_id"],
            "snapshot:x"
        );
    }

    #[test]
    fn available_root_serves_the_resolved_root_and_names_a_restart_otherwise() -> Result<(), String>
    {
        let root = PathBuf::from("resolved-root");
        assert_eq!(available_root(Some(&root)), Ok(root.as_path()));
        let Err(failure) = available_root(None) else {
            return Err("an unresolved root must not yield a path".to_string());
        };
        assert_eq!(failure.code, CODE_WORKSPACE_UNAVAILABLE);
        assert!(
            failure
                .recovery
                .contains("restart the server with `ripr mcp --stdio --root <repository>`"),
            "{}",
            failure.recovery
        );
        Ok(())
    }

    #[test]
    fn document_byte_measure_counts_compact_utf8_bytes() -> Result<(), String> {
        let value = json!({"a": "é"});
        // `{"a":"é"}` is nine characters and ten bytes: the wire cap is bytes.
        assert_eq!(document_bytes(&value).map_err(|f| f.detail)?, 10);
        assert_eq!(
            document_bytes(&value).map_err(|f| f.detail)?,
            value.to_string().len()
        );
        Ok(())
    }

    #[test]
    fn bounded_document_admits_exactly_the_wire_cap_and_refuses_one_byte_more() -> Result<(), String>
    {
        let cap = crate::mcp::MAX_RESPONSE_BYTES;
        // `{"k":""}` is eight bytes of framing around the padded value.
        let at_cap = json!({"k": "x".repeat(cap - 8)});
        assert_eq!(document_bytes(&at_cap).map_err(|f| f.detail)?, cap);
        assert_eq!(
            bounded_document(at_cap.clone(), "unused").map_err(|f| f.detail)?,
            at_cap
        );
        let over = json!({"k": "x".repeat(cap - 7)});
        let Err(failure) = bounded_document(over, "narrow the read") else {
            return Err("a document one byte over the cap was accepted".to_string());
        };
        assert_eq!(failure.code, CODE_RESULT_TOO_LARGE);
        assert_eq!(failure.recovery, "narrow the read");
        assert_eq!(
            failure.detail,
            format!(
                "document is {} bytes; the MCP response bound is {cap}",
                cap + 1
            )
        );
        Ok(())
    }

    #[test]
    fn committed_withheld_remedy_routes_each_reason_to_its_own_recovery() {
        let head = committed_withheld_remedy(COMMITTED_HEAD_MOVED_REASON);
        assert!(head.starts_with("Run ripr_refresh again once the repository head settles"));
        let unestablished = format!("{COMMITTED_DIRTY_LIST_UNESTABLISHED} (git failed)");
        let list = committed_withheld_remedy(&unestablished);
        assert!(list.contains("check that git can read the repository"));
        let dirty = committed_withheld_remedy(
            "uncommitted Rust source or test files (src/h.rs) are read by the seam inventory and the committed findings never saw them",
        );
        assert!(dirty.starts_with("Commit the uncommitted Rust source or test files"));
        assert!(dirty.contains("source `worktree`"));
        // The head reason is matched exactly, not as a prefix.
        let extended = format!("{COMMITTED_HEAD_MOVED_REASON} again");
        assert!(committed_withheld_remedy(&extended).starts_with("Commit the uncommitted"));
        let distinct = [head, list, dirty];
        assert_eq!(
            distinct
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            3
        );
    }

    #[test]
    fn card_withheld_details_embed_the_reason_and_their_own_recovery() {
        let committed = committed_card_withheld_detail("reason-alpha");
        assert!(committed.contains("analyzed committed content"));
        assert!(committed.contains("(reason-alpha)"));
        assert!(committed.contains("repair readiness and cards are withheld"));
        assert!(committed.ends_with(committed_withheld_remedy("reason-alpha")));
        let moved = committed_card_withheld_detail(COMMITTED_HEAD_MOVED_REASON);
        assert!(moved.ends_with("Run ripr_refresh again once the repository head settles"));
        let worktree = worktree_card_withheld_detail("reason-beta");
        assert!(worktree.contains("saved tracked-worktree edits"));
        assert!(worktree.contains("(reason-beta)"));
        assert!(worktree.contains("repair readiness and cards are withheld"));
        assert!(
            worktree
                .contains("run ripr_refresh with source `committed` for committed repair cards")
        );
        assert!(!worktree.contains("analyzed committed content"));
        assert!(!committed.contains("saved tracked-worktree edits"));
    }

    #[test]
    fn refresh_retry_arguments_name_only_the_requested_source_and_base() -> Result<(), String> {
        let parse = |text: String| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string());
        assert_eq!(
            parse(refresh_retry_arguments(None, RefreshSource::Committed))?,
            json!({"source": "committed"})
        );
        assert_eq!(
            parse(refresh_retry_arguments(Some("b"), RefreshSource::Committed))?,
            json!({"source": "committed", "base": "b"})
        );
        assert_eq!(
            parse(refresh_retry_arguments(None, RefreshSource::Worktree))?,
            json!({"source": "worktree"})
        );
        assert_eq!(
            parse(refresh_retry_arguments(Some("b"), RefreshSource::Worktree))?,
            json!({"source": "worktree", "base": "b"})
        );
        Ok(())
    }

    fn typed_failure(
        error: crate::core_error::CoreError,
        base: Option<&str>,
        source: RefreshSource,
    ) -> AttemptFailure {
        // An existing root: a vanished one takes the restart recovery instead.
        let failure = check_failure(&error, &std::env::temp_dir(), base, source);
        assert_eq!(failure.code, CODE_ANALYSIS_FAILED);
        assert!(
            failure
                .detail
                .starts_with("shared check authority failed: "),
            "{}",
            failure.detail
        );
        failure
    }

    #[test]
    fn committed_check_failures_route_by_typed_identity_and_requested_base() {
        use crate::core_error::CoreError;
        let committed = RefreshSource::Committed;
        let unset = typed_failure(CoreError::base_unresolvable("no base"), None, committed);
        assert!(unset.recovery.contains("(the detail names candidates)"));
        // #13096: an omitted source no longer means committed, so the
        // committed retry names its source explicitly.
        assert!(
            unset
                .recovery
                .contains(r#"{"base":"<ref>","source":"committed"}"#)
        );
        assert!(!unset.recovery.contains("worktree"));
        let given = typed_failure(
            CoreError::base_unresolvable("bad base"),
            Some("gone"),
            committed,
        );
        assert!(given.recovery.contains("a different `base`"));
        // Omitting only `base` keeps the committed source.
        assert!(
            given
                .recovery
                .contains(r#"omit only `base` to use the default branch: {"source":"committed"}"#)
        );
        assert!(!given.recovery.contains("(the detail names candidates)"));
        for base in [None, Some("b")] {
            let unusable = typed_failure(
                CoreError::repository_root_unusable("no repo"),
                base,
                committed,
            );
            assert!(
                unusable
                    .recovery
                    .starts_with("restart the server with `ripr mcp --stdio --root <repository>`")
            );
            assert!(unusable.recovery.contains("then retry ripr_refresh"));
        }
        // Any other typed identity keeps the generic, source-bound retry.
        let other = typed_failure(
            CoreError::config_invalid("bad config"),
            Some("b"),
            committed,
        );
        assert!(other.recovery.starts_with("retry ripr_refresh with "));
        assert!(other.recovery.contains("run `"));
        assert!(!other.recovery.contains("(the detail names candidates)"));
        assert!(!other.recovery.contains("restart the server"));
    }

    #[test]
    fn worktree_check_failures_carry_the_worktree_source_in_every_retry() -> Result<(), String> {
        use crate::core_error::CoreError;
        let worktree = RefreshSource::Worktree;
        let unset = typed_failure(CoreError::base_unresolvable("no base"), None, worktree);
        assert!(
            unset
                .recovery
                .contains(r#"{"base":"<ref>","source":"worktree"}"#)
        );
        let given = typed_failure(
            CoreError::base_unresolvable("bad base"),
            Some("gone"),
            worktree,
        );
        assert!(
            given
                .recovery
                .contains(r#"{"base":"<ref>","source":"worktree"}"#)
        );
        // Omitting only `base` keeps the worktree source.
        assert!(
            given
                .recovery
                .contains(r#"default branch: {"source":"worktree"}"#)
        );
        assert!(!given.recovery.contains("gone"));
        let unusable = typed_failure(
            CoreError::repository_root_unusable("no repo"),
            Some("kept"),
            worktree,
        );
        assert!(
            unusable
                .recovery
                .starts_with("restart the server with `ripr mcp --stdio --root <repository>`")
        );
        assert!(
            unusable
                .recovery
                .ends_with(r#"retry ripr_refresh with {"base":"kept","source":"worktree"}"#),
            "{}",
            unusable.recovery
        );
        let other = typed_failure(CoreError::config_invalid("bad config"), None, worktree);
        assert!(other.recovery.contains("--worktree --json"));
        Ok(())
    }

    #[test]
    fn diagnostic_reason_vocabulary_is_the_exact_wire_spelling() {
        let overflow = [
            (
                DiagnosticOverflowReason::DocumentItemLimit,
                "document_item_limit",
            ),
            (
                DiagnosticOverflowReason::WorkspaceItemLimit,
                "workspace_item_limit",
            ),
            (
                DiagnosticOverflowReason::SerializedByteLimit,
                "serialized_byte_limit",
            ),
            (
                DiagnosticOverflowReason::InlineDetailLimit,
                "inline_detail_limit",
            ),
        ];
        for (reason, wire) in overflow {
            assert_eq!(overflow_reason_as_str(reason), wire);
        }
        let omitted = [
            (OmittedDiagnosticReason::ProfileFiltered, "profile_filtered"),
            (
                OmittedDiagnosticReason::DocumentItemLimit,
                "document_item_limit",
            ),
            (
                OmittedDiagnosticReason::WorkspaceItemLimit,
                "workspace_item_limit",
            ),
            (
                OmittedDiagnosticReason::SerializedByteLimit,
                "serialized_byte_limit",
            ),
        ];
        for (reason, wire) in omitted {
            assert_eq!(omitted_reason_as_str(reason), wire);
        }
    }

    #[test]
    fn worktree_custody_fails_closed_on_missing_findings_or_unobserved_head() -> Result<(), String>
    {
        use crate::domain::LanguageId::Rust;
        // Agreeing digests and an observed matching head establish a commitment.
        let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
        let commitment = worktree_custody(&out, &findings, &inventory)?;
        assert!(!commitment.is_empty());
        // No findings: nothing was bound, so no commitment is claimed.
        let (mut none, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
        none.findings.clear();
        let Err(reason) = worktree_custody(&none, &findings, &inventory) else {
            return Err("an empty refresh must not claim custody".to_string());
        };
        assert!(reason.contains("no findings"), "{reason}");
        // Unlike the committed path, an unobserved producer head is a refusal.
        let (out, findings, inventory) = refusal_inputs(Rust, None, b"a", b"a")?;
        let Err(reason) = worktree_custody(&out, &findings, &inventory) else {
            return Err("an unobserved head must not establish custody".to_string());
        };
        assert!(reason.contains("or was not observed"), "{reason}");
        // A moved head refuses even though the source digests agree.
        let (out, findings, inventory) = refusal_inputs(Rust, Some("head-b"), b"a", b"a")?;
        if worktree_custody(&out, &findings, &inventory).is_ok() {
            return Err("a moved head must not establish custody".to_string());
        }
        // Moved source bytes refuse and name the owner's path.
        let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"b")?;
        let Err(reason) = worktree_custody(&out, &findings, &inventory) else {
            return Err("moved source must not establish custody".to_string());
        };
        assert!(reason.contains("src/lib.rs"), "{reason}");
        Ok(())
    }
}
