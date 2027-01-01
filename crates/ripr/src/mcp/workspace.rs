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
use std::collections::BTreeMap;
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
///
/// The failure names the startup cause the root owner recorded
/// (`RootErrorCode`, the wording the stderr startup warning and the status
/// text already use, #9895) in `detail` and `data.root_error_code`, so an
/// agent that cannot see stderr learns why without a status round trip
/// (#17445). The recovery stays the restart route.
pub(crate) fn available_root<'a>(
    root: Option<&'a Path>,
    status: &crate::workspace_status::WorkspaceStatus,
) -> Result<&'a Path, AttemptFailure> {
    root.ok_or_else(|| {
        let (code, cause, next) = match status.root.error_code {
            Some(code) => (
                code.as_str(),
                code.cause(status.root.source),
                status.root.next_step(code),
            ),
            None => (
                "unknown",
                "the root could not be validated".to_string(),
                "pass `--root <repository>`",
            ),
        };
        AttemptFailure::new(
            CODE_WORKSPACE_UNAVAILABLE,
            format!(
                "the workspace root is not usable, so no analysis can run: {cause} ({code}); {next}"
            ),
            unavailable_root_restart(status),
        )
        .with_data(json!({ "root_error_code": code }))
    })
}

/// The restart route for a root refused at startup. Where Git already holds a
/// repository, it names that directory or how to get a work tree (#20434).
fn unavailable_root_restart(status: &crate::workspace_status::WorkspaceStatus) -> String {
    use crate::workspace_status::UnmarkedRoot;
    match &status.root.unmarked {
        Some(UnmarkedRoot::InsideRepository(top)) => match quoted_root(top) {
            Some(top) => format!(
                "restart the server with `ripr mcp --stdio --root {top}`, the repository that contains the configured root"
            ),
            None => "restart the server with `ripr mcp --stdio --root <repository>`, where <repository> is the top-level directory of the repository that contains the configured root (its path is not valid UTF-8, so no command here can spell it)".to_string(),
        },
        Some(UnmarkedRoot::BareRepository(repository)) => format!(
            "{}. Then restart the server with `ripr mcp --stdio --root <path>`",
            crate::work_tree_route::bare_root_work_tree_route_or_plain(repository)
        ),
        None => "restart the server with `ripr mcp --stdio --root <repository>`".to_string(),
    }
}

/// The root as one shell argument, spelled as every other printed command
/// spells it. `None` when the path is not UTF-8: a lossy spelling would name
/// no directory.
fn quoted_root(root: &Path) -> Option<String> {
    root.to_str().map(|text| {
        crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::root_path_text_for_host(text, cfg!(windows)),
        )
    })
}

/// The `git` prefix that binds a printed command to the root, and the words
/// that follow the command when the path cannot be spelled.
fn git_at(root: &Path) -> (String, &'static str) {
    match quoted_root(root) {
        Some(root) => (format!("git -C {root}"), ""),
        None => (
            "git".to_string(),
            " (run from the repository root, whose path is not valid UTF-8)",
        ),
    }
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

/// Whether the server root is gone, as opposed to unreadable right now. Only
/// a root that is absent, or no longer a directory, needs a restart: a
/// permission or other I/O failure can clear while this session runs, so it
/// keeps the retry and the real cause.
pub(super) fn root_is_gone(root: &Path) -> bool {
    stat_says_gone(std::fs::metadata(root).map(|metadata| metadata.is_dir()))
}

fn stat_says_gone(is_dir: std::io::Result<bool>) -> bool {
    use std::io::ErrorKind;
    match is_dir {
        Ok(is_dir) => !is_dir,
        Err(error) => matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// The restart route for an attempt whose repository root vanished.
fn root_gone_failure(root: &Path) -> AttemptFailure {
    let state = if root_is_gone(root) {
        "does not exist or is not a directory"
    } else {
        "lost its `.git` entry while the refresh ran (the directory was deleted or replaced)"
    };
    AttemptFailure::new(
        CODE_ANALYSIS_FAILED,
        format!(
            "repository root {} {state}, so this refresh could not finish",
            root.display()
        ),
        RESTART_ROOT_GONE_RECOVERY,
    )
}

/// Whether `root` held a `.git` entry when the attempt started. A root that
/// had one and lost it was deleted, even where a late write (the cache under
/// `target/ripr`) has since recreated the directory itself.
fn root_git_entry(root: &Path) -> bool {
    matches!(root.join(".git").try_exists(), Ok(true))
}

/// The attempt's result, read once the root is known to be there still
/// (#21582). An attempt can finish after the root was deleted, because its
/// late steps read what earlier ones held; it then describes a repository no
/// later call can read, so it fails with the restart route and commits no
/// snapshot. A failure met after the root vanished takes the same route in
/// place of that stage's retry (#20434); one that already carries it keeps
/// its own detail. `had_git_entry` is [`root_git_entry`] from before the
/// attempt. A cancelled attempt stays cancelled.
fn settle_against_root<T>(
    root: &Path,
    had_git_entry: bool,
    result: Result<T, AttemptFailure>,
) -> Result<T, AttemptFailure> {
    let live = || crate::analysis::cancellation::current_abort_kind().is_none();
    let deleted = || {
        root_is_gone(root) || (had_git_entry && matches!(root.join(".git").try_exists(), Ok(false)))
    };
    match result {
        Ok(_done) if live() && deleted() => Err(root_gone_failure(root)),
        Ok(done) => Ok(done),
        Err(failure) if failure.recovery != RESTART_ROOT_GONE_RECOVERY && live() && deleted() => {
            Err(root_gone_failure(root))
        }
        Err(failure) => Err(failure),
    }
}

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
    /// `source_moved` is set only when the saved source or `HEAD` changed
    /// between the findings pass and the seam inventory pass: the snapshot
    /// then describes no single saved state, so it is not fresh for the
    /// working tree and a refresh, not a producer fact, settles it.
    NotEstablished { reason: String, source_moved: bool },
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
    /// The Python and TypeScript bytes the findings producer read (#20432),
    /// compared by every evidence read. Held beside `card_producers`, which a
    /// workspace with no Rust source never has.
    pub(crate) preview_sources: crate::analysis::consumed_source::ConsumedRustSources,
    /// Canonical item id to the first of its files that no evidence read
    /// compares (#20432), filled once at commit by
    /// `repair::record_uncompared_sources`.
    pub(super) uncompared_sources: BTreeMap<String, PathBuf>,
    /// The committed check input for the separate, on-demand CLI gap route.
    pub(super) gap_repair_output: Option<crate::app::CheckOutput>,
    /// The revisions this snapshot's diff analyzed, so a projected CLI start
    /// names the same base (#20435). Host facts for that route only: not part
    /// of the snapshot identity.
    pub(super) analyzed_revisions: Option<crate::analysis::AnalyzedRevisions>,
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
    /// The configuration this refresh resolved and analyzed under (#20436).
    /// Status serves it in place of the startup profile. `None` only for
    /// snapshots unit tests build without a configuration. Not part of the
    /// snapshot identity: the outcome already binds the config identity.
    profile: Option<SessionProfile>,
    /// What the refresh and list answers say about changed preview-language
    /// files and changed files no adapter read (#20436, #20438).
    language_scope: LanguageScope,
}

/// The changed-file languages whose answer is not Rust-grade, from the
/// producer's own records. Both lists are empty for an all-Rust diff that Rust
/// analyzed, and the documents then omit them.
#[derive(Clone, Debug, Default)]
pub(crate) struct LanguageScope {
    /// Preview languages an adapter analyzed: the `preview_languages[]` rows
    /// of `ripr check --format json`, so an empty result over them does not
    /// read as Rust-grade clean.
    preview: Vec<Value>,
    /// Languages whose changed files were not analyzed, each with the cause
    /// and the setting or build that changes it.
    not_analyzed: Vec<Value>,
}

impl LanguageScope {
    fn from_output(output: &crate::app::CheckOutput) -> Self {
        let mut scope = Self::default();
        for advisory in &output.preview_language_advisories {
            let analyzed = advisory.analyzed(&output.language_runs);
            let row = json!({
                "language": advisory.language,
                "file_count": advisory.file_count,
                "enabled": advisory.enabled,
                "analyzed": analyzed,
                "why": advisory.report_why(&output.language_runs),
            });
            if analyzed {
                scope.preview.push(row);
            } else {
                scope.not_analyzed.push(row);
            }
        }
        // Rust is never a preview advisory; its exclusion by
        // `[languages].enabled` is a typed limitation instead.
        let excluded = output
            .analysis_outcome
            .iter()
            .flat_map(|outcome| &outcome.limitations)
            .filter(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(crate::analysis::is_rust_excluded_by_config_detail)
            });
        for limitation in excluded {
            scope.not_analyzed.push(json!({
                "language": crate::domain::LanguageId::Rust.as_str(),
                "file_count": limitation.affected_items,
                "enabled": false,
                "analyzed": false,
                "why": limitation.recovery.detail,
            }));
        }
        scope
    }

    fn disclose_not_analyzed(&self, document: &mut Value) {
        if !self.not_analyzed.is_empty() {
            document["languages_not_analyzed"] = Value::Array(self.not_analyzed.clone());
        }
    }

    fn disclose(&self, document: &mut Value) {
        if !self.preview.is_empty() {
            document["preview_languages"] = Value::Array(self.preview.clone());
        }
        self.disclose_not_analyzed(document);
    }
}

/// `source_currentness` on an item whose source file is not compared with
/// what the analysis consumed (#20432).
const SOURCE_CURRENTNESS_NOT_CHECKED: &str = "not_checked";

impl Snapshot {
    /// The file of this item that no evidence read compares, if any.
    pub(crate) fn uncompared_source(&self, item: &GapItem) -> Option<&Path> {
        self.uncompared_sources
            .get(&item.canonical_id)
            .map(PathBuf::as_path)
    }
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
    /// One sentence about untracked files whose tests count, or may count,
    /// toward this snapshot (#20437), or `None`. Only a working-tree refresh
    /// reads test files from disk, so only it can relate a test Git does not
    /// hold; a committed refresh lists a gap such a test closes.
    fn untracked_tests_read_note(&self) -> Option<String> {
        if self.source != RefreshSource::Worktree {
            return None;
        }
        let reading = crate::output::analyzed_revisions::untracked_reading(
            &self.findings,
            &self.scope.untracked,
        );
        let may_hold = crate::output::analyzed_revisions::UNTRACKED_MAY_HOLD_TESTS
            .replace("these results", "this snapshot");
        if !reading.read.is_empty() {
            let listing =
                crate::output::analyzed_revisions::name_paths(&reading.read, str::to_string);
            let verb = crate::output::analyzed_revisions::UNTRACKED_READ_VERB;
            let others = if reading.rest_may_hold_tests {
                let rest =
                    crate::output::analyzed_revisions::name_paths(&reading.rest, str::to_string);
                format!(" Other untracked files are present ({rest}), and {may_hold}.")
            } else {
                String::new()
            };
            return Some(format!(
                "tests in untracked files ({listing}) were read and {verb} this snapshot, so a gap they close is not listed; Git does not hold them: run `git add <paths>` before you commit, or a committed refresh will not see them.{others}"
            ));
        }
        reading.rest_may_hold_tests.then(|| {
            let listing =
                crate::output::analyzed_revisions::name_paths(&reading.rest, str::to_string);
            format!(
                "untracked files are present ({listing}) and {may_hold}; run `git add <paths>` for the test files among them before you commit, or a committed refresh will not see them."
            )
        })
    }

    /// The withheld-custody reason when this worktree snapshot's saved source
    /// or `HEAD` changed between its findings and seam inventory passes, so
    /// reads route the agent to refresh again instead of to a producer fact.
    pub(crate) fn source_moved_during_refresh(&self) -> Option<&str> {
        match &self.custody {
            SourceCustody::NotEstablished {
                reason,
                source_moved: true,
            } => Some(reason),
            SourceCustody::NotEstablished { .. }
            | SourceCustody::NotApplicable
            | SourceCustody::CommittedOverUncommitted { .. }
            | SourceCustody::Established { .. } => None,
        }
    }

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
                source_moved: false,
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
                let recovery = conflict_recovery(&outcome, output, source).unwrap_or_else(|| {
                    format!(
                        "narrow the diff by retrying ripr_refresh with {}; for a diagnostic of the current input, run `{}` outside MCP",
                        refresh_retry_arguments(Some("<revision>"), source),
                        recovery_check_command(&output.root, output.base.as_deref(), source)
                    )
                });
                return Err(AttemptFailure::new(
                    CODE_UNSUPPORTED_PROFILE,
                    format!(
                        "the workspace input is unsupported: {}",
                        limitation_summary(&outcome)
                    ),
                    recovery,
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
            .map(|finding| {
                GapItem::from_finding_admitted(
                    finding,
                    &output.root,
                    admission,
                    outcome.changed_lines.as_ref(),
                )
            })
            .collect::<Result<Vec<_>, String>>()
            .map_err(|error| {
                AttemptFailure::new(
                    CODE_ANALYSIS_FAILED,
                    format!("project canonical items: {error}"),
                    "retry with ripr_refresh",
                )
            })?;
        items.sort_by(|left, right| left.canonical_id.cmp(&right.canonical_id));
        gaps::mark_shared_ids(&mut items).map_err(|error| {
            AttemptFailure::new(CODE_ANALYSIS_FAILED, error, "retry with ripr_refresh")
        })?;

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
            preview_sources: Default::default(),
            uncompared_sources: Default::default(),
            gap_repair_output: None,
            analyzed_revisions: output.analyzed_revisions.clone(),
            budget,
            selection,
            scope,
            base: None,
            source,
            custody,
            gap_item_recovery: gap_item_recovery(output, source),
            language_view: None,
            profile: None,
            language_scope: LanguageScope::from_output(output),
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

    /// [`Self::require_item`] for the reads and the repair start that answer
    /// for one item and cannot list its siblings (#20431): a canonical id
    /// several items share is refused, naming each member's finding id, so
    /// none of them is picked silently. `ripr_get_gap` alone serves the first
    /// member and discloses the group.
    pub(crate) fn require_single_item(&self, id: &str) -> Result<&GapItem, AttemptFailure> {
        let item = self.require_item(id)?;
        if !item.is_id_shared() || id != item.canonical_id {
            return Ok(item);
        }
        Err(gaps::shared_id_refusal(
            item,
            self.items
                .iter()
                .filter(|member| member.canonical_id == item.canonical_id),
        ))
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

/// The recovery for conflict markers, which no other `base` can narrow away
/// (#20434). The instruction is the limitation's own `resolve_conflicts` text;
/// this adds only the session's calls, chosen by what the repository holds:
/// the mid-operation route needs unmerged index entries, and the committed
/// read is offered only when its own diff holds no conflict region.
fn conflict_recovery(
    outcome: &AnalysisOutcome,
    output: &crate::app::CheckOutput,
    source: RefreshSource,
) -> Option<String> {
    let resolve = outcome.limitations.iter().find(|limitation| {
        limitation.recovery.kind == crate::analysis_outcome::AnalysisRecoveryKind::ResolveConflicts
    })?;
    let detail = &resolve.recovery.detail;
    let root = output.root.as_path();
    let base = output.base.as_deref();
    let (git, place) = git_at(root);
    let retry = refresh_retry_arguments(base, source);
    if source == RefreshSource::Worktree && has_unmerged_entries(root) {
        let meanwhile = if committed_read_is_marker_free(root, base) {
            format!(
                ". To read committed history meanwhile, without the unresolved or uncommitted edits, call ripr_refresh with {}",
                refresh_retry_arguments(base, RefreshSource::Committed)
            )
        } else {
            String::new()
        };
        return Some(format!(
            "{detail} `{git} status`{place} lists the conflicted files: resolve each and `git add` it, then retry ripr_refresh with {retry}; markers committed earlier in other files fail that retry too, and its answer says how to find them{meanwhile}"
        ));
    }
    // The committed read sees `HEAD`; the saved-worktree read sees the files.
    let tree = match source {
        RefreshSource::Committed => " HEAD",
        RefreshSource::Worktree => "",
    };
    let pattern = crate::agent::loop_commands::shell_arg("^(<<<<<<<|>>>>>>>)");
    let find = format!("{git} grep -nE {pattern}{tree}");
    let commit = match source {
        RefreshSource::Committed => ", commit",
        RefreshSource::Worktree => "",
    };
    Some(format!(
        "{detail} Find the marker lines with `{find}`{place}, remove those in files this comparison changes{commit}, then retry ripr_refresh with {retry}. If none is left in those files, the markers read are in lines the diff removes: commit the removal, then call ripr_refresh with {}; when the removal is already committed, retry with `base` set to that commit or a later one instead",
        refresh_retry_arguments(Some("HEAD"), RefreshSource::Worktree)
    ))
}

/// Whether Git records an unresolved operation: unmerged index entries. A
/// probe that fails claims none.
fn has_unmerged_entries(root: &Path) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        // `--relative`: the analysis reads this root's own subtree.
        &[
            "diff",
            "--name-only",
            "--no-ext-diff",
            "--relative",
            "--diff-filter=U",
        ],
        mcp_git_timeout().ok().flatten(),
    )
    .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

/// Whether a committed read of the same `base` would meet no conflict region,
/// asked of the diff loader and parser that read uses. Unknown is `false`.
fn committed_read_is_marker_free(root: &Path, base: Option<&str>) -> bool {
    let Some(base) = base else {
        return false;
    };
    crate::analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
        root,
        base,
        "HEAD",
        mcp_git_timeout().ok().flatten(),
        None,
    )
    .is_ok_and(|diff| {
        !crate::analysis::parse_unified_diff_with_metadata(&diff)
            .limitations
            .iter()
            .any(|limitation| {
                limitation.kind
                    == crate::analysis_outcome::AnalysisLimitationKind::UnresolvedConflictMarkers
            })
    })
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

/// Marks a retained last-good summary or scope as unverified when the latest
/// attempt failed (#17007), on the fields an agent reads first. Additive: the
/// retained data keeps its shape; `stale`, `freshness_state`, `retained_from`
/// and `failed_request_base` say it does not answer the latest request. A
/// null value stays null. The one marker owner for every document served from
/// the retained snapshot: refresh and status, and at the document root of the
/// gap list, gap, limitation, snapshot resource, repair card and prepare
/// reads (#18296), so no read of the same snapshot looks fresher than status.
pub(crate) fn mark_stale_after_failure(value: &mut Value, session: &WorkspaceSession) {
    if session.last_failure.is_none() || session.last_good.is_none() {
        return;
    }
    if let Some(object) = value.as_object_mut() {
        object.insert("stale".to_string(), json!(true));
        object.insert(
            "freshness_state".to_string(),
            json!(freshness_state(session)),
        );
        object.insert("retained_from".to_string(), json!("last_good"));
        // The base the FAILED request named, recorded on the failure itself so
        // a newer in-flight request cannot relabel it; `default` when none.
        object.insert(
            "failed_request_base".to_string(),
            json!(session.last_failure_base.as_deref().unwrap_or("default")),
        );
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
    /// The explicit base revision of the request that produced `last_failure`
    /// (`None` for a default-base request), captured when the failure is
    /// recorded so a later request cannot relabel it (#17007).
    pub(crate) last_failure_base: Option<String>,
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
    /// Compact per-item facts of the snapshot the latest successful refresh
    /// replaced (#18063), so the refresh document can say what a re-check
    /// changed. `None` until a second refresh succeeds.
    pub(crate) previous_good: Option<SnapshotDigest>,
}

/// The per-item facts a re-check compares (#18063): class, related-test count
/// and the producer static limitation, grouped by canonical id (#20431: one id
/// can name several items). Kept instead of the whole previous snapshot so the
/// session holds one snapshot's evidence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SnapshotDigest {
    pub(crate) snapshot_id: String,
    /// The analyzed base (a later refresh over another base is a different
    /// subject, not a re-check) and the capture source, reported beside it.
    pub(crate) base: Option<String>,
    pub(crate) source: RefreshSource,
    pub(crate) items: std::collections::BTreeMap<String, Vec<ItemDigest>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ItemDigest {
    pub(crate) class: String,
    pub(crate) related_tests_total: Option<u64>,
    pub(crate) static_limitation: Option<String>,
    /// Pairs and addresses the members of a shared id; neither is a compared
    /// fact, since an edit elsewhere moves lines and finding id ordinals.
    pub(crate) line: u64,
    pub(crate) finding_id: String,
}

impl ItemDigest {
    fn same_facts(&self, other: &Self) -> bool {
        self.class == other.class
            && self.related_tests_total == other.related_tests_total
            && self.static_limitation == other.static_limitation
    }
}

/// Pair the previous and current members of one canonical id, both in source
/// order, returning each current member's previous one; unpaired members were
/// added or removed. Nothing but source order tells members apart, so pairing
/// must never hide a class change: an unchanged count pairs in order; a changed
/// count pairs (same line first) only when every member of the larger side
/// holds the same facts, so no choice of partner changes what is reported.
/// Otherwise nothing is paired: every earlier member is removed and every
/// current one added.
fn pair_members<'a>(before: &'a [ItemDigest], now: &[ItemDigest]) -> Vec<Option<&'a ItemDigest>> {
    if before.len() == now.len() {
        return before.iter().map(Some).collect();
    }
    let larger = if before.len() > now.len() {
        before
    } else {
        now
    };
    let mut paired = vec![None; now.len()];
    if !larger.windows(2).all(|pair| pair[0].same_facts(&pair[1])) {
        return paired;
    }
    let passes: [fn(&ItemDigest, &ItemDigest) -> bool; 2] =
        [|before, now| before.line == now.line, |_, _| true];
    let mut free = before.iter().map(Some).collect::<Vec<_>>();
    for matches in passes {
        for (item, slot) in now.iter().zip(paired.iter_mut()) {
            if slot.is_none() {
                *slot = free
                    .iter_mut()
                    .find(|candidate| candidate.is_some_and(|before| matches(before, item)))
                    .and_then(Option::take);
            }
        }
    }
    paired
}

impl SnapshotDigest {
    pub(crate) fn of(snapshot: &Snapshot) -> Self {
        let mut items = std::collections::BTreeMap::<String, Vec<ItemDigest>>::new();
        for item in &snapshot.items {
            let core = &item.evidence_core;
            items
                .entry(item.canonical_id.clone())
                .or_default()
                .push(ItemDigest {
                    class: item.class.clone(),
                    related_tests_total: core["related_tests_total"].as_u64(),
                    static_limitation: core["static_limitation"].as_str().map(str::to_string),
                    line: item.line(),
                    finding_id: item.finding_id.clone(),
                });
        }
        // Source order, which [`pair_members`] relies on.
        for members in items.values_mut() {
            members.sort_by_key(|member| member.line);
        }
        Self {
            snapshot_id: snapshot.snapshot_id.clone(),
            base: snapshot.base.clone(),
            source: snapshot.source,
            items,
        }
    }
}

/// Most entries each `since_previous` list carries; the totals stay exact.
const SINCE_PREVIOUS_LIST_LIMIT: usize = 20;

/// What a successful refresh changed relative to the snapshot it replaced
/// (#18063): items added or removed, class changes and related-test count
/// changes, plus how many items kept their class. Agents re-check after a
/// test edit; without this the only visible change was the snapshot id, so
/// an unchanged verdict could not be told from an edit ripr never saw.
/// Static facts only: it never says a test catches the change.
fn since_previous(previous: &SnapshotDigest, current: &Snapshot) -> Value {
    since_previous_digests(previous, &SnapshotDigest::of(current))
}

/// The comparison itself, over two digests, so it is testable without
/// building whole snapshots.
fn since_previous_digests(previous: &SnapshotDigest, now: &SnapshotDigest) -> Value {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut class_changed = Vec::new();
    let mut related_changed = Vec::new();
    let mut unchanged = 0_usize;
    let mut unchanged_limited = Vec::new();
    let mut removed_from_group = false;
    for (id, members) in &now.items {
        let before_members = previous.items.get(id).map_or(&[][..], Vec::as_slice);
        // A shared id cannot say which member moved, so an entry also names
        // the finding id that reads it now (#20431).
        let shared = members.len() > 1;
        let entry = |item: &ItemDigest, mut entry: Value| {
            if shared {
                entry["finding_id"] = json!(item.finding_id);
            }
            entry
        };
        let paired = pair_members(before_members, members);
        for (item, before) in members.iter().zip(&paired) {
            let Some(before) = before else {
                added.push(json!(if shared { &item.finding_id } else { id }));
                continue;
            };
            if before.class != item.class {
                class_changed.push(entry(
                    item,
                    json!({
                        "canonical_id": id,
                        "before": before.class,
                        "after": item.class,
                    }),
                ));
            } else {
                unchanged += 1;
                if let Some(limit) = &item.static_limitation {
                    unchanged_limited.push(entry(
                        item,
                        json!({
                            "canonical_id": id,
                            "static_limitation": limit,
                        }),
                    ));
                }
            }
            if before.related_tests_total != item.related_tests_total {
                related_changed.push(entry(
                    item,
                    json!({
                        "canonical_id": id,
                        "before": before.related_tests_total,
                        "after": item.related_tests_total,
                    }),
                ));
            }
        }
        let kept = paired.iter().flatten().count();
        for _ in kept..before_members.len() {
            removed.push(json!(id));
            removed_from_group = true;
        }
    }
    for (id, members) in &previous.items {
        if !now.items.contains_key(id) {
            removed.extend(members.iter().map(|_| json!(id)));
        }
    }
    let capped = |mut list: Vec<Value>| {
        let total = list.len();
        list.truncate(SINCE_PREVIOUS_LIST_LIMIT);
        (list, total)
    };
    // A worktree capture analyzes the same base diff plus saved edits, so a
    // committed-then-worktree pair is the ordinary re-check; only another base
    // makes it a different subject.
    let comparable = previous.base == now.base;
    let moved = !(class_changed.is_empty()
        && added.is_empty()
        && removed.is_empty()
        && related_changed.is_empty());
    let note = if !comparable {
        "the previous refresh analyzed a different base (see previous_base), so these differences compare two subjects, not a re-check of one"
    } else if previous.snapshot_id == now.snapshot_id {
        "the snapshot is identical to the previous refresh: no item's evidence changed. Either the edit was outside what this refresh read (an untracked or unsaved file, or a committed-source refresh over a worktree edit; check requested_source and captured_source), or ripr read it and related no new test to the changed code"
    } else if !moved {
        "no item changed class, appeared, disappeared or changed its related-test count; the snapshot differs only in facts this summary does not compare, such as other item evidence, the capture source or the analyzed scope (read an item with ripr_get_gap). An item with a static_limitation keeps its class while that limitation holds. ripr reads tests statically: this is not evidence that a test fails or passes"
    } else if class_changed.is_empty() && added.is_empty() && removed.is_empty() {
        "no item changed class since the previous refresh. An item with a static_limitation keeps its class while that limitation holds, whatever a test does. ripr reads tests statically: this is not evidence that a test fails or passes"
    } else {
        "class changes are static readings of the new snapshot, not test results; ripr reads tests statically and executes nothing"
    };
    let (added, added_total) = capped(added);
    let (removed, removed_total) = capped(removed);
    let (class_changed, class_changed_total) = capped(class_changed);
    let (related_changed, related_changed_total) = capped(related_changed);
    let (unchanged_limited, unchanged_limited_total) = capped(unchanged_limited);
    let mut note = note.to_string();
    // #20431: a removed id can still list items when several shared it.
    if removed_from_group {
        note.push_str(". A removed id that is still listed names several items: each entry is one earlier item not carried over. When their count changed and they could not be told apart, every earlier one is listed removed and every current one added");
    }
    json!({
        "previous_snapshot_id": previous.snapshot_id,
        "previous_base": previous.base,
        "previous_source": previous.source.as_str(),
        "comparable": comparable,
        "identical": previous.snapshot_id == now.snapshot_id,
        "added": added,
        "added_total": added_total,
        "removed": removed,
        "removed_total": removed_total,
        "class_changed": class_changed,
        "class_changed_total": class_changed_total,
        "related_tests_changed": related_changed,
        "related_tests_changed_total": related_changed_total,
        "unchanged": unchanged,
        "unchanged_with_static_limitation": unchanged_limited,
        "unchanged_with_static_limitation_total": unchanged_limited_total,
        "note": note,
    })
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
            outcome["label"] = match snapshot.untracked_tests_read_note() {
                // #20437: not "existing" tests when Git does not hold them.
                Some(_) => json!(
                    "no test gap listed: every finding is gripped by a test, and a test in an untracked file Git does not hold may count (see limitations)"
                ),
                None => {
                    json!("no test gap found: every finding is already gripped by existing tests")
                }
            };
        }
        // #13280: a zero-item no-scope snapshot examined no behavior, from
        // either capture source (#13096); say so beside the typed kind so
        // zero items never read as clean.
        if snapshot_examined_no_behavior(snapshot) {
            outcome["analysis_status"] = json!("not_analyzed");
            outcome["clean"] = json!(false);
        }
        // #20436: the kind token alone does not say which setting excluded
        // the changed files.
        snapshot.language_scope.disclose_not_analyzed(&mut outcome);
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
        if let Some(note) = snapshot.untracked_tests_read_note()
            && let Some(limitations) = document["limitations"].as_array_mut()
        {
            limitations.push(json!(note));
        }
        // Additive (#12921): the filtered items reached only by a proof harness
        // ripr does not evaluate. A subset of the `no_static_path` items and
        // never test coverage; absent when zero.
        if scope.proof_harness_only > 0 {
            document["proof_harness_only"] = json!(scope.proof_harness_only);
        }
        // #20431: say how to address rows that share a canonical_id.
        if snapshot.items.iter().any(GapItem::is_id_shared)
            && let Some(limitations) = document["limitations"].as_array_mut()
        {
            limitations.push(json!(
                "rows with canonical_gap_group_size share a canonical_id: pass a row's finding_id to ripr_get_gap to read that row"
            ));
        }
        // Additive (#14138): findings `ripr check` withholds for an owner
        // opt-out are not items; disclose their count and reason. Absent when
        // zero. `total`, `selected` and `items` count served items only.
        if let Some(disclosure) = owner_opt_outs {
            document["owner_opt_outs"] = disclosure;
        }
        // #18296: in the shell too, so the page budget measures the marker.
        mark_stale_after_failure(&mut document, self);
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
        // #20432: never claim currentness over a file that no read compares
        // with what the analysis consumed.
        if snapshot.uncompared_source(item).is_some()
            && let Some(currentness) = document.pointer_mut("/item/source_currentness")
            && currentness.as_str() == Some("candidate_current")
        {
            *currentness = Value::from(SOURCE_CURRENTNESS_NOT_CHECKED);
        }
        // #1899: a cut item names the digest of its complete record and the
        // arguments that read it.
        let currentness = document.pointer("/item/source_currentness");
        if let Some(record) = item.full_record(currentness)
            && let Some(marker) = document.pointer_mut("/item/full_record")
        {
            *marker =
                gaps::full_record::served_marker(&record, &snapshot.snapshot_id, item.address());
        }
        mark_stale_after_failure(&mut document, self);
        // #20431: a read by a shared canonical id serves the first member and
        // names the group, so the others are not silently dropped.
        if item.is_id_shared() && canonical_id == item.canonical_id {
            document["shared_id"] = gaps::shared_id_disclosure(
                item,
                snapshot
                    .items
                    .iter()
                    .filter(|member| member.canonical_id == item.canonical_id),
            );
        }
        // A live session transaction binds the reserved repair-attempt link;
        // without one the link stays the explicit null the projection sets.
        if let Some(attempt_id) = self.live_repair_attempt(&snapshot.snapshot_id, item.address())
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

    /// One chunk of a cut item's complete record (#1899). The cursor names
    /// its snapshot, so a cursor from another snapshot is `stale_snapshot`
    /// and is never served from the current analysis.
    pub(crate) fn get_gap_record_chunk(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
        cursor: &str,
    ) -> Result<(Value, String), AttemptFailure> {
        const RESTART: &str = "call ripr_get_gap for this item without a cursor, then follow item.full_record.next.arguments";
        let refused = |detail: &str| AttemptFailure::new(CODE_INVALID_ARGUMENT, detail, RESTART);
        self.active_snapshot(requested)?;
        let cursor = gaps::full_record::RecordCursor::parse(cursor)
            .ok_or_else(|| refused("cursor is not one ripr_get_gap issued"))?;
        let snapshot = self
            .active_snapshot(Some(&cursor.snapshot_id))
            .map_err(|mut failure| {
                if failure.code == CODE_STALE_SNAPSHOT {
                    failure.recovery = RESTART.to_string();
                }
                failure
            })?;
        let (mut document, recovery) = self.get_gap_with_recovery(canonical_id, requested)?;
        let item = snapshot.require_item(canonical_id)?;
        let record = item
            .full_record(document.pointer("/item/source_currentness"))
            .ok_or_else(|| refused("this item is not cut, so it has no full record to continue"))?;
        if gaps::full_record::record_sha256(&record) != cursor.sha256 {
            return Err(refused("cursor names the record of another item"));
        }
        let chunk = gaps::full_record::chunk_at(&record, &snapshot.snapshot_id, cursor.offset)
            .ok_or_else(|| refused("cursor offset is not one this record issues"))?;
        let chunk_item = json!({
            "canonical_id": document["item"]["canonical_id"],
            "related_tests_total": document["item"]["related_tests_total"],
            "record_chunk": chunk,
        });
        if let Some(object) = document.as_object_mut() {
            object.remove("shared_id");
            object.insert("item".to_string(), chunk_item);
        }
        Ok((document, recovery))
    }

    /// Refuse an evidence read whose item source changed on disk after the
    /// snapshot captured it, with the same typed `stale_snapshot` the card
    /// and prepare return. With no workspace root there is nothing to read
    /// back, so the read is served as before.
    pub(crate) fn require_item_sources_unchanged(
        &self,
        root: Option<&std::path::Path>,
        canonical_id: &str,
        requested: Option<&str>,
        surface: &str,
    ) -> Result<(), AttemptFailure> {
        let Some(root) = root else {
            return Ok(());
        };
        let snapshot = self.active_snapshot(requested)?;
        let item = snapshot.require_item(canonical_id)?;
        super::repair::verify_item_sources_unchanged(root, snapshot, item, surface)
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
        let item = snapshot.require_single_item(canonical_id)?;
        let mut document = item.limitation_document(&snapshot.snapshot_id);
        // Said where `ripr_get_gap` reads `not_checked`. The limitation
        // schema is closed, so the disclosure is a `limitations` line.
        if let Some(path) = snapshot.uncompared_source(item)
            && item.evidence_core["source_currentness"] == "candidate_current"
            && let Some(limitations) = document["limitations"].as_array_mut()
        {
            limitations.push(Value::from(super::repair::uncompared_source_note(path)));
        }
        mark_stale_after_failure(&mut document, self);
        bounded_document(document, RECOVERY_LIMITATION_TOO_LARGE)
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
        mark_stale_after_failure(&mut document, self);
        bounded_document(document, RECOVERY_SNAPSHOT_TOO_LARGE)
    }

    /// The configuration the retained snapshot was analyzed under, once a
    /// refresh has completed.
    pub(super) fn refreshed_profile(&self) -> Option<&SessionProfile> {
        self.last_good
            .as_ref()
            .and_then(|snapshot| snapshot.profile.as_ref())
    }

    /// Session block for `ripr_workspace_status`. Facts only: no evidence
    /// detail, per progressive disclosure.
    ///
    /// `startup` is the profile resolved when the server started. It is served
    /// only until a refresh completes; from then on the profile is the one
    /// that refresh analyzed under (#20436).
    pub(crate) fn session_document(&self, startup: &SessionProfile) -> Value {
        let refreshed = self.refreshed_profile();
        let profile = refreshed.unwrap_or(startup);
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
        let last_completed = last_completed.map(|mut summary| {
            mark_stale_after_failure(&mut summary, self);
            summary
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
        let mut scope = self
            .last_good
            .as_ref()
            .and_then(|snapshot| scope_disclosure(snapshot))
            .unwrap_or(Value::Null);
        mark_stale_after_failure(&mut scope, self);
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
            "scope": scope,
            "freshness": {
                "state": freshness_state(self),
                "note": "the server does not watch the worktree; the snapshot is current as of its last completed ripr_refresh, a later failed attempt leaves it unverified for that attempt, so refresh again after edits",
            },
            "analysis_outcome": analysis_outcome,
            "profile": profile.document(),
            "limitations": profile
                .session_limitation(refreshed.is_some())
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
                    SourceCustody::NotEstablished { reason, .. } => format!(" ({reason})"),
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
        // #20437: an untracked test file is read from disk, so its tests can
        // close a gap here that a committed read reopens. Never call such a
        // file invisible.
        let remedy = match snapshot.untracked_tests_read_note() {
            Some(read) => format!(
                "{read} Changes in untracked files are not analyzed as changed code; stage them (`git add -N <paths>` intent-to-add is enough) and rerun ripr_refresh with source `worktree`"
            ),
            None => "untracked files are invisible to this analysis; stage them (`git add -N <paths>` intent-to-add is enough) and rerun ripr_refresh with source `worktree`".to_string(),
        };
        disclosure["untracked_edits"] = json!({
            "files": named,
            "total": scope.untracked.len(),
            "more": more,
            "listing_example": listing,
            "remedy": remedy,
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
    // #16977: a diff that only deleted files is empty for a reason no base retry
    // changes: deleted code has no new side to analyze. Name the deleted
    // files through the same owner as the CLI's stderr disclosure instead
    // of offering a base retry that cannot help.
    if let Some(hint) = deletion_only_scope_hint(snapshot) {
        return Some(hint);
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

/// The committed empty-scope hint for a snapshot whose diff deleted files
/// and held no other file section (`no_scope`, zero changed files, and no
/// edit, addition, rename, mode, submodule or symlink section). The deleted
/// paths and the other-section fact are the producer's own record on the
/// run-local changed-line index; `None` otherwise.
fn deletion_only_scope_hint(snapshot: &Snapshot) -> Option<Value> {
    if snapshot.outcome.kind != AnalysisOutcomeKind::NoScope
        || snapshot.outcome.counts.changed_file_count != 0
    {
        return None;
    }
    let index = snapshot.outcome.changed_lines.as_ref()?;
    // An empty added file, a submodule bump or a symlink section changes no
    // file ripr reads but is still a change a base retry may matter for, so
    // only a diff with no other file section takes this hint.
    if !index.is_deletion_only() {
        return None;
    }
    let deleted = index
        .deleted_files()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let why = crate::analysis::deletion_only_scope_sentence(snapshot.base.as_deref(), &deleted)?;
    Some(json!({
        "why": why,
        "deleted_file_count": deleted.len(),
        "pass_source": AnalysisOutcomeKind::EMPTY_SCOPE_MCP_SOURCE_RETRY_ROUTE,
    }))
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
        snapshot.language_scope.disclose(&mut summary);
        tag_source(summary, snapshot)
    });
    let snapshot = snapshot.map(|mut summary| {
        mark_stale_after_failure(&mut summary, session);
        summary
    });
    let mut scope = session
        .last_good
        .as_ref()
        .and_then(|snapshot| scope_disclosure(snapshot))
        .unwrap_or(Value::Null);
    mark_stale_after_failure(&mut scope, session);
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
        "scope": scope,
        "last_known_good": session
            .last_good
            .as_ref()
            .map(|snapshot| tag_source(json!({ "snapshot_id": snapshot.snapshot_id }), snapshot)),
        "claim_boundary": "One bounded static analysis attempt over the workspace diff. The server never edits source, executes verification or mutation commands, or loads project-local provider configuration.",
        "limitations": [
            "an attempt runs to a terminal state and never manufactures a snapshot; a client cancellation of the running refresh, or stdin EOF during it, aborts the analysis through the bounded cancellation a termination signal uses",
            "a cancelled refresh attempt settles as a failed attempt (analysis cancelled) that commits nothing and keeps the last-known-good snapshot; a following ripr_workspace_status reports it",
        ],
    });
    // Top-level currentness so an agent need not parse `scope`: `true` only
    // when the snapshot's source is the saved worktree or the working tree
    // had no uncommitted edits outside the analysis; `false` after a failed
    // attempt or with edits the analysis cannot see; `null` with no snapshot
    // (audit finding 2).
    // A snapshot whose saved source moved while it ran, or a committed one
    // whose producers saw uncommitted bytes, describes no single saved state
    // of the working tree, so it is never fresh for it (#17764).
    document["fresh_for_working_tree"] = match (&session.last_good, &session.last_failure) {
        (None, _) => Value::Null,
        (Some(_), Some(_)) => json!(false),
        (Some(snapshot), None) => json!(
            snapshot.source_moved_during_refresh().is_none()
                && !matches!(
                    snapshot.custody,
                    SourceCustody::CommittedOverUncommitted { .. }
                )
                && (snapshot.source == RefreshSource::Worktree
                    || !snapshot.scope.uncommitted_edits)
        ),
    };
    // The re-check follows the analysed subject: the retained snapshot's base,
    // else the caller's latest request (#13196).
    // Select the snapshot first and keep its `None`: a retained default-base
    // snapshot must not inherit a later failed request's base.
    // #17486: a failed attempt with no snapshot analyzed nothing, so there is
    // nothing to re-check after editing tests, and the only base it could
    // name is the request that just failed. The failure's own `recovery` is
    // the next step; `verify` is omitted (it is optional in the schema).
    let nothing_to_verify = session.last_good.is_none() && session.last_failure.is_some();
    if !nothing_to_verify {
        document["verify"] =
            super::repair::verify_after_editing_tests(match session.last_good.as_ref() {
                Some(snapshot) => snapshot.base.as_deref(),
                None => session.desired_base.as_deref(),
            });
    }
    if let Some(base) = &session.desired_base {
        document["requested_base"] = json!(base);
    }
    if let Some(hint) = empty_scope_hint(session) {
        document["empty_scope_hint"] = hint;
    }
    if let Some(hint) = worktree_base_hint(session) {
        document["worktree_base_hint"] = hint;
    }
    // #18063: only after a successful refresh that replaced a snapshot; a
    // failed attempt leaves the earlier comparison out rather than restating it.
    if session.last_failure.is_none()
        && let (Some(previous), Some(current)) = (&session.previous_good, &session.last_good)
    {
        document["since_previous"] = since_previous(previous, current);
    }
    // #7357: requested and captured source are distinct facts. Every refresh
    // names both (#20515): the server instructions send the client here to
    // learn which input ran, and a default request on a clean tree is where
    // an agent most needs to see that its edits were not read.
    document["requested_source"] = if session.desired_source_defaulted {
        json!(RefreshSource::DEFAULT_REQUEST_NAME)
    } else {
        json!(session.desired_source.as_str())
    };
    document["captured_source"] = session
        .last_good
        .as_ref()
        .map_or(Value::Null, |snapshot| json!(snapshot.source.as_str()));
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
            Ok(config) => Self::from_config(&config),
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

    /// The profile of one loaded configuration: the startup resolution and
    /// each refresh build it from the config they loaded.
    fn from_config(config: &crate::config::RiprConfig) -> Self {
        let languages = config
            .languages()
            .enabled()
            .iter()
            .map(|language| language.as_str().to_string())
            .collect();
        let posture = match crate::config::loaded_config_identity(config) {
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

    /// The config state and identity as the status document's
    /// `workspace.configuration` spells them, so the two blocks of one
    /// document agree after a refresh (#20436).
    pub(super) fn workspace_configuration(&self) -> crate::workspace_status::ConfigurationStatus {
        use crate::workspace_status::{ConfigurationStatus, ProjectConfigState};
        let (project_config_state, project_config_identity) = match &self.posture {
            SessionConfigPosture::Loaded { identity } => {
                (ProjectConfigState::Loaded, Some(identity.clone()))
            }
            SessionConfigPosture::DetectedNotLoaded => {
                (ProjectConfigState::DetectedNotLoaded, None)
            }
            SessionConfigPosture::BuiltInDefaults => {
                (ProjectConfigState::BuiltInDefaultsOnly, None)
            }
        };
        ConfigurationStatus {
            project_config_state,
            project_config_identity,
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
    /// `refreshed` says whether a completed refresh, rather than server
    /// startup, resolved this profile.
    fn session_limitation(&self, refreshed: bool) -> Option<&'static str> {
        match (&self.posture, refreshed) {
            (SessionConfigPosture::Loaded { .. }, true) => Some(
                "this profile is the ripr.toml the last completed ripr_refresh loaded; each ripr_refresh re-resolves it, so a later ripr.toml edit applies to the next refresh and is visible here once that refresh completes",
            ),
            (SessionConfigPosture::Loaded { .. }, false) => Some(
                "this profile resolved ripr.toml at server startup; each ripr_refresh re-resolves it, and this profile becomes the one that refresh used once it completes",
            ),
            (SessionConfigPosture::DetectedNotLoaded, _) => Some(
                "project-local ripr.toml is detected but could not be loaded; refresh fails closed with config_invalid until it parses",
            ),
            (SessionConfigPosture::BuiltInDefaults, true) => Some(
                "no workspace ripr.toml was loaded by the last completed ripr_refresh; each ripr_refresh re-resolves it, so a ripr.toml added later applies to the next refresh and is visible here once that refresh completes",
            ),
            (SessionConfigPosture::BuiltInDefaults, false) => Some(
                "no workspace ripr.toml was loaded at server startup; each ripr_refresh re-resolves it, so a ripr.toml added after startup applies to the next refresh and is visible here once that refresh completes",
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
#[cfg(test)]
pub(crate) fn run_check(
    root: &Path,
    root_identity: Option<&str>,
    base: Option<&str>,
    source: RefreshSource,
) -> Result<Snapshot, AttemptFailure> {
    run_check_cancellable(root, root_identity, base, source, None)
}

/// The token one MCP refresh attempt runs under: it observes the server's
/// termination-signal flag where one is installed, and the transport cancels
/// it directly for `notifications/cancelled` and stdin EOF (#18022).
pub(crate) fn new_attempt_token() -> crate::analysis::cancellation::AnalysisCancellationToken {
    #[cfg(unix)]
    if let Some(interrupted) = crate::cli::interrupt::server_interrupt_flag() {
        return crate::analysis::cancellation::AnalysisCancellationToken::with_server_interrupt(
            interrupted,
        );
    }
    crate::analysis::cancellation::AnalysisCancellationToken::new()
}

/// [`run_check`] under a caller-owned cancellation token. A token cancelled
/// before or during the attempt aborts it through the bounded cancellation a
/// termination signal uses, and a cancel recorded by the terminal boundary
/// refuses an otherwise successful result: a cancelled attempt never commits.
pub(crate) fn run_check_cancellable(
    root: &Path,
    root_identity: Option<&str>,
    base: Option<&str>,
    source: RefreshSource,
    explicit_token: Option<&crate::analysis::cancellation::AnalysisCancellationToken>,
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
            let mut snapshot = run_worktree_check(input, &config, root_identity, base)?;
            snapshot.profile = Some(SessionProfile::from_config(&config));
            return Ok(snapshot);
        }
        let (output, language_view, mut findings_sources) =
            crate::app::check_workspace_with_config_typed(input, &config)
                .map_err(|error| check_failure(&error, root, base, RefreshSource::Committed))?;
        // The seam inventory is gathered once inside this bounded attempt and
        // feeds both consumers: the shared repair validator that decides each
        // item's repair readiness (#8717) and the repair-card seam bindings
        // (RIPR-SPEC-0215). Readiness is projected before the snapshot identity
        // is computed, so the identity binds the admission decision.
        // A committed refresh reads `HEAD` content for a dirty tracked file.
        // Those bytes are not the file on disk, so a later read has nothing to
        // compare the file with: drop it, and the item reads `not_checked`
        // instead of a refusal that no refresh of the same source would clear.
        let mut preview_sources = findings_sources.take_preview_sources();
        preview_sources.retain_matching(|relative| {
            crate::bounded_input::read_repository_file_bytes(Path::new(root).join(relative)).ok()
        });
        #[cfg(test)]
        after_worktree_findings_hook::run();
        let inventory = super::repair_card::gather_seam_inventory(root, &config, &output.findings)?;
        // A committed refresh reads committed content for the findings but live
        // files for the inventory (#7357); only the shared custody owner may
        // say they agree.
        if let Some(reason) =
            committed_over_uncommitted_refusal(&output, &findings_sources, &inventory, || {
                dirty_rust_routed_paths(Path::new(root), &inventory, git_timeout)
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
            snapshot.preview_sources = preview_sources;
            snapshot.profile = Some(SessionProfile::from_config(&config));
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
        snapshot.profile = Some(SessionProfile::from_config(&config));
        // Bind the repair-card producers inside the same bounded attempt, after
        // the shared check authority completed: the snapshot commits complete —
        // items, findings, head, and card seams — or not at all (RIPR-SPEC-0215).
        // The card producers consume the same resolved workspace configuration
        // as the findings (#6825 review), so one committed snapshot cannot
        // disagree with itself across the two producers.
        super::repair_card::bind_snapshot_card_producers(root, inventory, &mut snapshot)?;
        snapshot.preview_sources = preview_sources;
        if output.findings.iter().any(|finding| {
            (finding.language == Some(crate::domain::LanguageId::Python)
                && finding.canonical_gap.is_some())
                || (matches!(
                    finding.language,
                    Some(
                        crate::domain::LanguageId::TypeScript
                            | crate::domain::LanguageId::JavaScript
                    )
                ) && crate::app::gap_bound_repair::startable_typescript_gap_record(finding)
                    .is_some())
        }) {
            snapshot.gap_repair_output = Some(output);
        }
        Ok(snapshot)
    };
    let attempt = || {
        attempt().map(|mut snapshot| {
            super::repair::record_uncompared_sources(Path::new(root), &mut snapshot);
            snapshot
        })
    };
    use crate::analysis::cancellation::{
        self, AnalysisAbortKind, AnalysisCancellation, AnalysisCancellationToken,
    };
    #[cfg(unix)]
    let interrupted = crate::cli::interrupt::server_interrupt_flag();
    #[cfg(unix)]
    let own_token = match (explicit_token, &interrupted) {
        (None, Some(interrupted)) => Some(AnalysisCancellationToken::with_server_interrupt(
            interrupted.clone(),
        )),
        _ => None,
    };
    #[cfg(not(unix))]
    let own_token: Option<AnalysisCancellationToken> = None;
    // Whichever stage first meets a vanished root (#20434), the answer is the
    // restart route, not that stage's retry; an attempt that finished without
    // meeting it is refused the same way (#21582).
    let had_git_entry = root_git_entry(root);
    let attempt = || settle_against_root(root, had_git_entry, attempt());
    let Some(token) = explicit_token.or(own_token.as_ref()) else {
        return attempt();
    };
    let cancelled = || {
        check_failure(
            &AnalysisCancellation {
                kind: AnalysisAbortKind::Cancelled,
            }
            .into(),
            root,
            base,
            source,
        )
    };
    // A cancel during the default-source probe (#20782) comes before the
    // attempt starts. Run under a spent token, its first Git call fails and
    // the failure names a missing base instead of the cancel.
    let result = if token.abort_kind() == Some(AnalysisAbortKind::Cancelled) {
        Err(cancelled())
    } else {
        cancellation::with_token(token, attempt)
    };
    // This exchange is the terminal boundary. A signal observed even after
    // the final child/checkpoint refuses success; a later signal remains
    // pending for the next attempt. Preserve a prior diagnostic on errors.
    #[cfg(unix)]
    let result = match &interrupted {
        Some(interrupted) => {
            crate::cli::interrupt::settle_server_attempt(interrupted, result, cancelled)
        }
        None => result,
    };
    // A cancel the transport recorded after the last checkpoint also refuses
    // success (#18022): the client asked for the attempt not to commit.
    match (result, token.abort_kind()) {
        (Ok(_), Some(AnalysisAbortKind::Cancelled)) => Err(cancelled()),
        (result, _) => result,
    }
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
    let (output, language_view, mut findings_sources) =
        crate::app::check_workspace_worktree_with_config_typed(input, config)
            .map_err(|error| check_failure(&error, &root, base, RefreshSource::Worktree))?;
    // A worktree refresh reads the files on disk, so a file that moved while
    // it ran keeps its consumed digest and the next read refuses it.
    let preview_sources = findings_sources.take_preview_sources();
    #[cfg(test)]
    after_worktree_findings_hook::run();
    // An inventory failure must not drop findings the producer already
    // computed: it degrades to a withheld custody carrying the cause.
    let custody = super::repair_card::gather_seam_inventory(&root, config, &output.findings)
        .map_err(|failure| {
            // A vanished root fails the attempt: nothing can be read after it.
            if crate::analysis::cancellation::current_abort_kind().is_some() || root_is_gone(&root)
            {
                Err(failure)
            } else {
                Ok(failure)
            }
        });
    // A cancelled attempt still fails; any other inventory failure degrades.
    let custody = match custody {
        Err(Err(failure)) => return Err(failure),
        Err(Ok(failure)) => Err(CustodyMiss {
            reason: format!(
                "the seam inventory could not be gathered ({}): {}",
                failure.code, failure.detail
            ),
            source_moved: super::repair_card::inventory_gather_failure_source_moved(&failure),
        }),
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
            snapshot.preview_sources = preview_sources;
            return Ok(snapshot);
        }
        Err(CustodyMiss {
            reason,
            source_moved,
        }) => {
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
                SourceCustody::NotEstablished {
                    reason,
                    source_moved,
                },
            )?
        }
    };
    snapshot.base = base.map(str::to_string);
    snapshot.language_view = language_view;
    snapshot.preview_sources = preview_sources;
    Ok(snapshot)
}

/// Why a worktree refresh did not establish custody, and whether the cause is
/// the saved source (or `HEAD`) changing while the refresh ran.
struct CustodyMiss {
    reason: String,
    source_moved: bool,
}

/// Compare what the findings producer and the seam inventory consumed.
/// `Ok` carries the established commitment; `Err` names why custody is not
/// established. Withholding is the default: nothing here upgrades weaker
/// evidence.
fn worktree_custody(
    output: &crate::app::CheckOutput,
    findings_sources: &crate::analysis::consumed_source::ConsumedRustSources,
    inventory: &super::repair_card::SeamInventory,
) -> Result<String, CustodyMiss> {
    use crate::analysis::consumed_source::CustodyRefusal;
    if output.findings.is_empty() {
        return Err(CustodyMiss {
            reason:
                "the refresh produced no findings, so no consumed-source claim was needed or bound"
                    .to_string(),
            source_moved: false,
        });
    }
    // The card binds the head the inventory resolved; the producer observed
    // its own. A head the producer did not observe, or one that moved between
    // the two, cannot be called coherent.
    let producer_head = output
        .analyzed_revisions
        .as_ref()
        .and_then(|revisions| revisions.head_commit.as_deref());
    if producer_head != Some(inventory.repository_head.as_str()) {
        return Err(CustodyMiss {
            reason: "the repository head the findings producer observed does not match the head the seam inventory bound, or was not observed"
                .to_string(),
            // An observed head that differs moved during the refresh; an
            // unobserved one is a missing fact, not a race.
            source_moved: producer_head.is_some(),
        });
    }
    crate::analysis::consumed_source::ConsumedRustSources::establish_agreement(
        findings_sources,
        &inventory.consumed_sources,
    )
    .map(|commitment| commitment.as_str().to_string())
    .map_err(|refusal| CustodyMiss {
        reason: refusal.describe(),
        source_moved: matches!(refusal, CustodyRefusal::Moved(_)),
    })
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
/// the inventory reads them, and the committed findings do not (#21936). A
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
/// same committed-source probe the committed findings producer uses, and every
/// other path the live-file `inventory` read that `HEAD` does not hold.
///
/// `git_timeout` is the deadline `run_check` already resolved for the findings
/// producer, so the probe and the check run under one value (#14386).
fn dirty_rust_routed_paths(
    root: &Path,
    inventory: &super::repair_card::SeamInventory,
    git_timeout: Option<std::time::Duration>,
) -> Result<Vec<String>, String> {
    use crate::analysis::committed_source::{absent_at_head, with_overlay};
    let overlay = crate::analysis::committed_source::probe(root, git_timeout)
        .map_err(|error| error.to_string())?;
    let Some(overlay) = overlay else {
        return Ok(Vec::new());
    };
    let mut paths = overlay.dirty_source_paths();
    paths.extend(overlay.untracked_source_paths());
    // An ignored file or one in a nested repository counts only when the
    // inventory read it, so an ignored tree discovery skips withholds nothing.
    let read = inventory.consumed_sources.observed_paths();
    with_overlay(Some(Arc::new(overlay)), || {
        let uncommitted = read.filter(|path| absent_at_head(&root.join(path)));
        paths.extend(uncommitted.map(|path| path.to_string_lossy().replace('\\', "/")));
    });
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
#[path = "workspace/after_worktree_findings_hook_tests.rs"]
pub(crate) mod after_worktree_findings_hook;

/// Why a saved tracked-worktree snapshot carries no repair readiness or
/// repair card when its source custody is not established (#7357).
pub(crate) fn worktree_card_withheld_detail(reason: &str) -> String {
    format!(
        "this snapshot analyzed saved tracked-worktree edits, but the findings and the live seam inventory were not shown to have consumed the same Rust source bytes ({reason}), so repair readiness and cards are withheld rather than claimed current. Edits settle by refreshing again; commit the change and run ripr_refresh with source `committed` for committed repair cards"
    )
}

fn head_is_unborn(root: &Path) -> bool {
    matches!(
        crate::analysis::probe_head_ref_state(root, mcp_git_timeout().ok().flatten()),
        crate::analysis::HeadRefState::Unborn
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
        _ if root_is_gone(root) => RESTART_ROOT_GONE_RECOVERY.to_string(),
        // With no commit there is no branch, tag or commit to name as `base`
        // (#20434). The shared HEAD probe decides; `HEAD` with the worktree
        // source is the first-commit route the detail prints for the CLI.
        ("base_unresolvable", _) if head_is_unborn(root) => unborn_head_recovery(root),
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
        // refusal keeps its own recovery. The diff guard carries typed facts through wrappers;
        // the shallow-history diagnosis still uses the loader's text contract.
        //
        // The named diff-scope guard is deterministic for this base: the same
        // call hits the same limit. Every `diff_scope_oversized` limit is
        // parsed as a positive integer, so the only lever besides a nearer
        // base is a higher limit.
        (crate::core_error::ANALYSIS_FAILED_IDENTITY, _) if error.is_diff_scope_oversized() => {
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
        // The default base can resolve while `HEAD` does not (an orphan
        // branch beside `main`): that failure is untyped, and the same call
        // reproduces it, so the shared HEAD probe routes it too.
        // A cancelled attempt was not failing for this reason, and the staged
        // call itself already is the route: both keep the plain retry.
        (crate::core_error::ANALYSIS_FAILED_IDENTITY, _)
            if !error.is_analysis_cancelled()
                && !(base == Some("HEAD") && source == RefreshSource::Worktree)
                && head_is_unborn(root) =>
        {
            unborn_head_recovery(root)
        }
        _ => check_retry_recovery(root, base, source),
    };
    AttemptFailure::new(CODE_ANALYSIS_FAILED, detail, recovery)
}

/// The route for a branch with no commit (#20434): the staged files against
/// `HEAD` is the first-commit read the detail prints for the CLI. It is the
/// one step that completes whatever else the repository holds: a first
/// commit, or a checkout of another branch, still needs a default base that
/// resolves, which this failure does not establish.
fn unborn_head_recovery(root: &Path) -> String {
    let (git, place) = git_at(root);
    format!(
        "the current branch has no commit yet, so it has no committed history to compare: stage the files to analyze with `{git} add <path>`{place}, then call ripr_refresh with {}",
        refresh_retry_arguments(Some("HEAD"), RefreshSource::Worktree),
    )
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
mod tests;
