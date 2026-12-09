//! The `tower-lsp-server` `LanguageServer` implementation for the ripr sidecar.
//!
//! [`Backend`] owns client handles, workspace roots, open-document state,
//! refresh and publication barriers, and the config-pull coordinator. It
//! delegates analysis scheduling to `refresh_scheduler`, diagnostic shaping to
//! `diagnostics`, and code actions to `actions`; keep protocol plumbing here
//! and decisions in those owners.

use super::AnalysisStatusNotification;
use super::actions::{code_action_response, disable_retained_analysis_actions, resolve_action};
use super::capabilities::{
    ConfigurationMode, PullDiagnosticAdvertisement, WorkspaceRootResolution,
    initialize_result_for_client, root_from_initialize_params,
    workspace_folder_set_from_initialize_params,
};
use super::client_features::ClientFeatureProfile;
use super::config::{
    LspAnalysisConfig, PushedSettingRejection, pulled_options_or_rejections,
    pulled_rejection_summary, unannounced_pushed_rejections,
};
use super::diagnostics::{
    AnalysisPendingRecovery, DiagnosticBatch, DiagnosticRefreshPlan, DiagnosticResultIdCache,
    WorkspaceDiagnostics, analysis_pending_diagnostics, analysis_pending_withdrawal_diagnostics,
    delivered_diagnostics_for_uri, delivery_omission_diagnostic, diagnostic_refresh_plan,
    empty_scope_marker_payload, is_empty_scope_marker, snapshot_serves_empty_scope_marker,
    take_all_uris, withdrawn_quarantine_diagnostics,
};
use super::hover::{
    NoEvidenceState, UnanalyzedFileCause, classify_unanalyzed_file, unanalyzed_file_hover_route,
};
use super::hover::{
    classified_seam_hover_response, diagnostic_at_position, diagnostic_covers_position,
    diagnostic_hover_response, hover_response_without_evidence, hover_with_analysis_health,
    is_gap_diagnostic, markdown_hover,
};
use super::lens::{LensViewIdentity, code_lens_response, lens_view_identity};
use super::payload_bounds::{
    check_execute_command_arguments, check_initialization_options,
    check_list_actionable_items_params, check_previous_result_ids,
};
use super::progress::{AnalysisProgressEnd, AnalysisProgressPhase, AnalysisProgressTracker};
use super::progress_stages::{STAGE_DRAIN_BUDGET, StageReportBridge, drain_stage_reports};
use super::refresh_scheduler::{
    RefreshAttemptOutcome, RefreshDecision, RefreshReason, RefreshRequest, RefreshScheduler,
    RefreshScope,
};
use super::state::{
    AnalysisAttemptState, AnalysisFailure, AnalysisFailureKind, AnalysisHealth, AnalysisSnapshot,
    CommittedDiagnostics, ConfigPullCoordinator, ConfigPullState, DocumentStalenessReason,
    DocumentState, PullQuarantine, QuarantineLedger, QuarantineTransition, WorkspaceFolderEntry,
    WorkspaceFolderEventRejection, WorkspaceFolderSelection, WorkspaceFolderSet,
    WorkspaceRootAuthority, WorkspaceRootState, content_digest, format_duration,
};
use super::uri::{
    CappedArtifactRead, absolute_join, display_path, file_uri_for_path, file_uris_match,
    path_from_file_uri, path_is_within_root, read_artifact_capped,
};
use super::{
    COLLECT_CONTEXT_COMMAND, COLLECT_EVIDENCE_CONTEXT_COMMAND, COLLECT_RECEIPT_STATUS_COMMAND,
    COLLECT_REPAIR_PACKET_COMMAND, COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND, REFRESH_COMMAND, SHOW_RELATED_TEST_COMMAND,
};
use crate::agent::loop_commands;
use crate::analysis::ClassifiedSeam;
use crate::analysis::cancellation::AnalysisAbortKind;
use crate::config::{
    CONFIG_FILE_NAME, JAVASCRIPT_LED_MANIFESTS, JAVASCRIPT_LED_SOURCE_DIRS, LspDiagnosticProfile,
    PYTHON_PROJECT_MARKERS, PYTHON_SOURCE_DIR_MARKERS, TYPESCRIPT_PROJECT_MARKERS,
    TYPESCRIPT_SOURCE_DIR_MARKERS, TYPESCRIPT_WORKSPACE_CONTAINERS,
    is_detectable_package_source_name, is_detectable_python_source_name,
    is_detectable_typescript_source_name, is_python_excluded_dir_everywhere,
    is_typescript_excluded_dir_everywhere, javascript_led_manifest_name,
    javascript_led_source_dir_marker_name, python_project_marker_name,
    python_source_dir_marker_name, typescript_project_marker_name,
    typescript_source_dir_marker_name,
};
use crate::domain::{StageEvidence, StageState};
use crate::lsp::diagnostic_budget::DiagnosticDeliveryOutcome;
use crate::output::agent_seam_packets::{
    render_agent_gap_record_packet_json, suggested_assertion_for_classified_seam,
    targeted_test_brief_outline_for_classified_seam, validate_agent_gap_record_packet,
};
use crate::output::first_useful_action::DEFAULT_FIRST_USEFUL_ACTION_OUT;
use crate::output::gap_decision_ledger::{
    DEFAULT_GAP_DECISION_LEDGER_OUT, GapRecord, parse_gap_records_json_for_root,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Debounce window for interactive refresh triggers (did_open, did_save,
/// did_close). Rapid saves within this window collapse into a single
/// analysis run instead of canceling and re-queuing on every keystroke.
/// Explicit refresh and config reload bypass the debounce (#1908).
const INTERACTIVE_REFRESH_DEBOUNCE: Duration = Duration::from_millis(200);
/// How long an explicit refresh waits for an announced settings change to
/// apply before it runs under the settings it has (#16548). Long enough for a
/// busy client to answer `workspace/configuration`; short enough that the
/// refresh gesture never looks dead (#8733).
const EXPLICIT_REFRESH_SETTINGS_WAIT: Duration = Duration::from_secs(5);

/// Claims the one in-flight interactive debounce window (#8528).
///
/// `try_acquire` fails when a window is already open: that trigger has
/// already advanced the workspace revision, so it returns without parking a
/// notification slot. The owner drops the claim after the sleep, then reads
/// `workspace_revision` so a folded trigger cannot be sampled into a request
/// that has already chosen its revision.
struct InteractiveDebounceClaim<'a> {
    flag: &'a AtomicBool,
}

impl<'a> InteractiveDebounceClaim<'a> {
    fn try_acquire(flag: &'a AtomicBool) -> Option<Self> {
        if flag.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(Self { flag })
        }
    }
}

impl Drop for InteractiveDebounceClaim<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Upper bound on the optional client disclosures that follow an
/// initialize-time failure commit (#3802). The owning session failure is
/// recorded synchronously first, so a wedged or undriven peer can delay only
/// this advisory `window/logMessage` + status delivery window, never the
/// failure state transition itself. Healthy delivery completes in
/// microseconds; an expired window is recorded on the backend and the
/// failure state is re-disclosed by the next status publication.
const INITIALIZE_FAILURE_DISCLOSURE_BUDGET: Duration = Duration::from_secs(2);

const SAVED_WORKTREE_LIMITS_NOTE: &str = "Static evidence only; staged and unstaged tracked files are analyzed; untracked files remain out of scope until staged or supplied through an explicit diff.";
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tower_lsp_server::jsonrpc::{Error as LspError, Result as LspResult};
use tower_lsp_server::ls_types::notification::{LogTrace, ShowMessage};
use tower_lsp_server::ls_types::{
    CodeAction, CodeActionParams, CodeActionResponse, CodeLens, CodeLensParams, ConfigurationItem,
    Diagnostic, DidChangeConfigurationParams, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWorkspaceFoldersParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentDiagnosticParams,
    DocumentDiagnosticReport, DocumentDiagnosticReportResult, ExecuteCommandParams, FileChangeType,
    FileEvent, Hover, HoverParams, InitializeParams, InitializeResult, InitializedParams, LSPAny,
    LogTraceParams, MessageType, PositionEncodingKind, Registration,
    RelatedFullDocumentDiagnosticReport, RelatedUnchangedDocumentDiagnosticReport,
    ShowMessageParams, TraceValue, UnchangedDocumentDiagnosticReport, Unregistration, Uri,
    WorkspaceDiagnosticParams, WorkspaceDiagnosticReport, WorkspaceDiagnosticReportResult,
    WorkspaceDocumentDiagnosticReport, WorkspaceFullDocumentDiagnosticReport,
    WorkspaceUnchangedDocumentDiagnosticReport,
};
use tower_lsp_server::{Client, LanguageServer};

mod command_handler;
use command_handler::*;

pub(super) struct Backend {
    client: Client,
    /// Test-only fault injection: the next `textDocument/hover` unwinds, so
    /// panic containment is exercised through the real handler.
    #[cfg(test)]
    panic_in_next_hover: AtomicBool,
    /// Test-only fault injection: the next `textDocument/didSave` unwinds, so
    /// notification-path containment runs through the real handler.
    #[cfg(test)]
    panic_in_next_did_save: AtomicBool,
    root: Mutex<PathBuf>,
    workspace_root: Mutex<WorkspaceRootAuthority>,
    workspace_root_epoch: AtomicU64,
    workspace_root_transition: AsyncMutex<()>,
    /// The stored workspace-folder-set identity (#2036, RIPR-SPEC-0139):
    /// `didChangeWorkspaceFolders` deltas apply to this set, and the
    /// optional full-list reconciliation query is a separately versioned
    /// confirmation step bound to the folder-set epoch.
    workspace_folders: Mutex<WorkspaceFolderSet>,
    /// Owns open documents, save digests and the last published
    /// diagnostics (#2941).
    quarantine: QuarantineLedger,
    /// Highest workspace revision a published snapshot analyzed.
    last_published_workspace_revision: AtomicU64,
    analysis_config: Mutex<LspAnalysisConfig>,
    configuration_failure: Mutex<Option<AnalysisFailure>>,
    /// Negotiated session-configuration transport (#2031, RIPR-SPEC-0136).
    configuration_mode: Mutex<ConfigurationMode>,
    /// The immutable typed client-feature profile (#1987, RIPR-SPEC-0143):
    /// parsed exactly once at `initialize` and the one authority for what
    /// the client advertised. The negotiated session fields below are
    /// populated from it; the bounded status projection is rendered from it.
    client_features: Mutex<ClientFeatureProfile>,
    /// Config-pull epoch, lifecycle state, coalescing and scope root (#2942).
    config_pull: ConfigPullCoordinator,
    last_diagnostic_uris: Mutex<BTreeSet<Uri>>,
    /// URIs whose latest push publication is the analysis-pending marker
    /// rather than committed diagnostics (#8732): the first snapshot commit
    /// (or a root/shutdown clear) must retract the marker with the
    /// established empty-clear so the pending state never outlives it.
    pending_push_marker_uris: Mutex<BTreeMap<Uri, String>>,
    /// Payload identity of the pre-snapshot pull marker last served to the
    /// pull client (#14447 review): an attempt transition that leaves the
    /// served marker unchanged sends no `workspace/diagnostic/refresh`. It
    /// folds the failure digest, so a different recorded failure re-pulls
    /// (#15461 review).
    pending_pull_marker_served_recovery: Mutex<Option<String>>,
    latest_analysis: Mutex<Option<Arc<AnalysisSnapshot>>>,
    /// Findings whose gap became `exposed` between the previous committed
    /// snapshot and `latest_analysis` (#13636). Written with the snapshot
    /// commit and cleared whenever the snapshot is dropped.
    resolved_findings: Mutex<Vec<super::resolved_findings::ResolvedFinding>>,
    diagnostic_result_ids: Mutex<Option<Arc<DiagnosticResultIdCache>>>,
    analysis_health: Mutex<AnalysisHealth>,
    pull_diagnostics: Mutex<bool>,
    /// Session-local standard trace level (`$/setTrace`, #2035,
    /// RIPR-SPEC-0137). Volatile observability state only: it never enters
    /// snapshot, input-identity, diagnostic, action, command, status, or
    /// receipt state, and it is never read from refresh or identity paths.
    trace: Mutex<TraceValue>,
    diagnostic_refresh_support: Mutex<bool>,
    /// Negotiated `workspace.codeLens.refreshSupport` (#2032, RIPR-SPEC-0138).
    code_lens_refresh_support: Mutex<bool>,
    /// Set at the start of `initialized`. tower-lsp-server refuses
    /// server->client requests while `initialize` is handled (-32002), so a
    /// lens refresh attempted then only fails; the client requests lenses
    /// itself once the session starts (RIPR-SPEC-0138).
    code_lens_refresh_armed: AtomicBool,
    /// The lens-view identity covered by the last `workspace/codeLens/refresh`
    /// request. Compared per committed snapshot; a request is sent only when
    /// the visible lens view changed. `None` until the first commit.
    last_lens_view_identity: Mutex<Option<LensViewIdentity>>,
    dynamic_file_watch_registration: Mutex<bool>,
    watched_files_relative_pattern_support: AtomicBool,
    /// The diagnostics-input watcher registration (#4896). Those watchers
    /// are anchored at one root, so they are re-registered on every root
    /// transition; the async lock serializes concurrent transitions across
    /// the client round trips.
    diagnostics_input_watch: AsyncMutex<DiagnosticsInputWatch>,
    /// The degradation signature covered by the last `window/logMessage`
    /// component warning (#1997, RIPR-SPEC-0141). Compared per committed
    /// snapshot: a byte-identical repeated degradation warns once, a new
    /// signature warns again, and a cleared signature logs one recovery line.
    last_component_degradation: Mutex<Option<String>>,
    /// The filtered-findings disclosure covered by the last completed
    /// refresh: how many canonical findings the actionable profile withheld.
    /// A repeated identical count discloses once; a changed count discloses
    /// again, and a run with nothing filtered clears the state.
    last_profile_filtered_notice: Mutex<Option<String>>,
    /// #12416: the scope sentence covered by the last deduplicated
    /// empty-scope INFO disclosure. Compared per committed snapshot: a
    /// byte-identical repeated empty scope discloses once, a changed
    /// sentence (new outcome kind or base) discloses again, and a populated
    /// scope clears the state so a later empty scope discloses again.
    /// Mirrors `last_component_degradation`.
    last_scope_outcome: Mutex<Option<String>>,
    /// The snapshot input identity whose pull-side partial-delivery
    /// disclosures have already been logged (#9604 finding 35). Compared per
    /// document pull: repeated pulls of the same committed selection warn
    /// once, like the workspace report dedups, and a new snapshot identity
    /// logs again.
    pull_delivery_disclosure_logged_for: Mutex<Option<String>>,
    /// The failure signature covered by the last generic-client
    /// `window/showMessage` analysis-failure disclosure (#8583). Compared
    /// per status publication: a byte-identical repeated failure shows
    /// once, a changed signature shows again, and a succeeded publication
    /// clears it so a later recurrence shows again. Mirrors
    /// `last_component_degradation`.
    last_analysis_failure_shown: Mutex<Option<String>>,
    /// The unresolvable-base failure that withdraws the retained snapshot
    /// (#15312). Set when an attempt ends with `base_unresolvable`; cleared
    /// when an attempt publishes, ends with another failure kind, or the
    /// input context resets. An attempt in flight leaves it latched, so pull
    /// and push agree while a retry runs.
    base_withdrawal: Mutex<Option<AnalysisFailure>>,
    /// Fingerprint of the malformed payload or section in the last pushed
    /// notification (#15312), so a client re-pushing the same malformed
    /// shape is not warned twice. Rejected values need no memory here: the
    /// retained session layer holds them until they are repaired.
    last_pushed_settings_warning: Mutex<Option<u64>>,
    /// Languages whose "adapter not enabled" notice a generic client has
    /// already been shown (#8585). A language is shown once while it stays
    /// unavailable; leaving the set (adapter enabled, or its files no longer
    /// changed) lets a later recurrence show again.
    unavailable_language_notices_shown: Mutex<BTreeSet<String>>,
    /// Set when the bounded disclosure window after an initialize-time
    /// failure commit expired without completing client delivery (#3802).
    /// The owning session failure stays committed; this records the delivery
    /// omission locally instead of dropping it silently. Reflects the most
    /// recent disclosure attempt.
    initialize_failure_disclosure_omitted: AtomicBool,
    refresh_scheduler: Arc<RefreshScheduler>,
    workspace_revision: Mutex<u64>,
    /// One in-flight interactive debounce window (#8528). A trigger that
    /// finds this set returns immediately; the owner sleeps, then drops the
    /// claim before reading the latest workspace revision.
    interactive_debounce_window_open: AtomicBool,
    refresh_idle: Notify,
    #[cfg(test)]
    last_requested_workspace_revision: AtomicU64,
    #[cfg(test)]
    last_requested_config: Mutex<Option<LspAnalysisConfig>>,
    #[cfg(test)]
    last_requested_root: Mutex<Option<(PathBuf, u64)>>,
    /// Liveness bound for one server→client request round-trip (#5278,
    /// `transport_bounds::CLIENT_REQUEST_TIMEOUT`): after the transport read
    /// loop fuses, a client response can never arrive, so an unbounded await
    /// would pin a handler task forever and leave the sidecar alive but
    /// silent. Expiry fails the one request through its ordinary error arm.
    client_request_timeout: Duration,
    /// Set when the session ends (#16091), so a handler waiting on the
    /// client stops waiting for an answer that can no longer arrive.
    session_ended: super::session_end::SessionEnded,
    #[cfg(test)]
    consumed_source_barrier: Mutex<Option<ConsumedSourceBarrier>>,
    #[cfg(test)]
    refresh_publication_barrier: Mutex<Option<RefreshPublicationBarrier>>,
    #[cfg(test)]
    pub(super) pull_capture_barriers: Mutex<Option<PullCaptureBarriers>>,
    pub(super) progress: Arc<AnalysisProgressTracker>,
}

#[cfg(test)]
type PullCaptureBarriers = (Arc<tokio::sync::Barrier>, Arc<tokio::sync::Barrier>);

#[cfg(test)]
type ConsumedSourceBarrierChannels = (
    tokio::sync::oneshot::Receiver<(u64, AnalysisSnapshot)>,
    tokio::sync::oneshot::Sender<()>,
);

#[cfg(test)]
struct ConsumedSourceBarrier {
    reached: tokio::sync::oneshot::Sender<(u64, AnalysisSnapshot)>,
    release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
type RefreshPublicationBarrierChannels = (
    tokio::sync::oneshot::Receiver<u64>,
    tokio::sync::oneshot::Sender<()>,
);

/// Pauses one refresh inside the transition-guarded publication block, after
/// the terminal currentness check passes and before the first publish (#5202).
/// Lets a test hold publication mid-flight (while the refresh owns
/// `workspace_root_transition`) so a concurrent `shutdown` must serialize
/// behind it.
#[cfg(test)]
struct RefreshPublicationBarrier {
    reached: tokio::sync::oneshot::Sender<u64>,
    release: tokio::sync::oneshot::Receiver<()>,
}

/// Registration id of the root-anchored diagnostics-input watchers (#4896).
const DIAGNOSTICS_INPUT_WATCH_ID: &str = "ripr-diagnostics-input-watch";
const REFTABLE_WATCH_ID: &str = "ripr-reftable-watch";

#[derive(Default)]
struct DiagnosticsInputWatch {
    /// Set by `initialized`: the client rejects server->client requests
    /// before it, so initialize-time root transitions must not register.
    armed: bool,
    /// The effective root the registration was last synchronized with.
    synced_root: Option<PathBuf>,
    /// Only acknowledged registrations have an ID to release on a root change.
    ordinary_registered: bool,
    /// The ordinary registration is attempted once per root, as before the
    /// stack watch: a rejecting or silent client must not cost every analysis
    /// attempt another bounded registration round trip.
    ordinary_attempted: bool,
    stack_registered: bool,
    /// An inconclusive probe is retried on the next ordinary analysis attempt.
    primary_reftable: Option<bool>,
    checkout: Option<super::reftable_watch::Checkout>,
}

pub(super) struct RefreshTransaction {
    pub(super) plan: DiagnosticRefreshPlan,
    pub(super) snapshot: AnalysisSnapshot,
    pub(super) previous_diagnostics: CommittedDiagnostics,
    /// The analyzed saved-content identity this transaction would record
    /// for each open document, computed at prepare time from the persisted
    /// bytes the analysis read (#1970). Applied to the document store only
    /// by `commit_refresh_snapshot`, so a superseded or failed transaction
    /// never advances document identities. Publication reads it to decide
    /// quarantine against the identity this snapshot will carry.
    pub(super) pending_analyzed: BTreeMap<Uri, Option<String>>,
    /// Documents that are currently clean but enter quarantine under the
    /// pending identity. They must be withdrawn during publication even when
    /// the plan considers their diagnostics unchanged.
    pub(super) pending_entered: Vec<Uri>,
}

/// Aborts a spawned deadline timer on drop (#1972): the explicit `drop` after
/// the blocking await is the normal path, but if the refresh-worker future is
/// itself dropped mid-await (shutdown, supersede-adjacent paths), the timer
/// task must not outlive the attempt and fire into a dead token later.
struct AbortTimerOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortTimerOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Backend {
    pub(super) fn new(client: Client, root: PathBuf) -> Self {
        Self {
            #[cfg(test)]
            panic_in_next_hover: AtomicBool::new(false),
            #[cfg(test)]
            panic_in_next_did_save: AtomicBool::new(false),
            root: Mutex::new(root.clone()),
            workspace_root: Mutex::new(WorkspaceRootAuthority::unavailable(
                "workspace root authority is awaiting initialization",
            )),
            workspace_root_epoch: AtomicU64::new(0),
            workspace_root_transition: AsyncMutex::new(()),
            workspace_folders: Mutex::new(WorkspaceFolderSet::default()),
            quarantine: QuarantineLedger::default(),
            last_published_workspace_revision: AtomicU64::new(0),
            analysis_config: Mutex::new(LspAnalysisConfig::default()),
            configuration_failure: Mutex::new(None),
            configuration_mode: Mutex::new(ConfigurationMode::InitializationOnly),
            client_features: Mutex::new(ClientFeatureProfile::unsupported()),
            config_pull: ConfigPullCoordinator::default(),
            last_diagnostic_uris: Mutex::new(BTreeSet::new()),
            pending_push_marker_uris: Mutex::new(BTreeMap::new()),
            pending_pull_marker_served_recovery: Mutex::new(None),
            latest_analysis: Mutex::new(None),
            resolved_findings: Mutex::new(Vec::new()),
            diagnostic_result_ids: Mutex::new(None),
            analysis_health: Mutex::new(AnalysisHealth::default()),
            pull_diagnostics: Mutex::new(false),
            trace: Mutex::new(TraceValue::Off),
            diagnostic_refresh_support: Mutex::new(false),
            code_lens_refresh_support: Mutex::new(false),
            code_lens_refresh_armed: AtomicBool::new(false),
            last_lens_view_identity: Mutex::new(None),
            dynamic_file_watch_registration: Mutex::new(false),
            watched_files_relative_pattern_support: AtomicBool::new(false),
            diagnostics_input_watch: AsyncMutex::new(DiagnosticsInputWatch::default()),
            last_component_degradation: Mutex::new(None),
            last_profile_filtered_notice: Mutex::new(None),
            last_scope_outcome: Mutex::new(None),
            pull_delivery_disclosure_logged_for: Mutex::new(None),
            last_analysis_failure_shown: Mutex::new(None),
            base_withdrawal: Mutex::new(None),
            last_pushed_settings_warning: Mutex::new(None),
            unavailable_language_notices_shown: Mutex::new(BTreeSet::new()),
            initialize_failure_disclosure_omitted: AtomicBool::new(false),
            refresh_scheduler: Arc::new(RefreshScheduler::default()),
            workspace_revision: Mutex::new(0),
            interactive_debounce_window_open: AtomicBool::new(false),
            refresh_idle: Notify::new(),
            #[cfg(test)]
            last_requested_workspace_revision: AtomicU64::new(0),
            #[cfg(test)]
            last_requested_config: Mutex::new(None),
            #[cfg(test)]
            last_requested_root: Mutex::new(None),
            client_request_timeout: crate::lsp::transport_bounds::CLIENT_REQUEST_TIMEOUT,
            session_ended: super::session_end::SessionEnded::default(),
            #[cfg(test)]
            consumed_source_barrier: Mutex::new(None),
            #[cfg(test)]
            refresh_publication_barrier: Mutex::new(None),
            #[cfg(test)]
            pull_capture_barriers: Mutex::new(None),
            progress: Arc::new(AnalysisProgressTracker::new(client.clone())),
            client,
        }
    }

    /// Overrides the server→client request liveness bound (#5278). The
    /// in-process composition tests shorten it so the uniform mid-session
    /// exit contract stays fast.
    pub(super) fn with_client_request_timeout(mut self, timeout: Duration) -> Self {
        self.client_request_timeout = timeout;
        self
    }

    /// One bounded server→client request round-trip (#5278). A client that
    /// never answers must not pin this handler task forever: after a framing
    /// violation the transport read loop has fused, so the response can
    /// never arrive. The expiry surfaces as an ordinary request error
    /// (`Internal error` naming the liveness bound) so every call site's
    /// existing failure arm discloses it.
    async fn bounded_client_request<T>(
        &self,
        request: impl std::future::Future<Output = tower_lsp_server::jsonrpc::Result<T>>,
    ) -> tower_lsp_server::jsonrpc::Result<T> {
        let failed = |message: String| tower_lsp_server::jsonrpc::Error {
            code: tower_lsp_server::jsonrpc::ErrorCode::InternalError,
            message: std::borrow::Cow::Owned(message),
            data: None,
        };
        tokio::select! {
            // An answer that already arrived wins over a simultaneous end.
            biased;
            bounded = tokio::time::timeout(self.client_request_timeout, request) => match bounded {
                Ok(result) => result,
                Err(_) => Err(failed(format!(
                    "ripr server-to-client request exceeded its {}s liveness bound; treating the unanswered client as failed (#5278)",
                    self.client_request_timeout.as_secs()
                ))),
            },
            // #16091: after `exit` or the end of input the answer can never
            // arrive; waiting out the bound only keeps the process alive.
            () = self.session_ended.wait() => Err(failed(
                "ripr session ended before the client answered a server-to-client request; the request is abandoned (#16091)".to_string(),
            )),
        }
    }

    /// Run a diagnostic refresh.
    ///
    /// `defer_seam_inventory` controls whether the expensive full-repo seam
    /// inventory is included in this refresh:
    ///
    /// - `true` (interactive path: `did_open`/`did_save`/`did_close`): only
    ///   the fast diff-scoped check runs. The snapshot carries complete findings
    ///   and is marked `seams_deferred` (run_status = `"seams_deferred"`).
    ///   This typically completes in 33ms–11s instead of 336s cold.
    ///
    /// - `false` (explicit `ripr.refresh` wire command): the full seam
    ///   inventory also runs, transitioning the snapshot to `full` (or
    ///   `limited`/`stale`/`cache_limited` per existing rules) with seam
    ///   diagnostics present.
    ///
    /// See RIPR-SPEC-0105 for the design rationale.
    pub(super) async fn refresh_diagnostics(&self, scope: RefreshScope, reason: RefreshReason) {
        // #8732: a push client that has never received diagnostics cannot
        // distinguish "not analyzed yet" or "analysis is paused" from a
        // clean run, so publish the typed pending marker for tracked
        // documents before any blocked/no-snapshot early return. Once a
        // snapshot commits (and no failure is latched) real payloads own
        // the client state and this is a no-op decision-wise.
        if self.configuration_failure().is_some() || self.latest_pull_snapshot().is_none() {
            // #14447: when nothing blocks this refresh, analysis is about to
            // start, so the marker must not tell the user to start it.
            let authority = self.workspace_root_authority();
            let analysis_starting = self.configuration_failure().is_none()
                && authority.effective_root.is_some()
                && authority.allows_analysis();
            self.publish_analysis_pending_push_markers(analysis_starting)
                .await;
        }
        if self.configuration_failure().is_some() {
            return;
        }
        let authority = self.workspace_root_authority();
        let Some(mut root) = authority.effective_root.clone() else {
            return;
        };
        if !authority.allows_analysis() {
            if matches!(
                (&authority.state, scope),
                (WorkspaceRootState::RootChanged, RefreshScope::Full)
            ) {
                self.apply_workspace_root_authority(WorkspaceRootAuthority::selected(root.clone()))
                    .await;
            } else {
                return;
            }
        }
        // Debounce interactive triggers (did_open/did_save/did_close) so
        // rapid saves collapse into one analysis run. Explicit refresh,
        // config reload, and watched-input bypass the debounce (#1908).
        //
        // #8528: park at most one notification handler in this sleep.
        // tower-lsp-server runs four handlers at a time; sleeping in each
        // didOpen filled every slot, stopped stdin reads, and published one
        // status burst per open. A trigger that finds a window already open
        // has already advanced `workspace_revision` and returns immediately.
        // The owner drops the claim after waking, then reads the latest
        // revision so a folded trigger is not sampled into a request that
        // already chose its revision. The scheduler still deduplicates
        // matching active/pending work once a request is issued.
        //
        // The earlier version of this block used a `tokio::select!` arm on
        // `refresh_idle.notified()` to "cancel" when a superseding
        // notification arrived. That arm was dead code for the described
        // race: `notify_waiters` is called when an in-flight analysis
        // finishes and when a root-authority transition completes — not
        // when a new save arrives. The dedup never depended on it.
        // Removed in the post-merge review of #2041.
        let is_interactive = matches!(
            reason,
            RefreshReason::DidOpen | RefreshReason::DidSave | RefreshReason::DidClose
        );
        if is_interactive {
            {
                let Some(_claim) =
                    InteractiveDebounceClaim::try_acquire(&self.interactive_debounce_window_open)
                else {
                    return;
                };
                tokio::time::sleep(INTERACTIVE_REFRESH_DEBOUNCE).await;
                // Re-check preconditions after the debounce window — config or
                // authority may have changed during the wait.
                if self.configuration_failure().is_some() {
                    return;
                }
                let post_authority = self.workspace_root_authority();
                if !post_authority.allows_analysis() {
                    return;
                }
                // #17025: the root sampled before the sleep can be stale. An
                // A -> unavailable -> B change inside the window lands on a
                // selected, analysable B, so the check above passes; the
                // request must then name B, the root its late-sampled
                // authority epoch belongs to, not A. A request pairing A with
                // B's epoch never analyses (the execution guard drops it), but
                // it is the newer submission and can displace B's own refresh.
                let Some(post_root) = post_authority.effective_root else {
                    return;
                };
                root = post_root;
            }
        }
        // Read the session configuration only now, after every await above
        // (the pending-marker publication, the root-authority transition and
        // the interactive debounce). A `workspace/configuration` answer that
        // commits during the debounce schedules its own `config_reload`
        // refresh; a config sampled before the sleep would then reach the
        // scheduler as a newer request carrying the superseded settings and
        // replace that refresh, publishing e.g. the `actionable` profile while
        // status reports the pulled `full` one (#16982). No await separates
        // this read from `refresh_scheduler.request`, so the submitted request
        // carries the configuration current at submission.
        let Some(config) = self.analysis_config() else {
            return;
        };
        let workspace_revision = self.workspace_revision();
        #[cfg(test)]
        self.last_requested_workspace_revision
            .store(workspace_revision, Ordering::Release);
        #[cfg(test)]
        if let Ok(mut last) = self.last_requested_config.lock() {
            *last = Some(config.clone());
        }
        let authority_epoch = self.workspace_root_epoch.load(Ordering::SeqCst);
        #[cfg(test)]
        if let Ok(mut last) = self.last_requested_root.lock() {
            *last = Some((root.clone(), authority_epoch));
        }
        let decision = self.refresh_scheduler.request(
            root,
            config,
            workspace_revision,
            authority_epoch,
            scope,
            reason,
        );
        // Dropping the handle detaches announcement from refresh completion.
        drop(self.emit_progress_for_decision(&decision).await);
        let mut request = match decision {
            RefreshDecision::Start(request) => {
                let request = *request;
                self.mark_attempt_queued(&request);
                self.publish_analysis_status().await;
                request
            }
            RefreshDecision::Queued { generation, .. } => {
                if let Some(request) = self.refresh_scheduler.pending_request(generation) {
                    self.mark_pending_attempt(&request);
                    self.publish_analysis_status().await;
                    // #14526: no inline pull-marker re-serve here. It would
                    // await `workspace/diagnostic/refresh` (bounded only by
                    // the 30s client-request timeout) and hold this handler
                    // despite the answer-once-queued contract below; the
                    // active attempt's loop re-serves on its next transition.
                }
                self.log_refresh_queued(generation).await;
                // #8733: answer once the scheduler has accepted (and
                // deduplicated) the queued request. The old idle-wait held
                // the `ripr.refresh` executeCommand response — and one of
                // the four notification-handler slots for interactive
                // triggers — parked for the entire in-flight analysis, up
                // to the production refresh deadline, so the recovery
                // gesture every failure surface names appeared dead. The
                // queued request still starts when the active attempt
                // finishes; nothing downstream depended on this wait.
                return;
            }
            RefreshDecision::Deduplicated | RefreshDecision::Stopped => return,
        };
        let mut cancellation_guard = RefreshCancellationGuard::new(
            self,
            &self.refresh_scheduler,
            &self.refresh_idle,
            request.clone(),
        );
        // #14447: re-serve the marker only once the cancellation guard is
        // armed, so a handler dropped while the pull client answers the
        // refresh request still finishes the scheduler's active request. The
        // re-serve runs alongside the attempt and is dropped once the attempt
        // ends, so a pull client slow to answer `workspace/diagnostic/refresh`
        // delays neither analysis nor the attempt's outcome handling.
        loop {
            let attempt_started = Instant::now();
            let outcome = {
                let attempt = self.run_refresh_request(&request);
                let marker = self.refresh_pending_marker_surfaces();
                tokio::pin!(attempt, marker);
                tokio::select! {
                    biased;
                    outcome = &mut attempt => outcome,
                    () = &mut marker => attempt.await,
                }
            };
            let attempt_duration = attempt_started.elapsed();
            self.refresh_scheduler
                .record_attempt_outcome(outcome, attempt_duration);
            self.record_health_outcome(&request, outcome);
            self.disclose_deadline_exceeded(&request, outcome).await;
            self.publish_analysis_status().await;
            self.end_progress_for_attempt(&request, outcome).await;
            self.log_refresh_attempt_outcome(outcome, attempt_duration)
                .await;
            let Some(next) = self
                .refresh_scheduler
                .finish(&request, outcome == RefreshAttemptOutcome::Published)
            else {
                cancellation_guard.disarm();
                self.refresh_idle.notify_waiters();
                // #14447: an attempt that ended without a snapshot, with no
                // follow-up request, leaves the marker naming the route that
                // starts analysis again. A follow-up keeps "in progress", so
                // the start route never flashes between handed-off attempts.
                self.refresh_pending_marker_surfaces().await;
                return;
            };
            request = next;
            cancellation_guard.update(request.clone());
            self.progress
                .transition_to_analyzing(request.generation)
                .await;
            self.mark_attempt_running(&request);
            self.publish_analysis_status().await;
        }
    }

    async fn run_refresh_request(&self, request: &RefreshRequest) -> RefreshAttemptOutcome {
        let generation = request.generation;
        self.mark_attempt_running(request);
        self.publish_analysis_status().await;
        self.log_refresh_queued(generation).await;
        if !self.refresh_request_is_current(request) {
            return RefreshAttemptOutcome::NotStarted;
        }
        // An ordinary analysis attempt can recover an inconclusive startup probe.
        // Synchronize before analysis so a subsequent checkout is observable.
        self.sync_diagnostics_input_watch().await;
        let enabled_languages = request.config.repo_config().languages().enabled().to_vec();
        let started = Instant::now();
        self.log_refresh_started(request).await;
        let root = request.root.clone();
        let config = request.config.clone();
        // Snapshot only admitted open paths before the blocking analysis.
        // The Rust adapter still discovers and reads the saved bytes itself;
        // a later document change cannot add paths to this invocation.
        let open_rust_index_paths = self.open_rust_index_paths_for_root(&root);
        let defer_seam_inventory = request.scope.defer_seam_inventory();
        let cancellation = request.cancellation.clone();
        let execution_gate = self.refresh_scheduler.execution_gate();
        let analysis_root = root.clone();
        // Physical deadline (#1972): arm a timer for this attempt. On expiry
        // the attempt's token is cancelled with the named `DeadlineExceeded`
        // kind; the blocking closure exits cooperatively at its checkpoints
        // and the refresh is dropped fail-closed. First-cancel-wins means a
        // deadline cancel loses to an earlier supersede/client cancel. The
        // timer is aborted as soon as the blocking await returns, either way.
        let deadline = request.config.refresh_deadline;
        let deadline_token = request.cancellation.clone();
        let deadline_timer = AbortTimerOnDrop(tokio::spawn(async move {
            tokio::time::sleep(deadline).await;
            deadline_token.cancel(AnalysisAbortKind::DeadlineExceeded);
        }));
        // #4811: bridge the producer-owned stage boundaries onto this
        // attempt's work-done token while the blocking analysis runs. The
        // sink side only queues events; a drain task on the async runtime
        // forwards them as bounded `$/progress` reports. Best-effort: the
        // bridge can never change the analysis result, and the drain budget
        // bounds how long a stalled client may delay result handling.
        let stage_bridge = Arc::new(StageReportBridge::new());
        let stage_drain = {
            let bridge = Arc::clone(&stage_bridge);
            let tracker = Arc::clone(&self.progress);
            tokio::spawn(async move { drain_stage_reports(&bridge, &tracker, generation).await })
        };
        let bridge_for_blocking = Arc::clone(&stage_bridge);
        // One long-lived thread runs every refresh so its allocations stay
        // in one malloc arena (see `analysis_thread`).
        let analysis_thread = self.refresh_scheduler.analysis_thread();
        let diagnostics_result = analysis_thread
            .run(move || {
                let _execution = match execution_gate.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                cancellation
                    .checkpoint()
                    .map_err(|error| error.to_string())?;
                super::diagnostics::workspace_diagnostics_with_config_and_cancellation(
                    &analysis_root,
                    &config,
                    defer_seam_inventory,
                    &cancellation,
                    &open_rust_index_paths,
                    Some(bridge_for_blocking.as_ref() as &dyn crate::app::AnalysisProgressSink),
                )
            })
            .await;
        drop(deadline_timer);
        // The producer has returned: finish the bridge and let the drain
        // task forward everything queued. The drain is bounded: a stalled
        // client may delay, never block, diagnostics handling or the next
        // refresh. Stage reports always precede the outcome-derived end
        // emitted by the refresh loop after this request resolves.
        stage_bridge.finish();
        let _ = stage_drain.await;
        // Defensive final forward under the same budget (the tracker
        // suppresses consecutive duplicates, so a double forward is a
        // no-op). Only runs when the drain task could not cover the queue.
        let progress = &self.progress;
        let _ = tokio::time::timeout(STAGE_DRAIN_BUDGET, async {
            while let Some(event) = stage_bridge.pop() {
                progress.report_stage(generation, event.stage).await;
            }
        })
        .await;
        let diagnostics = match diagnostics_result {
            Ok(Ok(mut diagnostics)) => {
                diagnostics.snapshot.input_identity = Some(request.input_identity.clone());
                diagnostics.snapshot.refresh.snapshot_id =
                    Some(snapshot_id_for_generation(generation));
                diagnostics
                    .snapshot
                    .refresh
                    .record_duration(started.elapsed());
                diagnostics
            }
            Ok(Err(err)) => {
                let cancelled = analysis_error_was_cancellation(&request.cancellation);
                if self.refresh_request_is_current(request) && !cancelled {
                    self.report_refresh_failure_after(
                        request,
                        err.message,
                        started.elapsed(),
                        err.kind,
                    )
                    .await;
                    return RefreshAttemptOutcome::Failed;
                }
                if !cancelled {
                    self.client
                        .log_message(
                            MessageType::WARNING,
                            format!(
                                "ripr analysis error on superseded generation {generation}: {err}"
                            ),
                        )
                        .await;
                }
                return cancellation_outcome(request);
            }
            Err(err) => {
                if self.refresh_request_is_current(request) {
                    self.report_refresh_failure_after(
                        request,
                        format!("analysis task failed: {err}"),
                        started.elapsed(),
                        AnalysisFailureKind::TaskFailure,
                    )
                    .await;
                    return RefreshAttemptOutcome::Failed;
                }
                self.client
                    .log_message(
                        MessageType::WARNING,
                        format!(
                            "ripr analysis task failed on superseded generation {generation}: {err}"
                        ),
                    )
                    .await;
                return cancellation_outcome(request);
            }
        };
        if !self.refresh_request_is_current(request) {
            return cancellation_outcome(request);
        }
        if !workspace_diagnostics_are_root_contained(&root, &diagnostics) {
            self.report_refresh_failure_after(
                request,
                "diagnostic projection escaped the selected workspace root".to_string(),
                started.elapsed(),
                AnalysisFailureKind::RootProjection,
            )
            .await;
            return RefreshAttemptOutcome::Failed;
        }
        #[cfg(test)]
        self.wait_consumed_source_barrier(generation, &diagnostics.snapshot)
            .await;
        let summary = RefreshLogSummary::from_snapshot(
            generation,
            &diagnostics.snapshot,
            self.analysis_config()
                .as_ref()
                .and_then(|config| config.base_ref.as_deref()),
        )
        .with_enabled_languages(&enabled_languages);
        let Some(transaction) = self.prepare_refresh_transaction(diagnostics) else {
            self.report_refresh_failure_after(
                request,
                "diagnostic snapshot was inconsistent with publish batches".to_string(),
                started.elapsed(),
                AnalysisFailureKind::AnalysisError,
            )
            .await;
            return RefreshAttemptOutcome::Failed;
        };
        let RefreshTransaction {
            plan,
            snapshot,
            previous_diagnostics,
            pending_analyzed,
            pending_entered,
        } = transaction;
        // Bounded report at a real phase boundary: analysis produced a
        // consistent snapshot and diagnostic publication is next.
        self.progress.report_publishing(request.generation).await;
        let push_delivery = !self.pull_diagnostics_enabled();
        let published_uri_count = if push_delivery {
            plan.publish_batches.len()
        } else {
            0
        };
        let cleared_uri_count = if push_delivery {
            plan.clear_uris.len()
        } else {
            0
        };
        let unchanged_uri_count = plan.unchanged_uri_count;
        let published_payload_bytes = if push_delivery {
            plan.published_payload_bytes
        } else {
            0
        };
        let suppressed_payload_bytes = if push_delivery {
            plan.suppressed_payload_bytes
        } else {
            plan.published_payload_bytes
                .saturating_add(plan.suppressed_payload_bytes)
        };
        // Serialize the final authority check with root transitions and the
        // diagnostic publication/commit sequence.  An epoch check alone can
        // still race between the check and the first publish; holding this
        // guard makes a transition either complete before this block or wait
        // until the current snapshot has committed.
        let _root_transition = self.workspace_root_transition.lock().await;
        if !self.refresh_request_is_current(request) {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            return cancellation_outcome(request);
        }
        #[cfg(test)]
        self.wait_refresh_publication_barrier(request.generation)
            .await;
        if !self.pull_diagnostics_enabled() {
            // Read the stored delivery selection computed at refresh-transaction
            // prepare time (#1973). The push path no longer evaluates the
            // budget at publish time; it applies the same stored outcome the
            // pull handlers serve. The full budget result is retained: when
            // the budget trims diagnostics, the client is told the
            // publication is partial (bounded omission summary); when the
            // budget itself failed, the unfiltered fallback is named as a
            // partial state instead of passing silently.
            let selection = match &snapshot.delivery_selection {
                Some(selection) => Arc::clone(selection),
                // Defensive only: prepare always computes the selection
                // before publication. Never publish without one.
                None => compute_delivery_selection(&snapshot),
            };
            // Distinguish "budget computation failed" (None → publish
            // everything, no honest budget to apply) from "computation
            // succeeded with an empty selection" (Some(empty) → publish
            // nothing: the budget legitimately dropped every item).
            match &selection.outcome {
                DiagnosticDeliveryOutcome::Applied {
                    result,
                    document_by_canonical_id,
                    ..
                } => {
                    if let Some(disclosure) = push_budget_omission_disclosure(
                        result,
                        &selection.budget,
                        document_by_canonical_id,
                    ) {
                        self.client
                            .log_message(MessageType::WARNING, disclosure)
                            .await;
                    }
                    if result.selected.is_empty() && result.total_canonical_items > 0 {
                        // The publish-everything fallback rule fires when the
                        // selection collapses; name it instead of silently
                        // presenting an unenforced delivery as budgeted.
                        self.client
                            .log_message(
                                MessageType::WARNING,
                                push_budget_zero_selection_log_message(result),
                            )
                            .await;
                    }
                }
                DiagnosticDeliveryOutcome::Unavailable { detail, .. } => {
                    self.client
                        .log_message(
                            MessageType::WARNING,
                            push_budget_unavailable_log_message(detail),
                        )
                        .await;
                }
            }

            let document_omissions = selection.document_omissions();
            for batch in &plan.publish_batches {
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction_if_authority_is_current(
                        request,
                        &previous_diagnostics,
                        &plan,
                    )
                    .await;
                    return cancellation_outcome(request);
                }
                // The stored selection is the membership authority: an
                // unavailable budget publishes the batch unfiltered (named by
                // the fallback disclosure); a computed selection is applied
                // strictly, so zero selected means zero published. A
                // document quarantined under this transaction's pending
                // analyzed identity is withdrawn instead (#1970): its
                // saved-state line identity no longer matches the client's
                // buffer.
                let mut diagnostics_to_publish =
                    selection.diagnostics_for_document(batch.uri.as_str(), &batch.diagnostics);
                if let Some(omission) = document_omissions.get(batch.uri.as_str()) {
                    diagnostics_to_publish.push(delivery_omission_diagnostic(omission));
                }
                self.publish_served_diagnostics_for_transaction(
                    &batch.uri,
                    diagnostics_to_publish,
                    &pending_analyzed,
                )
                .await;
            }
            for uri in &plan.clear_uris {
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction(&previous_diagnostics, &plan)
                        .await;
                    return cancellation_outcome(request);
                }
                self.publish_diagnostics(uri.clone(), Vec::new(), Self::clear_version())
                    .await;
            }
            // Documents that enter quarantine under this transaction's
            // pending identity are withdrawn even when the plan considers
            // their diagnostics unchanged: the analyzed saved content moved
            // under them. Their withdrawal is disclosed directly — the
            // quarantine episode only exists once the snapshot commits, and
            // the commit marks these URIs as already disclosed.
            for uri in &pending_entered {
                if plan
                    .publish_batches
                    .iter()
                    .any(|batch| file_uris_match(&batch.uri, uri))
                {
                    continue;
                }
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction_if_authority_is_current(
                        request,
                        &previous_diagnostics,
                        &plan,
                    )
                    .await;
                    return cancellation_outcome(request);
                }
                // One projection couples the disclosure decision to the
                // bound version (#1747). Unknown buffer authority binds no
                // version: the recorded version tags text the server
                // cannot trust (#1746 rejection).
                let (pending_quarantine, raw_version) = self
                    .with_document_state(uri, |state| {
                        let pending = quarantine_for_pending_from_state(state, &pending_analyzed);
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (pending, version)
                    })
                    .unwrap_or((None, None));
                let pending_quarantine = self.disclosed_quarantine(pending_quarantine);
                if !snapshot.served_diagnostics_for_uri(uri).is_empty()
                    && let Some((path, reason)) = pending_quarantine.as_ref()
                {
                    self.client
                        .log_message(
                            MessageType::WARNING,
                            quarantine_withdrawal_log_message(path, *reason),
                        )
                        .await;
                }
                let version = self.negotiated_version(raw_version);
                let items = pending_quarantine
                    .as_ref()
                    .map(|(_, reason)| withdrawn_quarantine_diagnostics(*reason))
                    .unwrap_or_default();
                self.publish_diagnostics(uri.clone(), items, version).await;
            }
        }
        if !self.refresh_request_is_current(request) {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            return cancellation_outcome(request);
        }
        // Compute the lens-view identity from the completed snapshot before
        // the commit consumes it; the refresh request below compares it
        // against the last requested view (#2032, RIPR-SPEC-0138).
        let lens_view = lens_view_identity(&snapshot);
        // Retain the typed component outcomes for the deduplicated
        // degradation warning emitted after a successful commit (#1997).
        let component_outcomes = snapshot.component_outcomes.clone();
        // Retain the profile-filtered disclosure inputs for after the commit:
        // how many canonical findings the diagnostic profile withholds, on a
        // run whose status is otherwise complete.
        let profile_filtered = (
            snapshot.diagnostic_profile,
            super::diagnostics::profile_filtered_finding_count(
                &snapshot.findings,
                snapshot.diagnostic_profile,
            ),
            workspace_status_run_status(&snapshot),
        );
        // #13441: the empty-scope marker payload of the snapshot being
        // replaced, compared with the new one after commit. A payload change
        // (different base or empty-scope cause) is a marker-state change too.
        let previous_marker = self
            .latest_pull_snapshot()
            .and_then(|(previous, _)| empty_scope_marker_payload(&previous));
        let previous_marked = previous_marker.is_some();
        let new_marker = empty_scope_marker_payload(&snapshot);
        let marker_state_changed = previous_marker != new_marker;
        let Some(quarantine_edges) =
            self.commit_refresh_snapshot(snapshot, &plan, &pending_analyzed, &pending_entered)
        else {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            self.report_refresh_failure_after(
                request,
                "could not commit the completed diagnostic snapshot".to_string(),
                started.elapsed(),
                AnalysisFailureKind::SnapshotCommitFailure,
            )
            .await;
            return RefreshAttemptOutcome::Failed;
        };
        // #8732: retract every analysis-pending marker published to a push
        // client while no snapshot existed (or a blocking failure was
        // latched). A URI the commit just published real payloads for is
        // already reconciled, and a URI the plan cleared is already emptied;
        // every other tracked marker URI is re-served from the committed
        // baseline — the established empty-clear retraction when the
        // document has no findings, so the pending state never outlives the
        // first real snapshot.
        let mut retracted = BTreeSet::<Uri>::new();
        if !self.pull_diagnostics_enabled() {
            let published: BTreeSet<&Uri> = plan
                .publish_batches
                .iter()
                .map(|batch| &batch.uri)
                .collect();
            let cleared: BTreeSet<&Uri> = plan.clear_uris.iter().collect();
            for uri in self.take_pending_push_marker_uris() {
                if published.contains(&&uri) || cleared.contains(&&uri) {
                    continue;
                }
                retracted.insert(uri.clone());
                // Mirror the transaction publisher's quarantine projection
                // (#1970, review of #8732): a quarantined document's buffer
                // moved under the saved-state line identity, so it receives
                // the quarantine marker, never the committed findings — the
                // plan above compared raw batches against the committed
                // baseline and cannot know the client's view was a pending
                // marker all along.
                let (quarantine, raw_version) = self
                    .with_document_state(&uri, |state| {
                        let quarantine = quarantine_from_state(state);
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (quarantine, version)
                    })
                    .unwrap_or((None, None));
                if let Some((_, reason)) = self.disclosed_quarantine(quarantine) {
                    let version = self.negotiated_version(raw_version);
                    self.publish_diagnostics(
                        uri,
                        withdrawn_quarantine_diagnostics(reason),
                        version,
                    )
                    .await;
                    continue;
                }
                let diagnostics = self.committed_served_diagnostics_for_uri(&uri);
                let version = if diagnostics.is_empty() {
                    Self::clear_version()
                } else {
                    self.negotiated_version(raw_version)
                };
                self.publish_diagnostics(uri, diagnostics, version).await;
            }
        }
        // #13441: the empty-scope marker is served, not stored, so the plan
        // above never touches an open document that gained or lost it. When
        // the marker state changed, re-serve every other open document from
        // the committed snapshot (a cleared URI gets its unversioned clear
        // first, then the marker): the marker appears on a clean tree and is
        // withdrawn when real rows appear. An unchanged state publishes
        // nothing, so refreshes stay de-duplicated.
        if marker_state_changed
            && !self.pull_diagnostics_enabled()
            && let Some(committed) = self.latest_analysis.lock().ok().and_then(|g| g.clone())
        {
            let omissions = committed
                .delivery_selection
                .as_ref()
                .map(|selection| selection.document_omissions())
                .unwrap_or_default();
            let uris = self
                .quarantine
                .documents
                .lock()
                .map(|documents| documents.documents.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            for uri in uris {
                if plan
                    .publish_batches
                    .iter()
                    .any(|batch| file_uris_match(&batch.uri, &uri))
                    || retracted.contains(&uri)
                {
                    continue;
                }
                // One projection of the document state, as in the retraction
                // loop above: the quarantine decision and the bound version
                // come from the same lock hold.
                let (quarantined, raw_version) = self
                    .with_document_state(&uri, |state| {
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (quarantine_from_state(state).is_some(), version)
                    })
                    .unwrap_or((false, None));
                if quarantined {
                    // A quarantined document holds no served rows, but it may
                    // still show the earlier snapshot's marker: clear it when
                    // the marker is withdrawn so it is not a stale all-clear,
                    // and refresh its text when the marker payload changed.
                    if previous_marked {
                        let items = delivered_diagnostics_for_uri(&committed, &uri, &omissions);
                        let version = if items.is_empty() {
                            Self::clear_version()
                        } else {
                            self.negotiated_version(raw_version)
                        };
                        self.publish_diagnostics(uri.clone(), items, version).await;
                    }
                    continue;
                }
                let items = delivered_diagnostics_for_uri(&committed, &uri, &omissions);
                let version = if items.is_empty() {
                    Self::clear_version()
                } else {
                    self.negotiated_version(raw_version)
                };
                self.publish_diagnostics(uri.clone(), items.clone(), version)
                    .await;
                self.set_last_diagnostics_for_uri(&uri, items);
            }
        }
        // Release the transition guard now that the terminal check, publish,
        // and commit are done. Everything below is post-commit disclosure:
        // log notifications plus `workspace/diagnostic/refresh` and code-lens
        // refresh client round-trips that wait for a client response. Holding
        // the guard across those round-trips would let an unresponsive client
        // stall shutdown (which must acquire this guard to reach
        // `refresh_scheduler.stop()` and the terminal clear) (#5202).
        drop(_root_transition);
        // Disclose lifted quarantines symmetrically (#1970): the fresh
        // publication (push) or the next pull re-serves the document against
        // the newly analyzed saved content.
        for (uri, was_disclosed) in &quarantine_edges.exited {
            if *was_disclosed && let Some(path) = self.document_path_for_uri(uri) {
                self.client
                    .log_message(MessageType::INFO, quarantine_restored_log_message(&path))
                    .await;
            }
        }
        if self.pull_diagnostics_enabled()
            && self.diagnostic_refresh_support_enabled()
            && let Err(error) = self
                .bounded_client_request(self.client.workspace_diagnostic_refresh())
                .await
        {
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!("pull diagnostic refresh request failed: {error}"),
                )
                .await;
        }
        self.request_code_lens_refresh_if_view_changed(lens_view)
            .await;
        self.log_component_degradations(&component_outcomes).await;
        self.log_profile_filtered_findings(profile_filtered).await;
        self.disclose_unavailable_languages_to_generic_client()
            .await;
        self.log_refresh_completed(
            &summary,
            published_uri_count,
            unchanged_uri_count,
            cleared_uri_count,
            published_payload_bytes,
            suppressed_payload_bytes,
        )
        .await;
        // #12416: the not-all-clear empty-scope sentence rides after the
        // counter line it explains, deduplicated per distinct scope sentence.
        self.log_scope_outcome_disclosure(&summary).await;
        RefreshAttemptOutcome::Published
    }

    fn invalidate_rust_index_key(&self, uri: &Uri) {
        if let Ok(mut documents) = self.quarantine.documents.lock() {
            documents.invalidate_rust_index_key(uri);
        }
    }

    fn invalidate_rust_index_keys_for_events(&self, changes: &[FileEvent]) {
        if let Ok(mut documents) = self.quarantine.documents.lock() {
            for event in changes {
                documents.invalidate_rust_index_keys_under(&event.uri);
            }
        }
    }

    pub(super) fn open_rust_index_paths_for_root(
        &self,
        root: &Path,
    ) -> std::collections::BTreeSet<PathBuf> {
        let Ok(mut documents) = self.quarantine.documents.lock() else {
            return Default::default();
        };
        documents.open_rust_index_paths(root)
    }

    pub(super) async fn report_refresh_failure_after(
        &self,
        request: &RefreshRequest,
        message: String,
        duration: Duration,
        kind: AnalysisFailureKind,
    ) {
        // Record the failure (and drop uncovered save digests) before the
        // client can observe the failure log: a client that re-saves
        // identical bytes in response to that log must not race the
        // invalidation and be deduplicated (#10033).
        self.mark_attempt_failed(request, kind, &message);
        self.client
            .log_message(
                MessageType::WARNING,
                refresh_failed_log_message(&message, duration),
            )
            .await;
        self.publish_analysis_status().await;
    }

    #[cfg(test)]
    pub(super) fn refresh_plan(
        &self,
        mut diagnostics: WorkspaceDiagnostics,
    ) -> Option<DiagnosticRefreshPlan> {
        if diagnostics.snapshot.input_identity.is_none() {
            let config = self.analysis_config().unwrap_or_default();
            diagnostics.snapshot.input_identity = Some(
                super::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
                    diagnostics.snapshot.root.clone(),
                    self.workspace_revision(),
                    &config,
                ),
            );
        }
        let transaction = self.prepare_refresh_transaction(diagnostics)?;
        let RefreshTransaction {
            plan,
            snapshot,
            pending_analyzed,
            pending_entered,
            ..
        } = transaction;
        self.commit_refresh_snapshot(snapshot, &plan, &pending_analyzed, &pending_entered)
            .map(|_| plan)
    }

    #[cfg(test)]
    pub(super) fn initialize_test_workspace_root(&self) {
        let root = self
            .root
            .lock()
            .map(|root| root.clone())
            .unwrap_or_else(|_| PathBuf::from("."));
        self.set_workspace_root_authority(WorkspaceRootAuthority::selected(root));
    }

    #[cfg(test)]
    pub(super) fn install_consumed_source_barrier_for_test(
        &self,
        config: LspAnalysisConfig,
    ) -> Result<ConsumedSourceBarrierChannels, String> {
        self.set_analysis_config(config);
        let (reached, witness) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let mut slot = self
            .consumed_source_barrier
            .lock()
            .map_err(|_poisoned_barrier| "consumed-source barrier lock poisoned".to_string())?;
        if slot.is_some() {
            return Err("consumed-source barrier already installed".to_string());
        }
        *slot = Some(ConsumedSourceBarrier {
            reached,
            release: released,
        });
        Ok((witness, release))
    }

    #[cfg(test)]
    async fn wait_consumed_source_barrier(&self, generation: u64, snapshot: &AnalysisSnapshot) {
        let barrier = self
            .consumed_source_barrier
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(barrier) = barrier {
            let _ = barrier.reached.send((generation, snapshot.clone()));
            let _ = barrier.release.await;
        }
    }

    #[cfg(test)]
    pub(super) fn install_refresh_publication_barrier_for_test(
        &self,
    ) -> Result<RefreshPublicationBarrierChannels, String> {
        let (reached, witness) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let mut slot = self
            .refresh_publication_barrier
            .lock()
            .map_err(|_poisoned_barrier| "refresh-publication barrier lock poisoned".to_string())?;
        if slot.is_some() {
            return Err("refresh-publication barrier already installed".to_string());
        }
        *slot = Some(RefreshPublicationBarrier {
            reached,
            release: released,
        });
        Ok((witness, release))
    }

    #[cfg(test)]
    async fn wait_refresh_publication_barrier(&self, generation: u64) {
        let barrier = self
            .refresh_publication_barrier
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(barrier) = barrier {
            let _ = barrier.reached.send(generation);
            let _ = barrier.release.await;
        }
    }

    pub(super) fn prepare_refresh_transaction(
        &self,
        diagnostics: WorkspaceDiagnostics,
    ) -> Option<RefreshTransaction> {
        let WorkspaceDiagnostics {
            mut snapshot,
            mut batches,
        } = diagnostics;
        if snapshot.refresh.snapshot_id.is_none() {
            snapshot.refresh.snapshot_id = Some("snapshot:legacy".to_string());
        }
        bind_seam_evidence_identity(&mut snapshot, &mut batches);
        snapshot.prepare_diagnostic_uri_index();
        let Ok(last_diagnostics) = self.quarantine.last_diagnostics.lock() else {
            return None;
        };
        if snapshot.diagnostics_by_uri != diagnostics_by_uri_from_batches(&batches) {
            return None;
        }
        // Compute the one delivery selection before any publication (#1973):
        // push publication and both pull handlers read this stored outcome
        // instead of re-evaluating the budget per transport.
        if snapshot.delivery_selection.is_none() {
            snapshot.delivery_selection = Some(compute_delivery_selection(&snapshot));
        }
        let plan = diagnostic_refresh_plan(&last_diagnostics, batches);
        // Rust uses the raw-byte commitments carried by the completed producer,
        // never a reread after analysis. Other languages retain their existing
        // saved-content identity behavior. State advances only at commit.
        let Ok(documents) = self.quarantine.documents.lock() else {
            return None;
        };
        let (pending_analyzed, pending_entered) =
            documents.pending_analyzed_digests(&snapshot.root, &snapshot.rust_consumed_sources);
        drop(documents);
        debug_assert!(snapshot.is_consistent());
        Some(RefreshTransaction {
            plan,
            snapshot,
            // Arc clone of the previous generation plus its sparse overlay.
            previous_diagnostics: last_diagnostics.clone(),
            pending_analyzed,
            pending_entered,
        })
    }

    /// Commit a completed snapshot as the analysis authority. Document
    /// identities advance here and only here (#1970): the pending analyzed
    /// digests computed at prepare time are applied to the document store
    /// atomically with the snapshot commit, so a transaction that is
    /// superseded or fails before this point never leaves document state
    /// ahead of `latest_analysis`. Returns the quarantine edges the
    /// committed identities produced so the caller can disclose lifts;
    /// `None` when the commit could not complete.
    pub(super) fn commit_refresh_snapshot(
        &self,
        mut snapshot: AnalysisSnapshot,
        plan: &DiagnosticRefreshPlan,
        pending_analyzed: &BTreeMap<Uri, Option<String>>,
        pending_entered: &[Uri],
    ) -> Option<super::state::QuarantineEdges> {
        snapshot.input_identity.as_ref()?;
        if !snapshot.diagnostic_uri_index_is_current() {
            snapshot.prepare_diagnostic_uri_index();
        }
        // Final authority guard: a committed snapshot always carries its
        // delivery selection (#1973). The refresh-transaction prepare step
        // already computed it on the real path; this fills snapshots that
        // bypassed prepare so pull never re-evaluates the budget.
        if snapshot.delivery_selection.is_none() {
            snapshot.delivery_selection = Some(compute_delivery_selection(&snapshot));
        }
        let input_identity = snapshot.input_identity_id();
        let snapshot = Arc::new(snapshot);
        let diagnostic_result_ids =
            Arc::new(DiagnosticResultIdCache::for_snapshot(Arc::clone(&snapshot)));
        let Ok(mut last_diagnostic_uris) = self.last_diagnostic_uris.lock() else {
            return None;
        };
        let Ok(mut last_diagnostics) = self.quarantine.last_diagnostics.lock() else {
            return None;
        };
        let Ok(mut latest_analysis) = self.latest_analysis.lock() else {
            return None;
        };
        let Ok(mut stored_result_ids) = self.diagnostic_result_ids.lock() else {
            return None;
        };
        let Ok(mut resolved_findings) = self.resolved_findings.lock() else {
            return None;
        };
        let Ok(mut documents) = self.quarantine.documents.lock() else {
            return None;
        };
        // Advance document identities atomically with the snapshot commit.
        // Entries disclosed during publication keep their disclosed marker
        // so the new episode does not disclose a second time.
        let transitions =
            documents.note_refresh_analyzed(input_identity, pending_analyzed, pending_entered);
        // Quarantined documents keep an empty committed baseline even though
        // the client receives a quarantine marker. When quarantine lifts, the
        // next plan re-publishes the full saved-state set instead of diffing
        // against findings the client was not shown as line-local diagnostics
        // (#1970/#7771). Overlay only the quarantined URIs; the generation
        // itself stays shared with the snapshot (#4998).
        let cleared = snapshot
            .diagnostics_by_uri
            .keys()
            .filter(|uri| {
                documents
                    .state_or_untracked(uri)
                    .is_some_and(|state| state.is_quarantined())
            })
            .cloned()
            .collect::<Vec<_>>();
        drop(documents);
        *last_diagnostics = CommittedDiagnostics::from_generation_with_cleared(
            snapshot.diagnostics_by_uri.clone(),
            cleared,
        );
        *last_diagnostic_uris = plan.current_uris.clone();
        // #13636: name the gaps a saved test now appears to expose, so the
        // editor does not just go quiet when their diagnostics stop.
        *resolved_findings = latest_analysis
            .as_deref()
            .map(|previous| super::resolved_findings::resolved_since(previous, &snapshot))
            .unwrap_or_default();
        *latest_analysis = Some(snapshot);
        *stored_result_ids = Some(diagnostic_result_ids);
        Some(transitions)
    }

    async fn rollback_refresh_transaction(
        &self,
        previous_diagnostics: &CommittedDiagnostics,
        plan: &DiagnosticRefreshPlan,
    ) {
        if self.pull_diagnostics_enabled() {
            return;
        }
        // A stopped scheduler is shutting down: shutdown publishes the
        // terminal empty state itself, so a cancelled refresh must not
        // resurrect the previous diagnostics after that clear (#5202). This
        // single choke point covers every rollback call site, including the
        // mid-clear-loop cancellation that bypasses the authority check.
        if self.refresh_scheduler.is_stopping() {
            return;
        }
        let mut uris = previous_diagnostics.uris();
        uris.extend(plan.current_uris.iter().cloned());
        let previous_selection = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|snapshot| snapshot.as_ref()?.delivery_selection.clone());
        let previous_omissions = previous_selection
            .as_ref()
            .map(|selection| selection.document_omissions())
            .unwrap_or_default();
        for uri in uris {
            let diagnostics = rollback_push_diagnostics(
                &uri,
                previous_diagnostics.get(&uri).unwrap_or(&[]),
                previous_selection.as_deref(),
                previous_omissions.get(uri.as_str()),
                self.document_quarantine(&uri).is_some(),
            );
            // Rollback restores the pre-refresh client state, whose version
            // binding is unknown — the previous diagnostics predate this
            // transaction. Bind no version (fail-closed unknown) rather
            // than sampling a live version the restored content was never
            // analyzed against.
            self.publish_diagnostics(uri, diagnostics, None).await;
        }
    }

    async fn rollback_refresh_transaction_if_authority_is_current(
        &self,
        request: &RefreshRequest,
        previous_diagnostics: &CommittedDiagnostics,
        plan: &DiagnosticRefreshPlan,
    ) {
        if self.refresh_authority_is_unchanged(request) {
            self.rollback_refresh_transaction(previous_diagnostics, plan)
                .await;
        }
    }

    pub(super) fn clear_all_diagnostic_uris(&self) -> Vec<Uri> {
        let Ok(mut last_diagnostic_uris) = self.last_diagnostic_uris.lock() else {
            return Vec::new();
        };
        if let Ok(mut last_diagnostics) = self.quarantine.last_diagnostics.lock() {
            last_diagnostics.clear();
        }
        // #13441: a push client may be showing the served (never tracked)
        // empty-scope marker on open documents; capture that before the
        // snapshot is dropped so the root transition or shutdown retracts it.
        let marker_served = !self.pull_diagnostics_enabled()
            && self
                .latest_analysis
                .lock()
                .ok()
                .and_then(|latest| latest.as_deref().map(snapshot_serves_empty_scope_marker))
                .unwrap_or(false);
        if let Ok(mut latest_analysis) = self.latest_analysis.lock() {
            *latest_analysis = None;
            // Cleared under the snapshot guard (commit lock order), so a
            // status read never pairs no snapshot with stale rows.
            if let Ok(mut resolved_findings) = self.resolved_findings.lock() {
                resolved_findings.clear();
            }
        }
        if let Ok(mut diagnostic_result_ids) = self.diagnostic_result_ids.lock() {
            *diagnostic_result_ids = None;
        }
        // #14447 review: the client's cached report was the snapshot, not a
        // pending marker, so the next pre-snapshot transition re-pulls.
        if let Ok(mut served) = self.pending_pull_marker_served_recovery.lock() {
            *served = None;
        }
        let mut uris = take_all_uris(&mut last_diagnostic_uris);
        if marker_served && let Ok(documents) = self.quarantine.documents.lock() {
            uris.extend(documents.documents.keys().cloned());
        }
        // #8732: a root transition or shutdown must also retract any
        // analysis-pending marker published to a push client while no
        // snapshot existed (or a blocking failure was latched).
        if let Ok(mut pending) = self.pending_push_marker_uris.lock() {
            uris.extend(std::mem::take(&mut *pending).into_keys());
        }
        uris.sort();
        uris.dedup();
        uris
    }

    /// Publish the typed analysis-pending marker to every tracked document
    /// for a push client (#8732): without pull diagnostics, the
    /// pre-analysis and blocked states used to publish nothing, which a
    /// generic editor cannot distinguish from "analysis ran and found
    /// nothing" — the exact ambiguity the pull marker (#7774) already
    /// refuses. The marker reuses the pull recovery routes, so both
    /// transports promise identical recovery, and rides the withdrawal
    /// payload when a committed snapshot is being withdrawn (#8731).
    /// Retraction rides the first snapshot commit (or the root/shutdown
    /// clear) via `pending_push_marker_uris`.
    ///
    /// The publication serializes on the same root-transition guard as
    /// snapshot publication/commit and the terminal clears, and re-reads
    /// the blocking state inside that guard: a commit that landed after
    /// the caller sampled the state owns the client surface, and a late
    /// marker must not overwrite completed diagnostics or resurrect
    /// cleared ones (#8732 review).
    async fn publish_analysis_pending_push_markers(&self, analysis_starting: bool) {
        if self.pull_diagnostics_enabled() {
            return;
        }
        let _transition = self.workspace_root_transition.lock().await;
        let withdrawal = self.retained_evidence_withdrawal();
        let has_snapshot = self.latest_pull_snapshot().is_some();
        if withdrawal.is_none() && has_snapshot {
            return;
        }
        let recovery = Self::push_marker_recovery(
            withdrawal.unwrap_or_else(|| self.analysis_pending_recovery()),
            analysis_starting,
        );
        let withdrawn = has_snapshot;
        let signature = Self::pending_push_marker_signature(&recovery, withdrawn);
        let items = if withdrawn {
            analysis_pending_withdrawal_diagnostics(recovery)
        } else {
            analysis_pending_diagnostics(recovery)
        };
        let uris = self
            .quarantine
            .documents
            .lock()
            .map(|documents| documents.documents.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for uri in uris {
            let raw_version = self
                .with_document_state(&uri, |state| {
                    if state.buffer_authority_unknown {
                        None
                    } else {
                        state.version
                    }
                })
                .flatten();
            let version = self.negotiated_version(raw_version);
            if let Ok(mut pending) = self.pending_push_marker_uris.lock() {
                // Skip the publish when the URI already carries this exact
                // payload signature; update the tracked signature otherwise.
                if pending.get(&uri) == Some(&signature) {
                    continue;
                }
                pending.insert(uri.clone(), signature.clone());
            }
            self.publish_diagnostics(uri, items.clone(), version).await;
        }
    }

    /// Re-serve the pre-snapshot marker after an attempt-state transition
    /// (#14447): push clients get a republish when the route changed, and a
    /// pull client that cached the previous pending result id is asked to
    /// pull again, only when the served recovery route changed. A committed
    /// snapshot owns both surfaces, so nothing is sent once one exists
    /// without a latched failure.
    async fn refresh_pending_marker_surfaces(&self) {
        let withdrawal = self.retained_evidence_withdrawal();
        if self.latest_pull_snapshot().is_some() && withdrawal.is_none() {
            return;
        }
        self.publish_analysis_pending_push_markers(false).await;
        if !(self.pull_diagnostics_enabled() && self.diagnostic_refresh_support_enabled()) {
            return;
        }
        let identity = withdrawal
            .unwrap_or_else(|| self.analysis_pending_recovery())
            .payload_identity();
        let route_unchanged = self
            .pending_pull_marker_served_recovery
            .lock()
            .is_ok_and(|served| served.as_deref() == Some(identity.as_str()));
        if route_unchanged {
            return;
        }
        if let Err(error) = self
            .bounded_client_request(self.client.workspace_diagnostic_refresh())
            .await
        {
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!("pull diagnostic refresh request failed: {error}"),
                )
                .await;
        }
    }

    /// Record the pre-snapshot pull marker route just served (#14447 review).
    fn note_pending_pull_marker_served(&self, recovery: &AnalysisPendingRecovery) {
        if let Ok(mut served) = self.pending_pull_marker_served_recovery.lock() {
            *served = Some(recovery.payload_identity());
        }
    }

    /// Forget the served pending route once committed payloads are served
    /// (#14447 review): the client no longer holds a pending marker, so the
    /// next pending transition must ask it to re-pull.
    fn forget_pending_pull_marker_served(&self) {
        if let Ok(mut served) = self.pending_pull_marker_served_recovery.lock() {
            *served = None;
        }
    }

    fn take_pending_push_marker_uris(&self) -> Vec<Uri> {
        self.pending_push_marker_uris
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending).into_keys().collect())
            .unwrap_or_default()
    }

    /// The route a push marker serves when the caller knows an attempt is
    /// starting: the cold-start route and a recorded failure's route both
    /// give way to "running" (#14447; #15461 review), so a save that retries
    /// a failed attempt never re-sends "fix that cause". Blocked routes win.
    pub(super) fn push_marker_recovery(
        recovery: AnalysisPendingRecovery,
        analysis_starting: bool,
    ) -> AnalysisPendingRecovery {
        match recovery {
            AnalysisPendingRecovery::SaveOrRefresh
            | AnalysisPendingRecovery::AnalysisFailed { .. }
                if analysis_starting =>
            {
                AnalysisPendingRecovery::AnalysisRunning
            }
            recovery => recovery,
        }
    }

    /// Signature of the marker payload a pending URI currently carries
    /// (#8732 review): session restore and repeated blocked-state refreshes
    /// can call the publisher back-to-back for the same URI, and republishing
    /// an identical marker is N² traffic on a large session for zero client
    /// effect. The signature folds in the recovery route and the withdrawn
    /// flag so a genuinely changed marker (for example configuration breaking
    /// after a snapshot committed) still republishes.
    fn pending_push_marker_signature(
        recovery: &AnalysisPendingRecovery,
        withdrawn: bool,
    ) -> String {
        format!("{}:{withdrawn}", recovery.payload_identity())
    }

    #[cfg(test)]
    pub(super) fn next_refresh_generation(&self) -> Option<u64> {
        self.refresh_scheduler.next_generation_for_test()
    }

    #[cfg(test)]
    pub(super) fn install_progress_recorder(&self) -> Arc<super::progress::RecordingSink> {
        let sink = Arc::new(super::progress::RecordingSink::default());
        self.progress.install_recorder(Arc::clone(&sink));
        sink
    }

    /// Cancels every active and pending refresh when the session ends
    /// (`exit` or end of input), without the terminal diagnostics clear that
    /// `shutdown` performs (#11439), and releases handlers waiting on a
    /// server-to-client answer that can no longer arrive (#16091).
    pub(super) fn session_end_hook(&self) -> super::session_end::SessionEndHook {
        let scheduler = Arc::clone(&self.refresh_scheduler);
        let session_ended = self.session_ended.clone();
        Arc::new(move || {
            scheduler.stop();
            session_ended.mark();
        })
    }

    #[cfg(test)]
    pub(super) fn refresh_scheduler_for_test(&self) -> &RefreshScheduler {
        &self.refresh_scheduler
    }

    #[cfg(test)]
    pub(super) fn is_current_refresh_generation(&self, generation: u64) -> bool {
        self.refresh_scheduler.is_current_generation(generation)
    }

    #[cfg(test)]
    pub(super) fn refresh_telemetry_for_test(
        &self,
    ) -> super::refresh_scheduler::RefreshTelemetrySnapshot {
        self.refresh_scheduler.telemetry()
    }

    #[cfg(test)]
    pub(super) fn last_requested_config_for_test(&self) -> Option<LspAnalysisConfig> {
        self.last_requested_config
            .lock()
            .ok()
            .and_then(|last| last.clone())
    }

    #[cfg(test)]
    pub(super) fn last_requested_root_for_test(&self) -> Option<(PathBuf, u64)> {
        self.last_requested_root
            .lock()
            .ok()
            .and_then(|last| last.clone())
    }

    #[cfg(test)]
    pub(super) fn workspace_root_epoch_for_test(&self) -> u64 {
        self.workspace_root_epoch.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(super) fn last_requested_workspace_revision_for_test(&self) -> u64 {
        self.last_requested_workspace_revision
            .load(Ordering::Acquire)
    }

    pub(super) fn workspace_revision(&self) -> u64 {
        self.workspace_revision
            .lock()
            .map(|revision| *revision)
            .unwrap_or(0)
    }

    pub(super) fn advance_workspace_revision(&self) {
        if let Ok(mut revision) = self.workspace_revision.lock() {
            *revision = revision.saturating_add(1);
        }
    }

    fn effective_root(&self) -> Option<PathBuf> {
        self.workspace_root
            .lock()
            .ok()
            .and_then(|authority| authority.effective_root.clone())
    }

    /// Re-anchor the diagnostics-input watchers (#4896) at the current
    /// effective root: a registration left on a previous root would miss
    /// the new root's ledger, branch, and Python presence changes. Callers
    /// must not hold the root transition guard.
    async fn sync_diagnostics_input_watch(&self) {
        let supports_dynamic_registration = self
            .dynamic_file_watch_registration
            .lock()
            .map(|value| *value)
            .unwrap_or(false);
        if !supports_dynamic_registration {
            return;
        }
        let mut watch = self.diagnostics_input_watch.lock().await;
        let root = self.effective_root();
        if !watch.armed {
            return;
        }
        if watch.synced_root != root {
            let removals = [
                (watch.ordinary_registered, DIAGNOSTICS_INPUT_WATCH_ID),
                (watch.stack_registered, REFTABLE_WATCH_ID),
            ]
            .into_iter()
            .filter(|(registered, _)| *registered)
            .map(|(_, id)| Unregistration {
                id: id.to_owned(),
                method: "workspace/didChangeWatchedFiles".to_owned(),
            })
            .collect::<Vec<_>>();
            if !removals.is_empty()
                && let Err(error) = self
                    .bounded_client_request(self.client.unregister_capability(removals))
                    .await
            {
                self.client
                    .log_message(
                        MessageType::WARNING,
                        format!("ripr could not release the previous diagnostics watcher registration: {error}"),
                    )
                    .await;
                return;
            }
            watch.ordinary_registered = false;
            watch.ordinary_attempted = false;
            watch.stack_registered = false;
            watch.primary_reftable = None;
            watch.checkout = None;
            watch.synced_root = root.clone();
        }
        let Some(root) = root else { return };
        let relative = self
            .watched_files_relative_pattern_support
            .load(Ordering::SeqCst);
        if !watch.ordinary_attempted {
            watch.ordinary_attempted = true;
            let watchers = match Self::root_input_watchers(&root, relative) {
                Ok(watchers) => watchers,
                Err(reason) => {
                    self.client
                        .log_message(
                            MessageType::INFO,
                            format!("ripr does not watch root diagnostics or Python presence: {reason}; refresh manually after those change"),
                        )
                        .await;
                    return;
                }
            };
            watch.ordinary_registered = self
                .register_input_watch(DIAGNOSTICS_INPUT_WATCH_ID, watchers)
                .await;
        }
        if watch.stack_registered || watch.primary_reftable == Some(false) {
            return;
        }
        let config = self.analysis_config().unwrap_or_default();
        if watch.primary_reftable.is_none() {
            watch.primary_reftable = super::reftable_watch::primary_stack(&root, &config).await;
        }
        if watch.primary_reftable == Some(true)
            && let Ok(watchers) =
                anchored_input_watchers(&root, relative, [super::reftable_watch::STACK].into_iter())
        {
            let checkout = super::reftable_watch::checkout(root, config).await;
            if self.register_input_watch(REFTABLE_WATCH_ID, watchers).await {
                watch.stack_registered = true;
                watch.checkout = checkout;
            }
        }
    }

    fn root_input_watchers(
        root: &Path,
        relative_pattern_support: bool,
    ) -> Result<Vec<LSPAny>, String> {
        let mut watchers = diagnostics_input_watchers(root, relative_pattern_support)?;
        // #14099: sources the committed snapshot analyzed change outside the
        // editor too. `diagnostics_input_watchers` succeeding means the root
        // is anchorable (a URI, or a glob-safe absolute path).
        let root_uri = relative_pattern_support
            .then(|| file_uri_for_path(root).ok())
            .flatten();
        if root_uri.is_some() || !relative_pattern_support {
            let absolute = crate::output::path::path_display_lossy(root);
            watchers.extend(super::watched_source_drift::committed_source_watchers(
                root_uri.as_ref(),
                absolute.trim_end_matches('/'),
            ));
            // #15988: the detection inputs of packages below the root.
            watchers.extend(nested_package_watchers(
                root_uri.as_ref(),
                absolute.trim_end_matches('/'),
            ));
        }
        Ok(watchers)
    }

    async fn register_input_watch(&self, id: &str, watchers: Vec<LSPAny>) -> bool {
        let registration = Registration {
            id: id.to_owned(),
            method: "workspace/didChangeWatchedFiles".to_string(),
            register_options: Some(serde_json::json!({ "watchers": watchers })),
        };
        match self
            .bounded_client_request(self.client.register_capability(vec![registration]))
            .await
        {
            Ok(()) => true,
            Err(error) => {
                self.client
                    .log_message(
                        MessageType::WARNING,
                        format!("ripr root input watching unavailable: {id}: {error}"),
                    )
                    .await;
                false
            }
        }
    }

    async fn reftable_input_changed(&self, events: &[FileEvent]) -> bool {
        let Some(root) = self.effective_root() else {
            return false;
        };
        if !events.iter().any(|event| {
            path_from_file_uri(&event.uri).is_some_and(|path| {
                path_matches_root_file(&root, &path, super::reftable_watch::STACK)
            })
        }) {
            return false;
        }
        let mut watch = self.diagnostics_input_watch.lock().await;
        if !watch.stack_registered || watch.synced_root.as_ref() != Some(&root) {
            return false;
        }
        let next =
            super::reftable_watch::checkout(root, self.analysis_config().unwrap_or_default()).await;
        // An unreadable identity cannot establish that the checkout stayed put.
        let changed = next.is_none() || next != watch.checkout;
        watch.checkout = next;
        changed
    }

    fn refresh_request_is_current(&self, request: &RefreshRequest) -> bool {
        if !self
            .refresh_scheduler
            .is_current_generation(request.generation)
        {
            return false;
        }
        if self.workspace_root_epoch.load(Ordering::SeqCst) != request.authority_epoch {
            return false;
        }
        let authority = self.workspace_root_authority();
        authority.allows_analysis() && authority.effective_root.as_ref() == Some(&request.root)
    }

    pub(super) fn refresh_authority_is_unchanged(&self, request: &RefreshRequest) -> bool {
        self.workspace_root_epoch.load(Ordering::SeqCst) == request.authority_epoch
    }

    #[cfg(test)]
    pub(super) async fn invalidate_workspace_root_for_test(&self) {
        self.apply_workspace_root_authority(WorkspaceRootAuthority::unavailable(
            "test root transition",
        ))
        .await;
    }

    #[cfg(test)]
    pub(super) fn invalidate_analysis_input_for_test(&self, reason: &str) {
        self.invalidate_analysis_input(reason);
    }

    fn workspace_root_authority(&self) -> WorkspaceRootAuthority {
        self.workspace_root
            .lock()
            .map(|authority| authority.clone())
            .unwrap_or_else(|_| WorkspaceRootAuthority::unavailable("root state unavailable"))
    }

    pub(super) fn analysis_config(&self) -> Option<LspAnalysisConfig> {
        let Ok(config) = self.analysis_config.lock() else {
            return None;
        };
        Some(config.clone())
    }

    fn pull_diagnostics_enabled(&self) -> bool {
        self.pull_diagnostics
            .lock()
            .map(|supported| *supported)
            .unwrap_or(false)
    }

    /// A copy of the negotiated client profile; a poisoned store fails
    /// closed to the unsupported (generic-client) profile.
    fn client_feature_profile(&self) -> ClientFeatureProfile {
        self.client_features
            .lock()
            .map(|features| features.clone())
            .unwrap_or_else(|_| ClientFeatureProfile::unsupported())
    }

    /// Strip unsupported related locations only from the outgoing notification.
    /// Retained evidence and budget selection use the producer's diagnostics.
    async fn publish_diagnostics(
        &self,
        uri: Uri,
        mut diagnostics: Vec<Diagnostic>,
        version: Option<i32>,
    ) {
        let related_supported = self
            .client_features
            .lock()
            .map(|features| features.publish_related_information)
            .unwrap_or(false);
        if !related_supported {
            for diagnostic in &mut diagnostics {
                diagnostic.related_information = None;
            }
        }
        self.client
            .publish_diagnostics(uri, diagnostics, version)
            .await;
    }

    /// Whether the client negotiated `publishDiagnostics` version support
    /// (#1747). Unnegotiated or poisoned stores fail closed to `None`
    /// versions — the previous wire shape.
    fn publish_version_negotiated(&self) -> bool {
        self.client_features
            .lock()
            .map(|features| features.publish_version)
            .unwrap_or(false)
    }

    /// Gate a decision-captured version on the negotiation: `None` unless
    /// the client interprets the version property.
    fn negotiated_version(&self, version: Option<i32>) -> Option<i32> {
        if self.publish_version_negotiated() {
            version
        } else {
            None
        }
    }

    /// Project owned values from one live document-state read under a
    /// single lock hold (#1747). Publish decisions derive both the
    /// quarantine reading and the bound version from this one projection,
    /// so a concurrent edit cannot slip between the decision and the
    /// version sample and make analyzed diagnostics look current. The
    /// closure must not lock (it runs under the documents lock); gate
    /// the projected version on negotiation after it returns.
    fn with_document_state<R>(
        &self,
        uri: &Uri,
        project: impl FnOnce(&DocumentState) -> R,
    ) -> Option<R> {
        self.quarantine
            .documents
            .lock()
            .ok()?
            .state_or_untracked(uri)
            .map(|state| project(&state))
    }

    /// Clears intentionally bind no version (#1747): a clear must apply
    /// unconditionally, and a versioned clear can be discarded as stale
    /// when the document advances (a no-op `didChange` bumps the version
    /// with no quarantine edge and no refresh to follow up). Withdrawals
    /// carry their decision version because ordering against a later
    /// restore matters; clears drop everything.
    fn clear_version() -> Option<i32> {
        None
    }

    fn diagnostic_refresh_support_enabled(&self) -> bool {
        self.diagnostic_refresh_support
            .lock()
            .map(|supported| *supported)
            .unwrap_or(false)
    }

    fn code_lens_refresh_support_enabled(&self) -> bool {
        self.code_lens_refresh_support
            .lock()
            .map(|supported| *supported)
            .unwrap_or(false)
    }

    /// Record `new_identity` as the current lens view and report whether the
    /// visible view changed since the last recorded one (#2032,
    /// RIPR-SPEC-0138). Returns `false` without touching state when the
    /// client did not negotiate refresh support, so an unsupported client
    /// never records or attempts a refresh. The identity comparison is the
    /// coalescing: a byte-identical re-commit reports no change.
    pub(super) fn note_lens_view_for_refresh(&self, new_identity: LensViewIdentity) -> bool {
        if !self.code_lens_refresh_support_enabled() {
            return false;
        }
        match self.last_lens_view_identity.lock() {
            Ok(mut last) => {
                if last.as_ref() == Some(&new_identity) {
                    false
                } else {
                    *last = Some(new_identity);
                    true
                }
            }
            Err(_) => false,
        }
    }

    /// Request one `workspace/codeLens/refresh` after a snapshot commit when
    /// the visible lens view changed (#2032, RIPR-SPEC-0138). Failure is
    /// log-only with no retry (mirrors the pull-diagnostic refresh), and the
    /// request never triggers analysis, refresh scheduling, config reload,
    /// or source access by itself.
    async fn request_code_lens_refresh_if_view_changed(&self, new_identity: LensViewIdentity) {
        if !self.note_lens_view_for_refresh(new_identity) {
            return;
        }
        self.send_code_lens_refresh().await;
    }

    /// Bare `workspace/codeLens/refresh` send with log-only failure, shared
    /// by the view-changed and view-cleared paths. Nothing is sent before
    /// `initialized`: the client would reject the request, and it requests
    /// the current lenses itself once the session starts.
    async fn send_code_lens_refresh(&self) {
        if !self.code_lens_refresh_armed.load(Ordering::SeqCst) {
            return;
        }
        if let Err(error) = self
            .bounded_client_request(self.client.code_lens_refresh())
            .await
        {
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!("code lens refresh request failed: {error}"),
                )
                .await;
        }
    }

    /// Test-only view of the lens-view identity covered by the last refresh
    /// request, so in-process tests can pin gating and change detection.
    #[cfg(test)]
    pub(super) fn last_requested_lens_view_identity(&self) -> Option<LensViewIdentity> {
        self.last_lens_view_identity
            .lock()
            .ok()
            .and_then(|last| last.clone())
    }

    #[cfg(test)]
    async fn pause_after_pull_capture(&self) {
        let barriers = self
            .pull_capture_barriers
            .lock()
            .ok()
            .and_then(|b| b.clone());
        if let Some((captured, resume)) = barriers {
            captured.wait().await;
            resume.wait().await;
        }
    }

    fn latest_pull_snapshot(
        &self,
    ) -> Option<(Arc<AnalysisSnapshot>, Arc<DiagnosticResultIdCache>)> {
        self.with_pull_snapshot(|_| Some(()))
            .map(|(snapshot, ids, ())| (snapshot, ids))
    }

    /// Capture document authority in commit lock order while the chosen snapshot
    /// is still current. Render and send only after the capture releases its locks.
    fn with_pull_snapshot<R>(
        &self,
        capture: impl FnOnce(&AnalysisSnapshot) -> Option<R>,
    ) -> Option<(Arc<AnalysisSnapshot>, Arc<DiagnosticResultIdCache>, R)> {
        let latest_analysis = self.latest_analysis.lock().ok()?;
        let snapshot = latest_analysis.as_ref()?.clone();
        let result_ids = self
            .diagnostic_result_ids
            .lock()
            .ok()?
            .as_ref()
            .filter(|result_ids| result_ids.matches_snapshot(&snapshot))
            .cloned();
        let captured = capture(&snapshot)?;
        drop(latest_analysis);
        let result_ids = result_ids.unwrap_or_else(|| {
            Arc::new(DiagnosticResultIdCache::for_snapshot(Arc::clone(&snapshot)))
        });
        Some((snapshot, result_ids, captured))
    }

    #[cfg(test)]
    pub(super) fn latest_analysis_snapshot(&self) -> Option<AnalysisSnapshot> {
        let Ok(snapshot) = self.latest_analysis.lock() else {
            return None;
        };
        snapshot.as_ref().map(|value| value.as_ref().clone())
    }

    /// Run `f` against the live document store the real `didOpen` /
    /// `didChange` / `didClose` handlers mutate, so a handler-level test can
    /// stage store occupancy or limits without 4,096 notifications (#11666).
    #[cfg(test)]
    pub(super) fn with_documents_for_test<R>(
        &self,
        f: impl FnOnce(&mut super::state::DocumentStore) -> R,
    ) -> Option<R> {
        self.quarantine
            .documents
            .lock()
            .ok()
            .map(|mut documents| f(&mut documents))
    }

    #[cfg(test)]
    pub(super) fn document_state_for_test(&self, uri: &Uri) -> Option<super::state::DocumentState> {
        self.quarantine
            .documents
            .lock()
            .ok()?
            .state_for_uri(uri)
            .cloned()
    }

    #[cfg(test)]
    pub(super) fn last_diagnostics_for_uri_for_test(&self, uri: &Uri) -> Option<Vec<Diagnostic>> {
        self.quarantine
            .last_diagnostics
            .lock()
            .ok()?
            .get(uri)
            .map(<[Diagnostic]>::to_vec)
    }

    #[cfg(test)]
    pub(super) fn last_diagnostics_generation_for_test(
        &self,
    ) -> Option<super::state::DiagnosticsGeneration> {
        self.quarantine
            .last_diagnostics
            .lock()
            .ok()
            .map(|last| last.generation().clone())
    }

    #[cfg(test)]
    pub(super) fn last_diagnostics_overlay_uris_for_test(&self) -> Vec<Uri> {
        self.quarantine
            .last_diagnostics
            .lock()
            .map(|last| last.overlay_uris())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(super) fn last_diagnostics_overlay_clears_uri_for_test(&self, uri: &Uri) -> bool {
        self.quarantine
            .last_diagnostics
            .lock()
            .ok()
            .is_some_and(|last| last.overlay_contains_empty(uri))
    }

    fn analysis_health_snapshot(&self) -> AnalysisHealth {
        self.analysis_health
            .lock()
            .map(|health| health.clone())
            .unwrap_or_default()
    }

    /// Health for answering "is the retained snapshot current right now?".
    /// A changed save (or open/close) advances the workspace revision
    /// immediately, but the attempt is only marked queued after the
    /// interactive debounce sleep and the awaits around it. Until a refresh
    /// for the new revision commits, a `Succeeded` snapshot describes an
    /// older workspace, so it is projected as `Queued` (fail-closed, same
    /// wording as an in-flight refresh) instead of presented as current.
    /// The projection keys on the committed snapshot's saved-workspace
    /// revision, so no scheduling gap can reopen the window; the debounce
    /// flag is kept as a second signal for snapshots without an identity.
    fn analysis_health_for_currentness(&self) -> AnalysisHealth {
        let mut health = self.analysis_health_snapshot();
        if health.state != AnalysisAttemptState::Succeeded || health.snapshot_id.is_none() {
            return health;
        }
        let analyzed_revision = self.latest_analysis.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .and_then(|snapshot| snapshot.input_identity.as_ref())
                .map(|identity| identity.saved_workspace_revision)
        });
        let revision_moved =
            analyzed_revision.is_some_and(|analyzed| analyzed < self.workspace_revision());
        let debounce_open = self
            .interactive_debounce_window_open
            .load(Ordering::Acquire);
        if revision_moved || debounce_open {
            health.state = AnalysisAttemptState::Queued;
        }
        health
    }

    #[cfg(test)]
    pub(super) fn set_interactive_debounce_open_for_test(&self, open: bool) {
        self.interactive_debounce_window_open
            .store(open, Ordering::Release);
    }

    #[cfg(test)]
    pub(super) fn set_pending_attempt_for_test(&self, id: Option<u64>) {
        if let Ok(mut health) = self.analysis_health.lock() {
            health.pending_attempt_id = id;
        }
    }

    #[cfg(test)]
    pub(super) fn set_snapshot_run_status_for_test(&self, run_status: &str) {
        if let Ok(mut health) = self.analysis_health.lock() {
            health.snapshot_run_status = Some(run_status.to_string());
        }
    }

    #[cfg(test)]
    pub(super) fn analysis_attempt_state_for_test(&self) -> AnalysisAttemptState {
        self.analysis_health_snapshot().state
    }

    #[cfg(test)]
    pub(super) fn analysis_failure_for_test(&self) -> Option<AnalysisFailure> {
        self.analysis_health_snapshot().failure
    }

    #[cfg(test)]
    pub(super) fn clear_latest_analysis_for_test(&self) {
        if let Ok(mut latest) = self.latest_analysis.lock() {
            *latest = None;
            if let Ok(mut resolved_findings) = self.resolved_findings.lock() {
                resolved_findings.clear();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn set_analysis_attempt_state_for_test(&self, state: AnalysisAttemptState) {
        if let Ok(mut health) = self.analysis_health.lock() {
            health.attempt_id = Some(2);
            health.state = state;
            health.snapshot_id = Some("snapshot:test".to_string());
            health.last_success_snapshot_id = Some("snapshot:test".to_string());
        }
    }

    #[cfg(test)]
    pub(super) fn set_analysis_attempt_failure_for_test(
        &self,
        kind: AnalysisFailureKind,
        message: &str,
    ) {
        if let Ok(mut health) = self.analysis_health.lock() {
            health.attempt_id = Some(2);
            health.state = AnalysisAttemptState::Failed;
            let failure = AnalysisFailure {
                kind,
                message: bounded_failure_message(message),
            };
            self.latch_base_withdrawal(&failure);
            health.failure = Some(failure);
        }
    }

    #[cfg(test)]
    pub(super) fn mark_attempt_running_for_test(&self, request: &RefreshRequest) {
        self.mark_attempt_running(request);
    }

    #[cfg(test)]
    pub(super) fn reset_analysis_health_for_test(&self) {
        self.reset_health_for_input_change();
    }

    fn effective_health_for_snapshot(
        &self,
        mut health: AnalysisHealth,
        snapshot: &AnalysisSnapshot,
    ) -> AnalysisHealth {
        // `refresh_plan` is also a focused test seam and may be queried before
        // the async refresh loop records its final health event. Do not expose
        // an internally contradictory `latest_analysis != None` plus
        // `run_status = no_snapshot` state during that short handoff.
        if health.snapshot_id.is_none() && health.attempt_id.is_none() {
            let snapshot_id = "snapshot:legacy".to_string();
            health.state = AnalysisAttemptState::Succeeded;
            health.snapshot_id = Some(snapshot_id.clone());
            health.last_success_snapshot_id = Some(snapshot_id);
            health.last_success_at = Some(snapshot.refresh.generated_at);
            health.snapshot_run_status = Some(workspace_status_run_status(snapshot).to_string());
            health.last_success_input_identity = snapshot.input_identity_id();
        }
        health
    }

    /// Emit work-done progress lifecycle events for a scheduler decision
    /// (#1971). Only accepted requests create progress: `Start` begins as
    /// `analyzing`, `Queued` begins as `queued` (and first terminates the
    /// token of the pending generation it replaced, which will never run).
    /// `Deduplicated` and `Stopped` are not accepted work and emit nothing.
    pub(super) async fn emit_progress_for_decision(
        &self,
        decision: &RefreshDecision,
    ) -> Option<tokio::task::JoinHandle<()>> {
        match decision {
            RefreshDecision::Start(request) => self
                .progress
                .begin_detached(request, AnalysisProgressPhase::Analyzing),
            RefreshDecision::Queued {
                generation,
                superseded_pending,
            } => {
                if let Some(superseded) = superseded_pending {
                    self.progress
                        .end(*superseded, AnalysisProgressEnd::Superseded)
                        .await;
                }
                if let Some(request) = self.refresh_scheduler.pending_request(*generation) {
                    self.progress
                        .begin_detached(&request, AnalysisProgressPhase::Queued)
                } else {
                    None
                }
            }
            RefreshDecision::Deduplicated | RefreshDecision::Stopped => None,
        }
    }

    /// Lifecycle tests deliberately wait for the detached task before
    /// exercising later transitions of an already-started token.
    #[cfg(test)]
    pub(super) async fn emit_recorded_progress_for_decision(
        &self,
        decision: &RefreshDecision,
    ) -> Result<(), String> {
        if let Some(announcement) = self.emit_progress_for_decision(decision).await {
            announcement
                .await
                .map_err(|error| format!("progress announcement failed: {error}"))?;
        }
        Ok(())
    }

    /// Terminal end for one attempt, derived from the same outcome and
    /// recorded health as `ripr/analysisStatus`, so the progress end message
    /// agrees with the analysis status surface. The tracker guarantees the
    /// end is emitted exactly once per generation.
    pub(super) async fn end_progress_for_attempt(
        &self,
        request: &RefreshRequest,
        outcome: RefreshAttemptOutcome,
    ) {
        let end = self.progress_end_for(request, outcome);
        self.progress.end(request.generation, end).await;
    }

    pub(super) fn progress_end_for(
        &self,
        request: &RefreshRequest,
        outcome: RefreshAttemptOutcome,
    ) -> AnalysisProgressEnd {
        let health = self.analysis_health_snapshot();
        let health_is_for_request = health.attempt_id == Some(request.generation);
        match outcome {
            RefreshAttemptOutcome::Published => {
                // Agrees with the snapshot run status: `full` completes;
                // every disclosed limited state (`seams_deferred`,
                // `limited`, `cache_limited`, `stale`) ends as limited.
                if health_is_for_request && health.run_status() == "full" {
                    AnalysisProgressEnd::Complete
                } else {
                    // #5003: the disclosed run status stays machine-only on
                    // `ripr/analysisStatus`; the progress end carries no tag.
                    AnalysisProgressEnd::Limited
                }
            }
            RefreshAttemptOutcome::Failed => {
                let kind = if health_is_for_request {
                    health.failure.map(|failure| failure.kind)
                } else {
                    None
                };
                AnalysisProgressEnd::Failed(kind)
            }
            RefreshAttemptOutcome::Cancelled => AnalysisProgressEnd::Cancelled,
            RefreshAttemptOutcome::DeadlineExceeded => AnalysisProgressEnd::DeadlineExceeded,
            RefreshAttemptOutcome::Superseded => AnalysisProgressEnd::Superseded,
            RefreshAttemptOutcome::NotStarted => AnalysisProgressEnd::NotStarted,
        }
    }

    fn mark_attempt_queued(&self, request: &RefreshRequest) {
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.attempt_id = Some(request.generation);
        health.state = AnalysisAttemptState::Queued;
        health.reason = Some(request.reason.as_str().to_string());
        health.requested_scope = Some(request.scope.as_str().to_string());
        health.current_input_identity = Some(request.input_identity_id());
        health.failure = None;
    }

    fn mark_attempt_running(&self, request: &RefreshRequest) {
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.attempt_id = Some(request.generation);
        health.state = AnalysisAttemptState::Running;
        health.reason = Some(request.reason.as_str().to_string());
        health.requested_scope = Some(request.scope.as_str().to_string());
        health.current_input_identity = Some(request.input_identity_id());
        // A prior attempt's failure (including `deadline_exceeded`) is not
        // this attempt's outcome. `mark_attempt_queued` already clears it;
        // the in-loop pending promotion path only calls this method.
        health.failure = None;
        if health.pending_attempt_id == Some(request.generation) {
            health.pending_attempt_id = None;
            health.pending_reason = None;
            health.pending_scope = None;
        }
    }

    fn mark_pending_attempt(&self, request: &RefreshRequest) {
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.pending_attempt_id = Some(request.generation);
        health.pending_reason = Some(request.reason.as_str().to_string());
        health.pending_scope = Some(request.scope.as_str().to_string());
    }

    fn mark_attempt_failed(
        &self,
        request: &RefreshRequest,
        kind: AnalysisFailureKind,
        message: &str,
    ) {
        self.invalidate_uncovered_save_digests();
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.attempt_id = Some(request.generation);
        health.state = AnalysisAttemptState::Failed;
        health.reason = Some(request.reason.as_str().to_string());
        health.requested_scope = Some(request.scope.as_str().to_string());
        let failure = AnalysisFailure {
            kind,
            message: bounded_failure_message(message),
        };
        self.latch_base_withdrawal(&failure);
        health.failure = Some(failure);
    }

    /// Latch or release the #15312 withdrawal for an attempt that ended in
    /// `failure`: only an unresolvable base withdraws the retained snapshot.
    fn latch_base_withdrawal(&self, failure: &AnalysisFailure) {
        if let Ok(mut latched) = self.base_withdrawal.lock() {
            *latched =
                (failure.kind == AnalysisFailureKind::BaseUnresolvable).then(|| failure.clone());
        }
    }

    fn release_base_withdrawal(&self) {
        if let Ok(mut latched) = self.base_withdrawal.lock() {
            *latched = None;
        }
    }

    fn mark_attempt_cancelled(&self, request: &RefreshRequest) {
        // An aborted refresh future never reaches the outcome handler, so
        // drop its uncovered save digests here (#9366).
        self.invalidate_uncovered_save_digests();
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.attempt_id = Some(request.generation);
        health.state = AnalysisAttemptState::Cancelled;
        health.reason = Some(request.reason.as_str().to_string());
        health.requested_scope = Some(request.scope.as_str().to_string());
        health.pending_attempt_id = None;
        health.pending_reason = None;
        health.pending_scope = None;
    }

    pub(super) fn record_health_outcome(
        &self,
        request: &RefreshRequest,
        outcome: RefreshAttemptOutcome,
    ) {
        let Ok(mut health) = self.analysis_health.lock() else {
            return;
        };
        health.attempt_id = Some(request.generation);
        health.reason = Some(request.reason.as_str().to_string());
        health.requested_scope = Some(request.scope.as_str().to_string());
        match outcome {
            RefreshAttemptOutcome::Published => {
                self.last_published_workspace_revision
                    .fetch_max(request.workspace_revision, Ordering::AcqRel);
                health.state = AnalysisAttemptState::Succeeded;
                health.failure = None;
                self.release_base_withdrawal();
                let snapshot_id = snapshot_id_for_generation(request.generation);
                health.snapshot_id = Some(snapshot_id.clone());
                health.last_success_snapshot_id = Some(snapshot_id);
                health.last_success_at =
                    self.latest_analysis.lock().ok().and_then(|snapshot| {
                        snapshot.as_ref().map(|value| value.refresh.generated_at)
                    });
                health.snapshot_run_status = self
                    .latest_analysis
                    .lock()
                    .ok()
                    .and_then(|snapshot| {
                        snapshot
                            .as_ref()
                            .map(|snapshot| workspace_status_run_status(snapshot))
                    })
                    .map(str::to_string);
                health.current_input_identity = Some(request.input_identity_id());
                health.last_success_input_identity =
                    self.latest_analysis.lock().ok().and_then(|snapshot| {
                        snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.input_identity_id())
                    });
            }
            RefreshAttemptOutcome::Failed => {
                // `mark_attempt_failed` records the bounded error and preserves
                // the completed snapshot. Keep that richer state here.
            }
            RefreshAttemptOutcome::Cancelled => {
                self.invalidate_uncovered_save_digests();
                health.state = AnalysisAttemptState::Cancelled;
            }
            // A deadline-expired attempt is a fail-closed dropped refresh
            // (#1972, #5093). Keep `state` on the existing `cancelled`
            // allowlist so fail-closed clients (including VS Code) still parse
            // the payload, and distinguish it from a user or superseded cancel
            // with `failure.kind = deadline_exceeded`.
            RefreshAttemptOutcome::DeadlineExceeded => {
                self.invalidate_uncovered_save_digests();
                health.state = AnalysisAttemptState::Cancelled;
                health.failure = Some(AnalysisFailure {
                    kind: AnalysisFailureKind::DeadlineExceeded,
                    message: bounded_failure_message(&deadline_exceeded_log_message(
                        refresh_deadline_ms(request.config.refresh_deadline),
                    )),
                });
            }
            RefreshAttemptOutcome::Superseded => health.state = AnalysisAttemptState::Superseded,
            RefreshAttemptOutcome::NotStarted => {
                self.invalidate_uncovered_save_digests();
                health.state = AnalysisAttemptState::Stopped;
            }
        }
    }

    /// One bounded `window/logMessage` WARNING on `DeadlineExceeded` (#5093).
    /// Clients without `window.workDoneProgress` never see the progress-end
    /// "analysis deadline exceeded" string; this log names the configured
    /// deadline and the `refreshDeadlineMs` knob. User/superseded cancels
    /// do not emit it.
    pub(super) async fn disclose_deadline_exceeded(
        &self,
        request: &RefreshRequest,
        outcome: RefreshAttemptOutcome,
    ) {
        if outcome != RefreshAttemptOutcome::DeadlineExceeded {
            return;
        }
        let deadline_ms = refresh_deadline_ms(request.config.refresh_deadline);
        self.client
            .log_message(
                MessageType::WARNING,
                deadline_exceeded_log_message(deadline_ms),
            )
            .await;
    }

    async fn publish_analysis_status(&self) {
        let payload = self.analysis_status_payload();
        self.client
            .send_notification::<AnalysisStatusNotification>(payload.clone())
            .await;
        self.disclose_analysis_failure_to_generic_client(&payload)
            .await;
    }

    /// Show a failed analysis to clients without the `riprEditor`
    /// integration (#8583). Generic editors do not render
    /// `ripr/analysisStatus`, so without this a failed run is
    /// indistinguishable from a run that found nothing — the same reason
    /// `disclose_blocked_root` and the config-failure paths use
    /// `window/showMessage` for these clients. The VS Code extension
    /// renders the failure from the status payload itself. One bounded
    /// `window/showMessage` WARNING per distinct failure signature: a
    /// byte-identical repeated failure does not re-show on every refresh,
    /// a changed failure shows once, and a succeeded publication clears
    /// the signature so a later recurrence shows again (transient
    /// queued/running publications between two attempts of the same
    /// failure do not clear it). The text
    /// passes through the same `bounded_failure_message` length and
    /// redaction bound as every other client-visible failure message.
    /// Dedicated disclosures that already showed a failure (initialize
    /// and config reload) record their signature through
    /// `note_analysis_failure_disclosed` so this path does not show it a
    /// second time with different wording.
    async fn disclose_analysis_failure_to_generic_client(&self, payload: &LSPAny) {
        let Some(failure) = payload.get("failure").filter(|failure| !failure.is_null()) else {
            if payload.get("state").and_then(serde_json::Value::as_str)
                == Some(AnalysisAttemptState::Succeeded.as_str())
                && let Ok(mut last) = self.last_analysis_failure_shown.lock()
            {
                *last = None;
            }
            return;
        };
        let (Some(kind), Some(message)) = (
            failure.get("kind").and_then(serde_json::Value::as_str),
            failure.get("message").and_then(serde_json::Value::as_str),
        ) else {
            return;
        };
        let generic_client = self
            .client_features
            .lock()
            .map(|features| features.ripr_editor.is_none())
            .unwrap_or(true);
        if !generic_client {
            return;
        }
        let signature = format!("{kind}:{message}");
        let previous = {
            let Ok(mut last) = self.last_analysis_failure_shown.lock() else {
                return;
            };
            last.replace(signature.clone())
        };
        if previous.as_deref() == Some(signature.as_str()) {
            return;
        }
        // Send through the checked notification path, like
        // `ripr/analysisStatus` itself: `Client::show_message` is
        // unchecked, so a status publication before initialization (or
        // in an in-process context whose client socket is not driven)
        // would block on the client channel instead of being suppressed
        // with the status it discloses.
        self.client
            .send_notification::<ShowMessage>(ShowMessageParams {
                typ: MessageType::WARNING,
                message: analysis_failure_shown_message(message),
            })
            .await;
    }

    /// The committed snapshot's typed unavailable-language rows (#8585):
    /// `(wire language, skipped changed-file count)` in producer order.
    fn unavailable_language_rows(&self) -> Vec<(String, usize)> {
        self.latest_analysis
            .lock()
            .ok()
            .and_then(|snapshot| {
                snapshot.as_ref().map(|value| {
                    value
                        .unavailable_adapter
                        .languages
                        .iter()
                        .map(|row| (row.language.clone(), row.file_count))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// Tell a client without the `riprEditor` integration, once per
    /// language, that changed files of a language whose adapter is not
    /// enabled were not analyzed (#8585). Generic editors do not render
    /// `ripr/analysisStatus`, so without this the per-document
    /// `language_adapter_unavailable` limitation never reaches the user and
    /// the save looks like a clean run. The VS Code extension renders the
    /// same typed `unavailable_languages` rows in its status bar instead.
    /// A language stays quiet while it remains unavailable and shows again
    /// after it has left the set.
    async fn disclose_unavailable_languages_to_generic_client(&self) {
        let generic_client = self
            .client_features
            .lock()
            .map(|features| features.ripr_editor.is_none())
            .unwrap_or(true);
        if !generic_client {
            return;
        }
        let rows = self.unavailable_language_rows();
        let fresh = {
            let Ok(mut shown) = self.unavailable_language_notices_shown.lock() else {
                return;
            };
            let current = rows
                .iter()
                .map(|(language, _)| language.clone())
                .collect::<BTreeSet<_>>();
            let fresh = rows
                .iter()
                .filter(|(language, _)| !shown.contains(language))
                .cloned()
                .collect::<Vec<_>>();
            *shown = current;
            fresh
        };
        for (language, file_count) in fresh {
            self.client
                .send_notification::<ShowMessage>(ShowMessageParams {
                    typ: MessageType::WARNING,
                    message: bounded_failure_message(&unavailable_language_notice(
                        self.analysis_config().as_ref(),
                        &language,
                        file_count,
                    )),
                })
                .await;
        }
    }

    /// Record the current health failure as already disclosed on screen,
    /// so `disclose_analysis_failure_to_generic_client` does not repeat a
    /// failure that a dedicated path (initialize, config reload) showed
    /// with its own wording — or deliberately did not show because the
    /// client renders it from `ripr/analysisStatus` (#8583).
    fn note_analysis_failure_disclosed(&self) {
        let signature = self
            .analysis_health_snapshot()
            .failure
            .map(|failure| format!("{}:{}", failure.kind.as_str(), failure.message));
        if let Ok(mut last) = self.last_analysis_failure_shown.lock() {
            *last = signature;
        }
    }

    /// The selected root to keep when a folder event leaves several folders
    /// (#4459). Helix, and any client that shares one server across
    /// repositories, adds each newly opened repository as a workspace folder;
    /// treating that as ambiguous stopped analysis for the repository the
    /// user was already in. For clients without the `riprEditor`
    /// integration, a root that is selected, analyzable and still in the set
    /// stays the session root and the other folders go unanalyzed. The VS
    /// Code extension owns root selection, so it keeps the RIPR-SPEC-0139
    /// ambiguous transition. A set with no selected root (for example two
    /// folders at `initialize`) is still ambiguous: nothing is kept.
    fn kept_root_for_added_folders(&self, entries: &[WorkspaceFolderEntry]) -> Option<PathBuf> {
        let generic_client = self
            .client_features
            .lock()
            .map(|features| features.ripr_editor.is_none())
            .unwrap_or(false);
        if !generic_client {
            return None;
        }
        let current = self.workspace_root_authority();
        if !current.allows_analysis() {
            return None;
        }
        let root = current.effective_root?;
        entries
            .iter()
            .any(|entry| entry.path == root)
            .then_some(root)
    }

    /// Say which folders a kept root leaves unanalyzed, in the log and on
    /// screen, so a user who opened a second repository learns why it has no
    /// evidence.
    async fn disclose_kept_root(&self, root: &Path, others: &[PathBuf]) {
        let listed = super::workspace_folder_bounds::bounded_path_list_phrase(others);
        let message = format!(
            "ripr keeps analyzing {}. Not analyzed by this server: {listed}. ripr analyzes one workspace root per server; open another repository in its own editor session to analyze it.",
            root.display()
        );
        self.client
            .log_message(MessageType::INFO, message.clone())
            .await;
        self.client.show_message(MessageType::INFO, message).await;
    }

    /// Warn when a workspace-folder change moves the root into a blocked
    /// state the client has not been told about. Startup is covered by
    /// [`Self::disclose_blocked_startup_root`]; an unchanged blocked state is
    /// not repeated.
    async fn disclose_blocked_root_transition(&self, previous: &WorkspaceRootAuthority) {
        let current = self.workspace_root_authority();
        if current.state == previous.state
            && current.candidate_roots == previous.candidate_roots
            && current.detail == previous.detail
        {
            return;
        }
        self.disclose_blocked_root(&current).await;
    }

    /// Warn once at startup when the workspace root blocks analysis.
    async fn disclose_blocked_startup_root(&self) {
        let root = self.workspace_root_authority();
        self.disclose_blocked_root(&root).await;
    }

    /// Emit one bounded `window/logMessage` per recognized initialization
    /// option that was present but ignored (#5092). The session stays up;
    /// `session_value_sources` already attributes the effective fallback.
    async fn disclose_ignored_initialization_options(&self) {
        let Some(config) = self.analysis_config() else {
            return;
        };
        for warning in config.ignored_initialization_option_warnings() {
            self.client.log_message(MessageType::WARNING, warning).await;
        }
    }

    /// The warning always goes to the log; clients without the `riprEditor`
    /// integration also get `window/showMessage`, because `ripr/analysisStatus`
    /// is the only other place the blocked state appears and generic editors
    /// do not render it. The VS Code extension renders its own root state.
    async fn disclose_blocked_root(&self, root: &WorkspaceRootAuthority) {
        let Some(message) = blocked_root_message(root) else {
            return;
        };
        let message = format!("ripr {message}");
        self.client
            .log_message(MessageType::WARNING, message.clone())
            .await;
        let generic_client = self
            .client_features
            .lock()
            .map(|features| features.ripr_editor.is_none())
            .unwrap_or(true);
        if generic_client {
            self.client
                .show_message(MessageType::WARNING, message)
                .await;
        }
    }

    /// Deliver the optional client disclosures that follow an
    /// initialize-time failure commit — one `window/logMessage` warning plus
    /// one analysis-status publication — within
    /// [`INITIALIZE_FAILURE_DISCLOSURE_BUDGET`] (#3802). The owning failure
    /// is already committed when this runs, so a wedged or undriven peer can
    /// never delay the state transition through these awaits: an expired
    /// window sets a flag that only tests read, so the committed failure
    /// itself, re-disclosed by the next status publication, is what keeps
    /// the outcome from being silent (#9324).
    ///
    /// `shown` is the `window/showMessage` warning for clients without the
    /// `riprEditor` integration (#4532): they render neither the log nor
    /// `ripr/analysisStatus`, so without it analysis stops with nothing on
    /// screen saying why. The client profile is not stored yet at
    /// initialize, so the caller decides from the negotiated profile.
    async fn deliver_initialize_failure_disclosures(&self, warning: String, shown: Option<String>) {
        // The status publication inside this delivery must not re-show
        // the failure through the generic analysis-failure disclosure
        // (#8583): this path already decides the on-screen wording, and
        // the client profile is not stored yet at initialize.
        self.note_analysis_failure_disclosed();
        self.initialize_failure_disclosure_omitted
            .store(false, Ordering::Release);
        let delivery = tokio::time::timeout(INITIALIZE_FAILURE_DISCLOSURE_BUDGET, async {
            self.client.log_message(MessageType::WARNING, warning).await;
            if let Some(shown) = shown {
                self.client.show_message(MessageType::WARNING, shown).await;
            }
            self.publish_analysis_status().await;
        })
        .await;
        if delivery.is_err() {
            self.initialize_failure_disclosure_omitted
                .store(true, Ordering::Release);
        }
    }

    pub(super) fn analysis_status_payload(&self) -> LSPAny {
        let health = self.analysis_health_snapshot();
        self.analysis_status_payload_for_health(&health)
    }

    pub(super) fn analysis_status_payload_for_health(&self, health: &AnalysisHealth) -> LSPAny {
        let root = self.workspace_root_authority();
        let config = self.analysis_config();
        let configuration_failure = self.configuration_failure();
        let client_profile = self.client_feature_profile();
        let snapshot_state = self.latest_analysis.lock().ok().and_then(|snapshot| {
            snapshot.as_ref().map(|value| {
                (
                    value.input_identity.clone(),
                    value
                        .component_outcomes
                        .iter()
                        .map(|outcome| {
                            outcome.status_payload(
                                value.input_identity_id().as_deref(),
                                &client_profile,
                            )
                        })
                        .collect::<Vec<_>>(),
                    value.analysis_outcome.clone(),
                    withheld_findings_summary(value),
                    value.partial_scope.clone(),
                    // Read under the snapshot guard (the commit's lock order:
                    // `latest_analysis`, then `resolved_findings`), so the
                    // rows always belong to the snapshot read here.
                    self.resolved_findings
                        .lock()
                        .map(|rows| rows.clone())
                        .unwrap_or_default(),
                )
            })
        });
        let (
            snapshot_identity,
            components,
            analysis_outcome,
            withheld_summary,
            partial_scope,
            resolved_findings,
        ) = match snapshot_state {
            Some((identity, components, analysis_outcome, withheld, partial_scope, resolved)) => (
                identity,
                components,
                analysis_outcome,
                withheld,
                partial_scope,
                resolved,
            ),
            None => (None, Vec::new(), None, None, None, Vec::new()),
        };
        let snapshot_input = snapshot_identity.map(|identity| identity.status_payload());
        let current_input = match (
            health.current_input_identity.as_deref(),
            snapshot_input.as_ref(),
        ) {
            (Some(current), Some(snapshot))
                if snapshot["input_identity"].as_str() == Some(current) =>
            {
                snapshot.clone()
            }
            (Some(input_identity), _) => serde_json::json!({"input_identity": input_identity}),
            (None, Some(snapshot)) if health.state == AnalysisAttemptState::Succeeded => {
                snapshot.clone()
            }
            (None, None) => serde_json::Value::Null,
            (None, Some(_)) => serde_json::Value::Null,
        };
        let last_success_input = snapshot_input
            .or_else(|| {
                health
                    .last_success_input_identity
                    .clone()
                    .map(|input_identity| serde_json::json!({"input_identity": input_identity}))
            })
            .unwrap_or(serde_json::Value::Null);
        let pull_state = self.config_pull_state();
        let input_authority = serde_json::json!({
            "current": if configuration_failure.is_some() {
                serde_json::Value::Null
            } else {
                current_input
            },
            "last_success": last_success_input,
            "configuration_state": configuration_failure
                .as_ref()
                .map_or("valid", |_| "invalid"),
            "repository_config_source": config
                .as_ref()
                .and_then(|value| value.repo_config().source_path())
                .map(|path| path.to_string_lossy().to_string()),
            "session_options_present": config
                .as_ref()
                .is_some_and(|value| value.session_options.is_some()),
            // Session-configuration transport disclosure (#2031,
            // RIPR-SPEC-0136): how governed values arrive, where each one
            // came from, and the last pull outcome so defaults never
            // masquerade as accepted requested settings.
            "configuration_mode": self.configuration_mode().as_str(),
            "session_value_sources": config
                .as_ref()
                .map(|value| serde_json::Value::Object(value.session_value_sources()))
                .unwrap_or(serde_json::Value::Null),
            "configuration_pull": {
                // Snapshot once: the status request handler runs concurrently
                // with pull tasks, and three separate locked reads could
                // interleave a state change into a torn payload (e.g. a
                // failure from a newer state beside an older state string).
                "state": pull_state.as_str(),
                "epoch": self.config_pull.epoch(),
                "failure": pull_state.failure().map(|failure| serde_json::json!({
                    "kind": failure.kind.as_str(),
                    "message": failure.message,
                })),
                "recovery_route": pull_state.recovery_route(),
            },
        });
        let last_success_age_ms = health
            .last_success_at
            .and_then(|generated_at| generated_at.elapsed().ok())
            .map(|duration| duration.as_millis() as u64);
        // #5999: for a budget-bound `limited_partial_scope` run, `ripr.refresh`
        // provably re-runs the identical limited partition, so the retry
        // pointer must not advertise it as the remedy. `retry_recovery` names
        // the only route that widens the partition: raise the budget override
        // the selector names, then restart the sidecar so the new environment
        // is read. Every other run status keeps `retry_command: ripr.refresh`
        // — refresh genuinely lifts `seams_deferred` and `stale` snapshots.
        let run_status = health.run_status();
        let budget_recovery = if run_status == crate::analysis::PartialDiffScope::RUN_STATUS {
            // One wording owner for the raise + restart route (#6853 review):
            // the run-level recovery and the per-document recovery must not
            // drift apart.
            let detail = outside_partition_recovery(partial_scope.as_ref());
            Some(serde_json::json!({
                "kind": "increase_configured_limit",
                "detail": format!(
                    "ripr.refresh re-runs the identical limited partition and cannot widen it; {}",
                    detail
                ),
            }))
        } else {
            None
        };
        let (candidate_roots_listed, candidate_roots_omitted) =
            super::workspace_folder_bounds::bounded_path_list_entries(&root.candidate_roots);
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "analysis_status",
            "attempt_id": health.attempt_id.map(|id| id.to_string()),
            "state": health.state.as_str(),
            "reason": health.reason,
            "requested_scope": health.requested_scope,
            "snapshot_id": health.snapshot_id,
            "last_success_snapshot_id": health.last_success_snapshot_id,
            "current_input_identity": health.current_input_identity,
            "last_success_input_identity": health.last_success_input_identity,
            "last_success_age_ms": last_success_age_ms,
            "run_status": health.run_status(),
            "analysis_outcome": analysis_outcome,
            // Typed changed-file languages skipped because their adapter was
            // not enabled or compiled in (#8585). Clients render this field,
            // not the limitation's detail text.
            "unavailable_languages": self
                .unavailable_language_rows()
                .into_iter()
                .map(|(language, file_count)| self.unavailable_language_status_row(language, file_count))
                .collect::<Vec<_>>(),
            // Profile-withholding disclosure (#5276): when the actionable
            // profile withholds live `*_unknown` findings from every
            // diagnostic/listing surface, this names the count, the classes,
            // and the `diagnostic_profile = "full"` recovery route, so
            // `finding_count` and the served listings reconcile on the wire.
            "withheld_findings": withheld_findings_status_payload(withheld_summary),
            // Gaps the committed snapshot now finds `exposed` that the
            // previous one listed as gaps (#13636): clients render these so a
            // vanished diagnostic reads as progress, not a silent failure.
            "resolved_findings": super::resolved_findings::resolved_findings_status(&resolved_findings),
            // Typed bounded per-component outcomes for the committed snapshot
            // (#1997, RIPR-SPEC-0141): the single typed authority for
            // optional-component degradation. Empty until a snapshot commits.
            "components": components,
            "diagnostic_profile": self
                .analysis_config()
                .map(|config| config.diagnostic_profile.as_str())
                .unwrap_or("actionable"),
            "failure": health.failure.clone().map(|failure| serde_json::json!({
                "kind": failure.kind.as_str(),
                "message": failure.message,
            })),
            "pending": health.pending(),
            "pending_attempt_id": health.pending_attempt_id.map(|id| id.to_string()),
            "pending_reason": health.pending_reason,
            "pending_scope": health.pending_scope,
            // #5999: null exactly when the binding limitation is a process
            // budget refresh cannot lift; `retry_recovery` then names the
            // env-var + restart route. Every refresh-liftable state keeps the
            // command pointer.
            "retry_command": if budget_recovery.is_some() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(REFRESH_COMMAND.to_string())
            },
            "retry_recovery": budget_recovery.unwrap_or(serde_json::Value::Null),
            "repair_actions_available": health.allows_current_repairs()
                && root.allows_analysis(),
            "root_state": root.state.as_str(),
            "effective_root": root
                .effective_root
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            "candidate_roots": candidate_roots_listed,
            "candidate_roots_omitted_count": candidate_roots_omitted,
            "root_input_identity": root.input_identity(),
            "root_detail": root.detail,
            "root_recovery_route": root_recovery_route(&root.state),
            "input_authority": input_authority,
            // Bounded negotiated-capability disclosure (#1987,
            // RIPR-SPEC-0143): the selected client-feature profile without
            // the raw capability document.
            "client_features": self.client_features_projection(),
        })
    }

    /// Typed bounded status for a rejected workspace-folder update (#2036,
    /// RIPR-SPEC-0139): the stored set was left unchanged, and analysis is
    /// blocked behind `workspace_root_unavailable` until a valid event
    /// repairs the set.
    async fn reject_workspace_folder_update(&self, rejection: WorkspaceFolderEventRejection) {
        let detail = bounded_failure_message(&format!(
            "workspace folder update rejected ({}): {}; the stored folder set was left unchanged",
            rejection.kind.as_str(),
            rejection.detail
        ));
        self.apply_workspace_root_authority(WorkspaceRootAuthority::unavailable(detail))
            .await;
    }

    fn set_root(&self, root: PathBuf) {
        let Ok(mut current_root) = self.root.lock() else {
            return;
        };
        *current_root = root;
    }

    async fn apply_workspace_root_resolution(&self, resolution: WorkspaceRootResolution) {
        self.apply_workspace_root_authority(WorkspaceRootAuthority::from_resolution(resolution))
            .await;
    }

    async fn apply_workspace_root_authority(&self, authority: WorkspaceRootAuthority) {
        self.apply_workspace_root_authority_inner(authority, None)
            .await;
    }

    /// Apply an authority derived from the stored workspace-folder set
    /// (#2036, RIPR-SPEC-0139). The application is bound to the folder-set
    /// epoch the authority was derived from: if a newer event advanced the
    /// set before the transition guard is acquired, the stale application is
    /// dropped and the newer event's handler owns the authority.
    async fn apply_workspace_folder_set_authority(
        &self,
        authority: WorkspaceRootAuthority,
        expected_folder_set_epoch: u64,
    ) {
        self.apply_workspace_root_authority_inner(authority, Some(expected_folder_set_epoch))
            .await;
    }

    async fn apply_workspace_root_authority_inner(
        &self,
        authority: WorkspaceRootAuthority,
        expected_folder_set_epoch: Option<u64>,
    ) {
        let (schedule_deferred_pull, lens_view_cleared) = self
            .apply_workspace_root_authority_locked(authority, expected_folder_set_epoch)
            .await;
        // After the transition guard is released, like the requests below:
        // the client round trip must not hold the guard. It reads the
        // effective root afresh, so a newer transition is never undone.
        self.sync_diagnostics_input_watch().await;
        if lens_view_cleared {
            // Sent after the transition guard is released, same discipline as
            // the deferred configuration pull: a cleared analysis state means
            // every lens is stale (#2032, RIPR-SPEC-0138).
            self.send_code_lens_refresh().await;
        }
        if schedule_deferred_pull {
            // Scheduled after the transition guard is released: a deferred
            // configuration pull (#2031) becomes runnable once a single
            // workspace root is selected, and its apply path can reach the
            // refresh path, which re-locks `workspace_root_transition`
            // (`run_refresh_request`). Scheduling inline while holding the
            // guard would deadlock.
            // Indirection via Box::pin: root transitions are reachable from
            // the refresh path that a pull can schedule, so the direct call
            // would be a recursive async fn.
            Box::pin(self.schedule_configuration_pull()).await;
        }
    }

    async fn apply_workspace_root_authority_locked(
        &self,
        authority: WorkspaceRootAuthority,
        expected_folder_set_epoch: Option<u64>,
    ) -> (bool, bool) {
        let _transition = self.workspace_root_transition.lock().await;
        // Folder-set epoch binding (#2036): an authority derived from the
        // stored workspace-folder set is applied only when the set has not
        // advanced since derivation. The set lock is always the inner lock
        // (transition guard first), matching the handler's ordering.
        if let Some(expected) = expected_folder_set_epoch {
            let current = self
                .workspace_folders
                .lock()
                .ok()
                .map(|set| set.folder_set_epoch());
            if current != Some(expected) {
                return (false, false);
            }
        }
        let previous = self.workspace_root_authority();
        let changed = previous.state != authority.state
            || previous.effective_root != authority.effective_root
            || previous.candidate_roots != authority.candidate_roots
            || previous.detail != authority.detail;
        if !changed {
            // A byte-identical authority is no transition (#2036): no epoch
            // bump, no invalidation, no status publish. An equivalent
            // workspace-folder set (any order) therefore produces no epoch
            // bump and no transition.
            return (false, false);
        }
        let authority_epoch = self.workspace_root_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        // Any change away from a selected root affects root-scoped pulled
        // settings: bump the pull epoch so an in-flight response scoped to
        // the old root is dropped. A re-pull is scheduled below whenever the
        // transition lands on an analysis-capable root — including
        // A -> unavailable -> B, where the intermediate transition has no
        // root but the retained layer is still A-scoped; the epoch bump at
        // the A -> unavailable step already dropped A's in-flight responses
        // (#2211 review). Initial selection (None -> Some) does not bump:
        // nothing was ever scoped to a prior root.
        let root_changed = previous.effective_root != authority.effective_root;
        if previous.effective_root.is_some()
            && root_changed
            && self.configuration_mode() == ConfigurationMode::Pull
        {
            self.config_pull.bump_epoch();
        }
        if changed {
            self.refresh_scheduler.invalidate_input();
            self.progress
                .end_queued(AnalysisProgressEnd::Superseded)
                .await;
            let uris = self.clear_all_diagnostic_uris();
            if !self.pull_diagnostics_enabled() {
                for uri in uris {
                    self.publish_diagnostics(uri, Vec::new(), Self::clear_version())
                        .await;
                }
            }
            self.reset_health_for_input_change();
        }

        if self.workspace_root_epoch.load(Ordering::SeqCst) != authority_epoch {
            return (false, false);
        }

        let final_authority = if changed
            && matches!(authority.state, WorkspaceRootState::SelectedSingleRoot)
            && previous.effective_root != authority.effective_root
            && previous.effective_root.is_some()
        {
            WorkspaceRootAuthority::changed(
                previous.effective_root.clone(),
                authority.effective_root.clone(),
            )
        } else {
            authority
        };

        if let Some(root) = final_authority.effective_root.clone() {
            self.set_root(root);
        }
        self.set_workspace_root_authority(final_authority);
        self.publish_analysis_status().await;
        self.refresh_idle.notify_waiters();
        // A deferred configuration pull (#2031) becomes runnable once a
        // single workspace root is selected, and a root change after the
        // pull lifecycle has started needs one re-pull scoped to the new
        // root. Staleness is decided by comparing the retained layer's scope
        // root against the final effective root — NOT by transition deltas —
        // so a direct A -> B switch (rewritten to a non-analyzable
        // `RootChanged` state and re-selected later with no further root
        // change) is still caught when B is re-selected. Applied/Failed or
        // an in-flight pull makes the lifecycle restartable; a
        // pre-`initialized` Pending state must NOT schedule here — the
        // client rejects server->client requests before `initialized`
        // (-32002), and `initialized` owns the first pull. The wrapper
        // schedules after the transition guard is released.
        let pull_scope_stale = {
            let restartable = {
                let in_flight = self.config_pull.in_flight();
                in_flight
                    || matches!(
                        self.config_pull_state(),
                        ConfigPullState::Applied | ConfigPullState::Failed(_)
                    )
            };
            restartable
                && self.config_pull.scope_root() != self.workspace_root_authority().effective_root
        };
        let schedule_deferred_pull = self.configuration_mode() == ConfigurationMode::Pull
            && (matches!(self.config_pull_state(), ConfigPullState::Deferred) || pull_scope_stale)
            && self.workspace_root_authority().allows_analysis();
        // Clearing analysis state (#2032): the visible lens view just became
        // empty. Record the cleared identity (coalesced — no-op when already
        // cleared or unsupported); the wrapper sends the refresh after the
        // guard is released.
        let lens_view_cleared =
            changed && self.note_lens_view_for_refresh(LensViewIdentity::cleared());
        (schedule_deferred_pull, lens_view_cleared)
    }

    fn set_workspace_root_authority(&self, authority: WorkspaceRootAuthority) {
        if let Ok(mut current) = self.workspace_root.lock() {
            *current = authority;
        }
    }

    fn reset_health_for_input_change(&self) {
        if let Ok(mut failure) = self.configuration_failure.lock() {
            *failure = None;
        }
        // The degradation-dedup state belongs to the old input/root context
        // (#1997 review): a signature suppressed there must re-warn once in
        // the new context instead of staying silently suppressed.
        if let Ok(mut last) = self.last_component_degradation.lock() {
            *last = None;
        }
        // #12416: the scope-disclosure dedup belongs to the old context too;
        // a new root must be able to disclose its own empty scope again.
        if let Ok(mut last) = self.last_scope_outcome.lock() {
            *last = None;
        }
        if let Ok(mut last) = self.last_analysis_failure_shown.lock() {
            *last = None;
        }
        self.release_base_withdrawal();
        if let Ok(mut health) = self.analysis_health.lock() {
            health.state = AnalysisAttemptState::Stopped;
            health.attempt_id = None;
            health.snapshot_id = None;
            health.last_success_snapshot_id = None;
            health.last_success_at = None;
            health.snapshot_run_status = None;
            health.current_input_identity = None;
            health.last_success_input_identity = None;
            health.failure = None;
            health.pending_attempt_id = None;
            health.pending_reason = None;
            health.pending_scope = None;
        }
    }

    fn invalidate_analysis_input(&self, reason: &str) {
        self.refresh_scheduler.invalidate_input();
        if let Ok(mut health) = self.analysis_health.lock() {
            health.state = AnalysisAttemptState::Stopped;
            health.reason = Some(reason.to_string());
            health.requested_scope = Some(RefreshScope::Interactive.as_str().to_string());
            health.failure = None;
            health.current_input_identity = None;
            health.pending_attempt_id = None;
            health.pending_reason = None;
            health.pending_scope = None;
        }
    }

    /// Invalidate analysis input and terminate the progress token of any
    /// queued request the invalidation dropped before it could start (#1971).
    /// The active (analyzing) token is left for the refresh loop's
    /// outcome-based end.
    async fn invalidate_analysis_input_and_end_queued_progress(&self, reason: &str) {
        self.invalidate_analysis_input(reason);
        self.progress
            .end_queued(AnalysisProgressEnd::Superseded)
            .await;
    }

    pub(super) fn set_configuration_failure(&self, message: impl Into<String>) {
        self.record_blocking_failure(AnalysisFailureKind::ConfigInvalid, message);
    }

    /// Record a failure that pauses analysis until the session state is
    /// repaired: the typed failure lands in `configuration_failure` and the
    /// analysis health so the status payload discloses it instead of
    /// presenting an internally inconsistent session as normal.
    fn record_blocking_failure(&self, kind: AnalysisFailureKind, message: impl Into<String>) {
        let failure = AnalysisFailure {
            kind,
            message: bounded_failure_message(&message.into()),
        };
        if let Ok(mut current) = self.configuration_failure.lock() {
            *current = Some(failure.clone());
        }
        if let Ok(mut health) = self.analysis_health.lock() {
            health.state = AnalysisAttemptState::Failed;
            health.reason = Some(RefreshReason::ConfigReload.as_str().to_string());
            health.requested_scope = Some(RefreshScope::Interactive.as_str().to_string());
            health.failure = Some(failure);
            health.current_input_identity = None;
        }
    }

    fn clear_configuration_failure(&self) {
        if let Ok(mut current) = self.configuration_failure.lock() {
            *current = None;
        }
        if let Ok(mut health) = self.analysis_health.lock()
            && health
                .failure
                .as_ref()
                .is_some_and(|failure| failure.kind == AnalysisFailureKind::ConfigInvalid)
        {
            health.failure = None;
            health.state = AnalysisAttemptState::Stopped;
        }
    }

    pub(super) fn configuration_failure(&self) -> Option<AnalysisFailure> {
        self.configuration_failure
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
    }

    /// The route under which the retained snapshot is withdrawn from service,
    /// or `None` while it may be served. A latched configuration failure
    /// withdraws it (#8731). So does a latest attempt that failed because the
    /// requested base does not resolve (#15312): the retained findings answer
    /// a base the session no longer asks about, and serving them unmarked
    /// reads as the current answer. Other failures keep the retained
    /// snapshot, which still answers the same question for an older save.
    /// The latch holds while a retry is queued or running, so the retained
    /// findings do not reappear between two failures.
    fn retained_evidence_withdrawal(&self) -> Option<AnalysisPendingRecovery> {
        if self.configuration_failure().is_some() {
            return Some(AnalysisPendingRecovery::FixConfiguration);
        }
        self.base_withdrawal
            .lock()
            .ok()
            .and_then(|latched| latched.clone())
            .map(|failure| AnalysisPendingRecovery::AnalysisFailed {
                kind: failure.kind,
                detail: failure.message,
            })
    }

    /// The recovery route the pre-analysis pull marker may promise (#7774):
    /// mirrors the `refresh_diagnostics` preconditions so a blocked state
    /// never advertises a route that returns before analysis.
    fn analysis_pending_recovery(&self) -> AnalysisPendingRecovery {
        match analysis_pending_recovery_for(
            self.configuration_failure().as_ref(),
            &self.workspace_root_authority(),
        ) {
            // #14447: an attempt already queued or running needs no start.
            AnalysisPendingRecovery::SaveOrRefresh if self.analysis_attempt_active() => {
                AnalysisPendingRecovery::AnalysisRunning
            }
            // A failed attempt with no snapshot: a bare retry fails the same
            // way, so name the recorded failure rather than the start route.
            AnalysisPendingRecovery::SaveOrRefresh => self.latest_attempt_failure().map_or(
                AnalysisPendingRecovery::SaveOrRefresh,
                |failure| AnalysisPendingRecovery::AnalysisFailed {
                    kind: failure.kind,
                    detail: failure.message,
                },
            ),
            recovery => recovery,
        }
    }

    /// The bounded failure the latest attempt recorded, only while that
    /// attempt's state is `failed` (a later success, cancel or new attempt
    /// clears the claim).
    fn latest_attempt_failure(&self) -> Option<AnalysisFailure> {
        self.analysis_health.lock().ok().and_then(|health| {
            if health.state == AnalysisAttemptState::Failed {
                health.failure.clone()
            } else {
                None
            }
        })
    }

    /// Whether an analysis attempt is queued or running right now.
    fn analysis_attempt_active(&self) -> bool {
        self.analysis_health.lock().is_ok_and(|health| {
            matches!(
                health.state,
                AnalysisAttemptState::Queued | AnalysisAttemptState::Running
            )
        })
    }

    /// Whether the most recent bounded disclosure window after an
    /// initialize-time failure commit expired without completing client
    /// delivery (#3802). Unreadable state fails closed: an unknown delivery
    /// outcome is reported as omitted rather than silently clean. Read
    /// locally by tests; production surfaces observe the committed failure
    /// itself, which the next status publication re-discloses.
    #[cfg(test)]
    pub(super) fn initialize_failure_disclosure_omitted(&self) -> bool {
        self.initialize_failure_disclosure_omitted
            .load(Ordering::Acquire)
    }

    async fn reload_repository_config(&self) {
        let Some(root) = self.effective_root() else {
            return;
        };
        let current = self.analysis_config().unwrap_or_default();
        let had_configuration_failure = self.configuration_failure().is_some();
        match crate::config::load_for_root(&root) {
            Ok(repo_config) => {
                let next = current.reload_repo_config(repo_config);
                self.clear_configuration_failure();
                if next != current || had_configuration_failure {
                    self.set_analysis_config(next);
                    self.invalidate_analysis_input_and_end_queued_progress(
                        RefreshReason::ConfigReload.as_str(),
                    )
                    .await;
                    self.publish_analysis_status().await;
                    self.refresh_diagnostics(
                        RefreshScope::Interactive,
                        RefreshReason::ConfigReload,
                    )
                    .await;
                } else {
                    self.publish_analysis_status().await;
                }
            }
            Err(error) => {
                self.invalidate_analysis_input_and_end_queued_progress(
                    RefreshReason::ConfigReload.as_str(),
                )
                .await;
                // #4532: a reload that breaks ripr.toml pauses analysis; say
                // so where the user looks, once per distinct error, not on
                // every save that leaves the same error in place.
                let repeated = self
                    .configuration_failure()
                    .is_some_and(|failure| failure.message == bounded_failure_message(&error));
                let warning = format!("ripr config load failed; analysis is paused: {error}");
                let shown = config_failure_notice(&error);
                self.set_configuration_failure(error);
                // The disclosure below owns the on-screen wording (the
                // source-free summary); keep the generic analysis-failure
                // disclosure in the status publication from showing the
                // same failure a second time (#8583).
                self.note_analysis_failure_disclosed();
                self.publish_analysis_status().await;
                // #8732: withdraw the served push payloads for tracked
                // documents the same moment the failure latches; a push
                // client otherwise keeps the last published diagnostics
                // indefinitely (the refresh guard below returns before any
                // re-analysis can replace them).
                self.publish_analysis_pending_push_markers(false).await;
                if !repeated {
                    self.disclose_configuration_reload_failure(warning, shown)
                        .await;
                }
            }
        }
    }

    /// Log a config reload failure and, for clients without the `riprEditor`
    /// integration, show it (#4532). The VS Code extension renders the
    /// failure from `ripr/analysisStatus`.
    async fn disclose_configuration_reload_failure(&self, warning: String, shown: String) {
        self.client.log_message(MessageType::WARNING, warning).await;
        let generic_client = self
            .client_features
            .lock()
            .map(|features| features.ripr_editor.is_none())
            .unwrap_or(true);
        if generic_client {
            self.client.show_message(MessageType::WARNING, shown).await;
        }
    }

    async fn apply_session_configuration_change(&self, settings: &LSPAny) {
        // #15312: the push path is lenient, so an ignored pushed value falls
        // back silently. Name every ignored part of this notification that
        // has not been named already. A rejected value stays in the retained
        // session layer until a push repairs or clears it, so the owner skips
        // values that layer already holds (`unannounced_pushed_rejections`).
        let current = self.analysis_config();
        let mut rejections = unannounced_pushed_rejections(settings, current.as_ref());
        // A malformed payload or section is not retained, so a client that
        // re-pushes it verbatim on every settings change is recognized only
        // by consecutive notifications. Compare the exact malformed subjects,
        // not the clipped display text.
        let shape_fingerprint = rejections
            .iter()
            .any(PushedSettingRejection::is_shape)
            .then(|| {
                let mut hasher = std::hash::DefaultHasher::new();
                for rejection in rejections.iter().filter(|part| part.is_shape()) {
                    rejection.subject.to_string().hash(&mut hasher);
                }
                hasher.finish()
            });
        let shape_repeated = self
            .last_pushed_settings_warning
            .lock()
            .map(|mut last| std::mem::replace(&mut *last, shape_fingerprint) == shape_fingerprint)
            .unwrap_or(false);
        if shape_repeated {
            rejections.retain(|part| !part.is_shape());
        }
        let warning = (!rejections.is_empty()).then(|| {
            let listed = rejections
                .iter()
                .map(|rejection| bounded_failure_message(&rejection.line))
                .collect::<Vec<_>>()
                .join(" | ");
            format!("ripr ignored pushed ripr settings: {listed}.")
        });
        // Commit the settings before any client I/O. The judgment above and
        // this merge read the same layer with no await between them, so a
        // newer notification cannot commit in between; awaiting the warning
        // first would let an older push, suspended on a slow client, resume
        // and overwrite a newer repair of the same key.
        let mut committed = false;
        if LspAnalysisConfig::has_session_option_changes(settings)
            && let Some(current) = current
            && let Some(next) = current.with_changed_session_options(settings)
            && next != current
        {
            self.set_analysis_config(next);
            committed = true;
        }
        if let Some(warning) = warning {
            self.disclose_configuration_reload_failure(warning.clone(), warning)
                .await;
        }
        if !committed {
            return;
        }
        if self.configuration_failure().is_some() {
            // Keep the config_invalid signal visible while repository
            // configuration remains broken. The stored session override is
            // retained and will be reapplied when the repository reload
            // succeeds; it cannot authorize a refresh on its own.
            self.publish_analysis_status().await;
            return;
        }
        self.invalidate_analysis_input_and_end_queued_progress(
            RefreshReason::ConfigReload.as_str(),
        )
        .await;
        self.publish_analysis_status().await;
        self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::ConfigReload)
            .await;
    }

    fn configuration_mode(&self) -> ConfigurationMode {
        self.configuration_mode
            .lock()
            .map(|mode| *mode)
            .unwrap_or(ConfigurationMode::InitializationOnly)
    }

    /// The bounded status projection of the negotiated client-feature
    /// profile (#1987, RIPR-SPEC-0143): status-visible without dumping the
    /// raw capability document. Before `initialize` this projects the
    /// unsupported pre-initialize profile.
    fn client_features_projection(&self) -> serde_json::Value {
        self.client_features
            .lock()
            .map(|features| features.status_projection())
            .unwrap_or(serde_json::Value::Null)
    }

    /// Position encoding negotiated once at initialize. If the immutable
    /// profile store is unavailable, return no encoding: after negotiation,
    /// guessing UTF-16 could reinterpret UTF-8/UTF-32 incremental ranges and
    /// corrupt retained buffer identity.
    fn selected_position_encoding(&self) -> Option<PositionEncodingKind> {
        self.client_features
            .lock()
            .ok()
            .map(|features| features.selected_position_encoding.clone())
    }

    #[cfg(test)]
    pub(super) fn panic_in_next_hover_for_test(&self) {
        self.panic_in_next_hover
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(super) fn panic_in_next_did_save_for_test(&self) {
        self.panic_in_next_did_save
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(super) fn selected_position_encoding_for_test(&self) -> Option<PositionEncodingKind> {
        self.selected_position_encoding()
    }

    /// Replace the negotiated client feature profile for a test session.
    #[cfg(test)]
    pub(super) fn set_client_features_for_test(&self, profile: ClientFeatureProfile) {
        if let Ok(mut features) = self.client_features.lock() {
            *features = profile;
        }
    }

    /// Drives the push-path settings change directly, so a test can hold
    /// client egress and observe what was committed before it (#15312).
    #[cfg(test)]
    pub(super) async fn apply_session_configuration_change_for_test(&self, settings: &LSPAny) {
        self.apply_session_configuration_change(settings).await;
    }

    /// Poison the profile store so tests can exercise the fail-closed
    /// surfacing at `initialize` (#1987 review). A std::sync::Mutex is
    /// poisoned only when a guard holder unwinds, so this helper triggers a
    /// runtime index failure while holding the guard; the index is derived
    /// at runtime so the compiler cannot const-prove it, and catch_unwind
    /// confines the unwind to this helper. No production path is involved.
    #[cfg(test)]
    pub(super) fn poison_client_features_for_test(&self) {
        let out_of_bounds = std::env::args_os().count() + 1;
        let slots = [0u8];
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = self.client_features.lock();
            let _tombstone = slots[out_of_bounds];
        }));
    }

    fn config_pull_state(&self) -> ConfigPullState {
        self.config_pull.state()
    }

    fn set_config_pull_state(&self, state: ConfigPullState) {
        self.config_pull.set_state(state);
    }

    #[cfg(test)]
    pub(super) fn set_config_pull_state_for_test(&self, state: ConfigPullState) {
        self.set_config_pull_state(state);
    }

    /// Put the session where `schedule_configuration_pull` leaves it while
    /// the client has not answered: the in-flight slot claimed and the state
    /// `Pending`.
    #[cfg(test)]
    pub(super) fn begin_config_pull_for_test(&self) -> bool {
        let claimed = self.config_pull.begin_or_queue();
        self.set_config_pull_state(ConfigPullState::Pending);
        claimed
    }

    /// Schedule one coalesced `workspace/configuration` pull (#2031). At most
    /// one request is in flight; a schedule request arriving while one is
    /// in flight collapses into a single queued re-pull for the latest epoch.
    /// The pull is a pure LSP round-trip: it never launches analysis, git,
    /// network beyond the LSP connection, or edits.
    async fn schedule_configuration_pull(&self) {
        if !self.config_pull.begin_or_queue() {
            return;
        }
        loop {
            let epoch = self.config_pull.epoch();
            self.set_config_pull_state(ConfigPullState::Pending);
            self.publish_analysis_status().await;
            self.pull_and_apply_configuration(epoch).await;
            if !self.config_pull.finish_cycle() {
                return;
            }
        }
    }

    async fn pull_and_apply_configuration(&self, epoch: u64) {
        let Some(root) = self.effective_root() else {
            // No single selected root at pull time (ambiguous or unavailable
            // workspace): defer the pull; analysis is already blocked there.
            self.set_config_pull_state(ConfigPullState::Deferred);
            self.publish_analysis_status().await;
            return;
        };
        let scope_uri = match file_uri_for_path(&root) {
            Ok(uri) => uri,
            Err(error) => {
                self.set_config_pull_state(ConfigPullState::Failed(AnalysisFailure {
                    kind: AnalysisFailureKind::ConfigPullFailed,
                    message: bounded_failure_message(&format!(
                        "workspace/configuration scope URI for the selected root is invalid: {error}"
                    )),
                }));
                self.publish_analysis_status().await;
                return;
            }
        };
        let result = self
            .bounded_client_request(self.client.configuration(vec![ConfigurationItem {
                scope_uri: Some(scope_uri),
                section: Some("ripr".to_string()),
            }]))
            .await;
        // Epoch guard: a response for an older epoch is dropped; the queued
        // re-pull for the current epoch owns the disclosed state.
        if self.config_pull.epoch() != epoch {
            return;
        }
        match result {
            Ok(values) => match pulled_options_or_rejections(&values) {
                Ok(pulled) => {
                    self.apply_pulled_configuration(pulled).await;
                    // The retained layer is scoped to the root it was pulled
                    // for; root transitions compare against this to decide
                    // whether a re-pull is needed.
                    self.config_pull.set_scope_root(root);
                }
                Err(rejections) => {
                    self.set_config_pull_state(ConfigPullState::Failed(AnalysisFailure {
                        kind: AnalysisFailureKind::ConfigPullInvalid,
                        message: bounded_failure_message(&pulled_rejection_summary(&rejections)),
                    }));
                    self.publish_analysis_status().await;
                    // #15312: the typed state lives only in
                    // `ripr/analysisStatus`, which generic editors do not
                    // render, so a rejected setting looked accepted. Say
                    // which settings were rejected, what is accepted, and
                    // that the last-known-good settings stay in effect. Each
                    // rejection is bounded on its own (at most one per
                    // governed key), so a long value cannot hide the keys
                    // after it.
                    let listed = rejections
                        .iter()
                        .map(|rejection| bounded_failure_message(&rejection.detail))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    let warning = format!(
                        "ripr ignored the editor's ripr settings: {listed}. The previous settings stay in effect."
                    );
                    self.disclose_configuration_reload_failure(warning.clone(), warning)
                        .await;
                }
            },
            Err(error) => {
                self.set_config_pull_state(ConfigPullState::Failed(AnalysisFailure {
                    kind: AnalysisFailureKind::ConfigPullFailed,
                    message: bounded_failure_message(&format!(
                        "workspace/configuration request failed: {error}"
                    )),
                }));
                self.publish_analysis_status().await;
            }
        }
    }

    /// Apply a validated pulled layer. Semantically unchanged effective
    /// settings do not reschedule analysis (the `next == current` no-op guard
    /// pattern from `apply_session_configuration_change`, applied to the
    /// effective settings rather than the retained layer representation).
    async fn apply_pulled_configuration(&self, pulled: Option<LSPAny>) {
        let Some(current) = self.analysis_config() else {
            return;
        };
        let next = current.with_pulled_options(pulled.as_ref());
        // #16548: the pull is disclosed as applied only once the settings
        // are committed and the analysis they obsolete is invalidated. An
        // explicit refresh waiting on this pull then starts from the new
        // settings and cannot be dropped by this invalidation.
        if next.effective_settings_eq(&current) {
            // Retain the pulled layer (it decides precedence and source
            // disclosure on later reloads) without rescheduling analysis:
            // semantically unchanged effective settings are a no-op.
            if next != current {
                self.set_analysis_config(next);
            }
            self.set_config_pull_state(ConfigPullState::Applied);
            self.publish_analysis_status().await;
            return;
        }
        self.set_analysis_config(next);
        if self.configuration_failure().is_some() {
            // Mirror the session-change path: the pulled layer is retained
            // and re-applied once the repository configuration recovers; it
            // cannot authorize a refresh on its own.
            self.set_config_pull_state(ConfigPullState::Applied);
            self.publish_analysis_status().await;
            return;
        }
        self.invalidate_analysis_input(RefreshReason::ConfigReload.as_str());
        self.set_config_pull_state(ConfigPullState::Applied);
        self.progress
            .end_queued(AnalysisProgressEnd::Superseded)
            .await;
        self.publish_analysis_status().await;
        self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::ConfigReload)
            .await;
    }

    /// `workspace/didChangeConfiguration` in pull mode: invalidate the cached
    /// pulled values by bumping the pull epoch (responses for older epochs
    /// are dropped) and schedule one coalesced re-pull. The retained pulled
    /// layer stays in effect as last-known-good until the re-pull resolves.
    async fn handle_pull_mode_configuration_change(&self) {
        self.config_pull.bump_epoch();
        self.schedule_configuration_pull().await;
    }

    fn file_event_is_repository_config(&self, event: &FileEvent) -> bool {
        let Some(root) = self.effective_root() else {
            return false;
        };
        let expected = root.join(crate::config::CONFIG_FILE_NAME);
        file_uri_for_path(&expected)
            .ok()
            .is_some_and(|uri| file_uris_match(&uri, &event.uri))
    }

    fn file_event_workspace_input_kind(&self, event: &FileEvent) -> Option<WorkspaceInputKind> {
        let root = self.effective_root()?;
        let path = path_from_file_uri(&event.uri)?;
        if !workspace_input_path_is_relevant(&root, &path) {
            return None;
        }
        workspace_input_kind(&root, &path)
    }

    pub(super) fn watched_file_change_kinds(&self, changes: &[FileEvent]) -> WatchedFileChanges {
        let mut kinds = WatchedFileChanges {
            config_changed: changes
                .iter()
                .any(|event| self.file_event_is_repository_config(event)),
            ..WatchedFileChanges::default()
        };
        for event in changes {
            let Some(kind) = self.file_event_workspace_input_kind(event) else {
                continue;
            };
            // Package-led JavaScript detection reads only presence, so a
            // content-only edit of `package.json` or a source file is no
            // input at all (not even a config reload).
            if kind == WorkspaceInputKind::JavascriptPackagePresence
                && event.typ == tower_lsp_server::ls_types::FileChangeType::CHANGED
            {
                continue;
            }
            kinds.config_changed |= kind.reloads_repository_config();
            kinds.workspace_graph_changed |= kind.invalidates_workspace_graph();
            // Source presence only matters when a file appears or disappears;
            // an ordinary save of an existing TypeScript file is not an input.
            kinds.typescript_input_changed |= match kind {
                WorkspaceInputKind::TypescriptProjectMarker => true,
                WorkspaceInputKind::TypescriptSourcePresence
                | WorkspaceInputKind::JavascriptPackagePresence => {
                    event.typ != tower_lsp_server::ls_types::FileChangeType::CHANGED
                }
                _ => false,
            };
            kinds.diagnostics_input_changed |= kind == WorkspaceInputKind::DiagnosticsInput;
        }
        kinds.diagnostics_input_changed |= self.watched_events_drift_committed_sources(changes);
        if !kinds.config_changed
            && let Some(root) = self.effective_root()
        {
            kinds.config_changed = changes.iter().any(|event| {
                path_from_file_uri(&event.uri).is_some_and(|path| {
                    event_may_change_detection_unclassified(&root, &path, event.typ)
                })
            });
        }
        kinds
    }

    /// #14099: whether a watched-file event names a source the committed
    /// snapshot analyzed, is not open, and no longer holds the bytes that
    /// snapshot consumed (deleted, renamed away or rewritten outside the
    /// editor). Such an event has no document-sync path, so without a refresh
    /// the committed rows stay on a file that is gone or predates the rewrite.
    fn watched_events_drift_committed_sources(&self, changes: &[FileEvent]) -> bool {
        let Some(snapshot) = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|latest| latest.clone())
        else {
            return false;
        };
        // The current configuration, not the snapshot's: a configuration
        // change schedules its own refresh.
        let analysis_config = self.analysis_config();
        let default_languages = crate::config::LanguagesConfig::default();
        let languages = analysis_config
            .as_ref()
            .map_or(&default_languages, |config| &config.repo_config().languages);
        let committed = super::watched_source_drift::CommittedSources {
            root: &snapshot.root,
            consumed: &snapshot.rust_consumed_sources,
            diagnostic_uris: snapshot.diagnostics_by_uri.keys().collect(),
            related_test_files: super::watched_source_drift::related_test_files(
                &snapshot.root,
                snapshot
                    .findings
                    .iter()
                    .flat_map(|finding| finding.related_tests.iter())
                    .map(|test| test.file.as_path()),
            ),
            languages,
        };
        super::watched_source_drift::events_drift_committed_sources(&committed, changes, &|uri| {
            self.quarantine
                .documents
                .lock()
                // A failed store lock reads as open: never refresh on a guess.
                .map_or(true, |documents| documents.state_for_uri(uri).is_some())
        })
    }

    fn set_analysis_config(&self, config: LspAnalysisConfig) {
        let Ok(mut current_config) = self.analysis_config.lock() else {
            return;
        };
        *current_config = config;
    }

    fn open_document(
        &self,
        params: DidOpenTextDocumentParams,
    ) -> Option<(Uri, QuarantineTransition)> {
        let uri = params.text_document.uri.clone();
        self.quarantine
            .documents
            .lock()
            .ok()
            .map(|mut documents| (uri, documents.open(params)))
    }

    /// Whether the document opened by the just-processed `didOpen` already
    /// matches the persisted saved bytes the store recorded for it. A failed
    /// store lock is treated as a changed input: the conservative route is
    /// the interactive refresh, never silently skipping it.
    fn open_document_matches_saved_content(&self, uri: &Uri) -> bool {
        self.quarantine
            .documents
            .lock()
            .ok()
            .map(|documents| documents.open_matches_persisted_saved_content(uri))
            .unwrap_or(false)
    }

    /// Adopt the committed snapshot's analyzed identity for a clean open of a
    /// file the snapshot already analyzed (byte-for-byte for Rust; see below
    /// for other languages), so opening an unchanged file does not quarantine
    /// it as never analyzed. Returns whether the document is now clean.
    ///
    /// A non-Rust file has no producer-captured byte commitment: the Python
    /// and TypeScript adapters read persisted bytes, and a refresh records an
    /// open non-Rust document's persisted saved digest as its analyzed basis
    /// (`pending_analyzed_digests`). A clean open after that refresh committed
    /// gets the same basis, so an unchanged Python or TypeScript file the
    /// user opens is not paused as never analyzed (#18070). Watched-file
    /// events do not refresh on a non-Rust content edit, so the file's
    /// timestamps must predate the committed analysis's start: a file created
    /// or rewritten on disk after that keeps the quarantine. While a
    /// refresh is running or queued the open keeps the quarantine, because
    /// that refresh may read bytes the committed snapshot did not.
    fn adopt_committed_snapshot_for_clean_open(&self, uri: &Uri) -> bool {
        let committed = self.latest_analysis.lock().ok().and_then(|latest| {
            let snapshot = latest.as_ref()?;
            let relative = super::uri::file_uri_relative_to_root(&snapshot.root, uri)?;
            let basis = if relative
                .extension()
                .is_some_and(|extension| extension == "rs")
            {
                CommittedOpenBasis::RustConsumed(snapshot.rust_consumed_sources.digest(&relative)?)
            } else {
                // The refresh duration bounds when the analysis began; a
                // snapshot without one cannot vouch for any persisted bytes.
                let duration = snapshot.refresh.duration?;
                CommittedOpenBasis::PersistedNonRust {
                    analysis_started: snapshot.refresh.generated_at.checked_sub(duration)?,
                }
            };
            Some((basis, snapshot.input_identity_id()))
        });
        let Some((basis, input_identity)) = committed else {
            return false;
        };
        if matches!(basis, CommittedOpenBasis::PersistedNonRust { .. })
            && self.refresh_scheduler.has_active_or_pending()
        {
            return false;
        }
        self.quarantine
            .documents
            .lock()
            .ok()
            .is_some_and(|mut documents| match basis {
                CommittedOpenBasis::RustConsumed(digest) => {
                    documents.adopt_committed_identity(uri, &digest, input_identity)
                }
                CommittedOpenBasis::PersistedNonRust { analysis_started } => documents
                    .adopt_persisted_non_rust_identity(uri, input_identity, analysis_started),
            })
    }

    /// Whether a clean open still carries an input the committed snapshot
    /// never analyzed: the file may have changed on disk while it was closed
    /// and no watch event arrived, so the buffer matches the persisted bytes
    /// while both differ from the bytes behind the session's seam evidence.
    /// The opened Rust file's saved digest is compared with the digest the
    /// committed snapshot captured for the same path; a captured mismatch
    /// keeps the interactive refresh. An absent commitment (the file is
    /// outside the committed snapshot, or the snapshot holds no captured
    /// bytes for it) preserves the clean-open skip.
    ///
    /// A non-Rust file has no captured digest; its persisted bytes count as
    /// changed when their timestamps do not clearly predate the committed
    /// analysis's start (#18070), the same bound non-Rust adoption uses, so
    /// a file created or rewritten on disk since then gets a refresh instead
    /// of a lasting "paused" marker. A non-Rust source opened while a refresh
    /// is running or queued also keeps its refresh, which coalesces with the
    /// queued one. Only Python and TypeScript/JavaScript sources, the files
    /// the non-Rust adapters read, take this route.
    fn opened_file_differs_from_committed_snapshot(&self, uri: &Uri) -> bool {
        let committed = self.latest_analysis.lock().ok().and_then(|latest| {
            let snapshot = latest.as_ref()?;
            let relative = super::uri::file_uri_relative_to_root(&snapshot.root, uri)?;
            if !relative
                .extension()
                .is_some_and(|extension| extension == "rs")
            {
                if !path_is_analyzed_non_rust_source(&relative) {
                    return None;
                }
                let analysis_started = snapshot
                    .refresh
                    .duration
                    .and_then(|duration| snapshot.refresh.generated_at.checked_sub(duration))?;
                return Some(CommittedOpenCheck::PersistedNonRust {
                    path: snapshot.root.join(&relative),
                    analysis_started,
                });
            }
            Some(CommittedOpenCheck::RustConsumed(
                snapshot.rust_consumed_sources.digest(&relative)?,
            ))
        });
        let analyzed_digest = match committed {
            Some(CommittedOpenCheck::RustConsumed(digest)) => digest,
            // A refresh in flight may already have prepared its analyzed
            // digests without this document, so it cannot be relied on to
            // cover the open; queue one that will.
            Some(CommittedOpenCheck::PersistedNonRust {
                path,
                analysis_started,
            }) => {
                return self.refresh_scheduler.has_active_or_pending()
                    || !super::state::persisted_file_predates(&path, analysis_started);
            }
            None => return false,
        };
        let saved_digest_matches = self
            .quarantine
            .documents
            .lock()
            .ok()
            .and_then(|documents| {
                documents
                    .state_for_uri(uri)
                    .map(|state| state.saved_digest.as_deref() == Some(analyzed_digest.as_str()))
            })
            .unwrap_or(false);
        !saved_digest_matches
    }

    /// Whether the refresh scheduler already holds analysis state (active,
    /// pending, or completed). A failed lock reads as state present so the
    /// conservative route is the interactive refresh.
    fn refresh_scheduler_has_analysis_state(&self) -> bool {
        self.refresh_scheduler.has_analysis_state()
    }

    fn change_document(
        &self,
        params: DidChangeTextDocumentParams,
    ) -> Option<(Uri, QuarantineTransition)> {
        let uri = params.text_document.uri.clone();
        let version = params.text_document.version;
        let position_encoding = self.selected_position_encoding();
        let mut documents = self.quarantine.documents.lock().ok()?;
        let transition = match position_encoding {
            Some(position_encoding) => documents.change(params, &position_encoding),
            None => documents.invalidate_change(&uri, version),
        };
        Some((uri, transition))
    }

    /// Record a save, returning the quarantine transition plus the
    /// document version captured under the same lock hold (#1747):
    /// `didSave` carries no version, so the decision version must come
    /// from the store read that produced the transition — never from a
    /// later re-sample a concurrent edit could move.
    fn save_document(
        &self,
        uri: &Uri,
        saved_digest: Option<String>,
        text: Option<String>,
    ) -> Option<(QuarantineTransition, Option<i32>)> {
        self.quarantine.documents.lock().ok().map(|mut documents| {
            let transition = documents.save(uri, saved_digest, text);
            let version = documents.state_for_uri(uri).and_then(|state| state.version);
            (transition, version)
        })
    }

    fn close_document(&self, params: DidCloseTextDocumentParams) {
        let Ok(mut documents) = self.quarantine.documents.lock() else {
            return;
        };
        documents.close(params);
    }

    fn document_text(&self, uri: &tower_lsp_server::ls_types::Uri) -> Option<String> {
        self.quarantine
            .documents
            .lock()
            .ok()?
            .documents
            .get(uri)
            .map(|state| state.text.clone())
    }

    /// Whether the document's retained buffer lost synchronization authority
    /// (#1746): after a rejected incremental change the retained text is not
    /// the client's document and must never supply a save identity.
    fn document_buffer_authority_unknown(&self, uri: &tower_lsp_server::ls_types::Uri) -> bool {
        self.quarantine
            .documents
            .lock()
            .ok()
            .and_then(|documents| {
                documents
                    .state_or_untracked(uri)
                    .map(|state| state.buffer_authority_unknown)
            })
            .unwrap_or(false)
    }

    /// The hover for a position with no evidence to show. A generic editor
    /// has no other place that says why ripr is quiet, so name a blocked
    /// root or an unsaved buffer before falling back to the CLI pointer.
    fn hover_without_evidence(&self, uri: &Uri) -> Hover {
        if let Some(message) = blocked_root_message(&self.workspace_root_authority()) {
            return markdown_hover(format!("**ripr** {message}"));
        }
        if let Some(root) = self.effective_root()
            && let Some(path) = path_from_file_uri(uri)
            && !path_is_within_root(&root, &path)
        {
            return markdown_hover(format!(
                "**ripr** this file is outside the analyzed workspace root {}. ripr analyzes one workspace root per server; open this file's repository in its own editor session to analyze it.",
                root.display()
            ));
        }
        if let Some((_, reason)) = self.document_quarantine(uri) {
            // Only a divergent buffer is fixed by saving; a file with no
            // analyzed saved content needs an analysis run.
            let route = match reason {
                DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent => {
                    "ripr analyzes saved files; save the file to refresh its evidence."
                }
                DocumentStalenessReason::InvalidIncrementalChange => {
                    "ripr could not apply one incremental edit and stopped trusting the retained text; saving cannot fix this. Undo the edit or revert the file so ripr receives the full document again."
                }
                DocumentStalenessReason::DocumentStoreLimitReached => {
                    "ripr tracks a bounded number of open documents and did not track this one; saving cannot fix this. Close other open files, then reopen this file so ripr can track it."
                }
                DocumentStalenessReason::NoAnalyzedSavedContent => {
                    unanalyzed_file_hover_route(self.unanalyzed_file_cause(uri))
                }
                DocumentStalenessReason::SavedContentNotYetAnalyzed => {
                    "Saving again cannot change this; the evidence returns when ripr analyzes the saved file. Run `ripr.refresh` if it does not."
                }
                DocumentStalenessReason::OutsideAnalyzedRoot => {
                    super::diagnostics::OUTSIDE_ANALYZED_ROOT_ROUTE
                }
            };
            return markdown_hover(format!(
                "**ripr** evidence for this file is paused: {}. {route}",
                reason.description()
            ));
        }
        // #9604 finding 32: the generic fallback is state- and
        // language-aware — before the first analysis the recovery is the
        // `ripr.refresh` editor command, and the language list comes from
        // the session configuration instead of a hardcoded `Rust`.
        hover_response_without_evidence(
            self.no_evidence_state(),
            &self.configured_language_labels(),
        )
    }

    /// The observed cause behind a `no_analyzed_saved_content` quarantine
    /// (#11452), read from the file, the committed snapshot and the latest
    /// attempt state.
    fn unanalyzed_file_cause(&self, uri: &Uri) -> UnanalyzedFileCause {
        let file_on_disk = self
            .document_path_for_uri(uri)
            .is_some_and(|path| path.is_file());
        let snapshot_committed = self
            .latest_analysis
            .lock()
            .ok()
            .is_some_and(|value| value.is_some());
        classify_unanalyzed_file(
            file_on_disk,
            self.analysis_health_snapshot().state,
            snapshot_committed,
        )
    }

    /// What the no-evidence hover may say (#11253): a committed snapshot whose
    /// producer outcome is `no_changed_lines` is a clean workspace against its
    /// base; with no snapshot, a queued or running attempt means the result is
    /// on its way rather than missing. An empty-scope outcome (`no_scope`,
    /// `no_behavioral_candidates`) analyzed nothing at all, which is not an
    /// all-clear (#12416).
    fn no_evidence_state(&self) -> NoEvidenceState {
        let committed = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        if let Some(snapshot) = committed {
            let kind = snapshot
                .analysis_outcome
                .as_ref()
                .map(|outcome| outcome.kind);
            // #12416: a session that analyzed nothing must not collapse into
            // the generic analyzed-advice arm; `no_changed_lines` keeps its
            // own clean-workspace arm.
            if let Some(
                kind @ (crate::analysis_outcome::AnalysisOutcomeKind::NoScope
                | crate::analysis_outcome::AnalysisOutcomeKind::NoBehavioralCandidates),
            ) = kind
            {
                let requested_base = self
                    .analysis_config()
                    .and_then(|config| config.base_ref.clone());
                let deletion_only = snapshot.analysis_outcome.as_ref().and_then(|outcome| {
                    deletion_only_scope_disclosure(outcome, requested_base.as_deref())
                });
                return NoEvidenceState::AnalyzedNoScope {
                    kind,
                    requested_base,
                    deletion_only,
                };
            }
            if kind == Some(crate::analysis_outcome::AnalysisOutcomeKind::NoChangedLines) {
                return NoEvidenceState::AnalyzedNoChanges {
                    base: snapshot.base.clone(),
                };
            }
            return NoEvidenceState::Analyzed;
        }
        if matches!(
            self.analysis_health_snapshot().state,
            AnalysisAttemptState::Queued | AnalysisAttemptState::Running
        ) {
            NoEvidenceState::Analyzing
        } else {
            NoEvidenceState::NotAnalyzed
        }
    }

    /// The enabled language labels from the session configuration, for
    /// language-aware no-evidence hover text. Falls back to Rust when the
    /// session configuration is unavailable so the generic wording survives.
    fn configured_language_labels(&self) -> Vec<String> {
        let labels = self.analysis_config().map_or_else(Vec::new, |config| {
            config
                .repo_config
                .languages()
                .enabled()
                .iter()
                .map(|language| language.display_name().to_string())
                .collect()
        });
        if labels.is_empty() {
            vec!["Rust".to_string()]
        } else {
            labels
        }
    }

    /// Whether `uri`'s buffer is quarantined only because it differs from the
    /// analyzed saved content while its bytes equal the file on disk. A cheap
    /// length check precedes the read, so ordinary typing (buffer ahead of
    /// disk) costs one `stat` per change.
    fn buffer_equals_unanalyzed_disk_content(&self, uri: &Uri) -> bool {
        let Some((path, DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)) =
            self.document_quarantine(uri)
        else {
            return false;
        };
        let Some(text) = self.document_text(uri) else {
            return false;
        };
        disk_bytes_equal_text(&path, &text)
    }

    /// The quarantine state of an open document, as `(path, reason)`.
    /// `None` means the document is unknown or clean: its buffer matches the
    /// saved content the committed snapshot analyzed.
    pub(super) fn document_quarantine(
        &self,
        uri: &Uri,
    ) -> Option<(PathBuf, DocumentStalenessReason)> {
        self.disclosed_quarantine(self.quarantine.document_quarantine(uri))
    }

    /// The quarantine reason as disclosed to the client. The ledger records
    /// an out-of-root document as `NoAnalyzedSavedContent` (nothing analyzed
    /// it), but its "save, then refresh" route can never succeed: analysis
    /// covers only the selected root. Name that cause instead. Fails closed:
    /// with no effective root, or a path inside it, the stored reason stays.
    fn disclosed_quarantine(
        &self,
        quarantine: Option<(PathBuf, DocumentStalenessReason)>,
    ) -> Option<(PathBuf, DocumentStalenessReason)> {
        let (path, reason) = quarantine?;
        let reason = disclosed_staleness_reason(self.effective_root().as_deref(), &path, reason);
        Some((path, reason))
    }

    fn document_path_for_uri(&self, uri: &Uri) -> Option<PathBuf> {
        self.quarantine.document_path_for_uri(uri)
    }

    /// Mark the document's withdrawal as disclosed, returning `(path,
    /// reason)` only on the first disclosure of the episode so one episode
    /// emits exactly one disclosure.
    fn mark_withdrawal_disclosed(&self, uri: &Uri) -> Option<(PathBuf, DocumentStalenessReason)> {
        self.disclosed_quarantine(self.quarantine.mark_withdrawal_disclosed(uri))
    }

    /// Mark the pull-side partial-delivery disclosures for one snapshot input
    /// identity as logged. Returns `true` only on the first call for that
    /// identity (#9604 finding 35) so repeated document pulls of the same
    /// committed selection disclose once, matching the workspace report's
    /// per-report dedup. A poisoned lock discloses rather than suppresses.
    fn mark_pull_delivery_disclosed(&self, identity: &str) -> bool {
        let Ok(mut logged) = self.pull_delivery_disclosure_logged_for.lock() else {
            return true;
        };
        if logged.as_deref() == Some(identity) {
            return false;
        }
        *logged = Some(identity.to_string());
        true
    }

    async fn disclose_withdrawal_once(&self, uri: &Uri) {
        if let Some((path, reason)) = self.mark_withdrawal_disclosed(uri) {
            self.client
                .log_message(
                    MessageType::WARNING,
                    quarantine_withdrawal_log_message(&path, reason),
                )
                .await;
        }
    }

    async fn disclose_pull_withdrawal(
        &self,
        snapshot: &AnalysisSnapshot,
        uri: &Uri,
        marker: &PullQuarantine,
    ) {
        if !snapshot.served_diagnostics_for_uri(uri).is_empty()
            && self.quarantine.claim_pull_disclosure(marker)
        {
            self.client
                .log_message(
                    MessageType::WARNING,
                    quarantine_withdrawal_log_message(&marker.path, marker.reason),
                )
                .await;
        }
    }

    /// The diagnostics the committed snapshot serves for one URI under the
    /// stored delivery selection (#1973).
    fn committed_served_diagnostics_for_uri(&self, uri: &Uri) -> Vec<Diagnostic> {
        self.latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone())
            .map(|snapshot| {
                let omissions = snapshot
                    .delivery_selection
                    .as_ref()
                    .map(|selection| selection.document_omissions())
                    .unwrap_or_default();
                delivered_diagnostics_for_uri(&snapshot, uri, &omissions)
            })
            .unwrap_or_default()
    }

    /// #13441: the empty-scope marker is served, not stored, and a clean
    /// open skips the refresh, so a push client opening a document after a
    /// clean snapshot committed would otherwise receive nothing (silence that
    /// reads as an all-clear). Publish the committed marker once on open. It
    /// stands alone: a clean snapshot has no row to withdraw, so no quarantine
    /// marker is stacked on it. A pull client or a latched configuration
    /// failure is left to its existing route.
    async fn serve_empty_scope_marker_on_open(&self, uri: &Uri) {
        if self.pull_diagnostics_enabled() {
            return;
        }
        // Serialize with refresh commits and root transitions, then read the
        // snapshot, so a concurrent clear cannot be followed by a stale marker.
        let _transition = self.workspace_root_transition.lock().await;
        if self.retained_evidence_withdrawal().is_some() {
            return;
        }
        let marker_snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone())
            .is_some_and(|snapshot| snapshot_serves_empty_scope_marker(&snapshot));
        if !marker_snapshot {
            return;
        }
        let items = self.committed_served_diagnostics_for_uri(uri);
        if items.is_empty() {
            return;
        }
        let version = self.with_document_state(uri, |state| {
            if state.buffer_authority_unknown {
                None
            } else {
                state.version
            }
        });
        self.publish_diagnostics(
            uri.clone(),
            items,
            self.negotiated_version(version.flatten()),
        )
        .await;
    }

    fn last_diagnostics_has_any(&self, uri: &Uri) -> bool {
        self.quarantine
            .last_diagnostics
            .lock()
            .ok()
            .and_then(|last| last.get(uri).map(|diagnostics| !diagnostics.is_empty()))
            .unwrap_or(false)
    }

    fn set_last_diagnostics_for_uri(&self, uri: &Uri, diagnostics: Vec<Diagnostic>) {
        // #13441: the empty-scope marker is served, not stored. Recording it
        // as the committed baseline would put the URI in the next refresh's
        // clear set and wipe the marker on a second consecutive clean refresh.
        if !diagnostics.is_empty() && diagnostics.iter().all(is_empty_scope_marker) {
            return;
        }
        if let Ok(mut last) = self.quarantine.last_diagnostics.lock() {
            last.insert(uri.clone(), diagnostics);
        }
    }

    /// Apply a quarantine edge from a document lifecycle event
    /// (open/change/save): entering withdraws the document's line-local
    /// diagnostics, exiting re-serves them from the committed snapshot.
    /// `decision_version` is the document version captured with the
    /// transition decision (#1747) — the store records exactly the
    /// open/change params version, and the save path reads it under the
    /// same lock hold — so the published version cannot be moved by a
    /// concurrent edit after the decision.
    async fn handle_document_quarantine_transition(
        &self,
        uri: &Uri,
        transition: QuarantineTransition,
        decision_version: Option<i32>,
    ) {
        match transition {
            QuarantineTransition::Entered => {
                self.withdraw_document_diagnostics(uri, decision_version)
                    .await;
            }
            QuarantineTransition::Exited { was_disclosed } => {
                self.restore_document_diagnostics(uri, was_disclosed, decision_version)
                    .await;
            }
            QuarantineTransition::ReasonChanged => {
                // Still quarantined, but under a different reason: the
                // marker the client holds names the old one. Re-withdraw so
                // it names the current reason; the once-per-episode
                // disclosure is already recorded and is not repeated.
                self.withdraw_document_diagnostics(uri, decision_version)
                    .await;
            }
            QuarantineTransition::Unchanged => {
                // An edit that advances the version while quarantine holds
                // must re-clear (#1747): the earlier decision-versioned
                // withdrawal is now stale and a version-aware client
                // discards it, which would leave the old diagnostics
                // visible with no follow-up publish. Negotiation-gated so
                // unnegotiated clients see no extra traffic; the withdraw
                // itself suppresses when nothing is visible.
                if self.publish_version_negotiated() && self.document_quarantine(uri).is_some() {
                    self.withdraw_document_diagnostics(uri, decision_version)
                        .await;
                }
            }
        }
    }

    /// Register one save of `uri` (a client `didSave`, or the save implied
    /// by an external rewrite the client reloaded). `prior_change` is the
    /// quarantine edge of a buffer change registered in the same lifecycle
    /// step and not yet published, with the version captured for its
    /// decision; it is folded into the save's edge so that step publishes
    /// once (#15316). If the save cannot be registered, the change edge is
    /// still published on its own so a withdrawal is never lost.
    async fn register_save(
        &self,
        uri: Uri,
        save_text: Option<String>,
        prior_change: Option<(QuarantineTransition, Option<i32>)>,
    ) {
        // Deduplicate by saved-content input identity (#1908): a save whose
        // bytes did not change since the last recorded save cannot change
        // analysis input, so it neither advances the workspace revision nor
        // schedules a refresh. The save event is still disclosed.
        // With includeText: false the save identity would come from the
        // retained buffer — but only while that buffer is still a
        // synchronization authority. After a rejected incremental change
        // (#1746) the client's persisted document may diverge from the frozen
        // buffer, so the save carries no observable identity: adopt none
        // rather than invent one from text the server cannot trust.
        let text = if self.document_buffer_authority_unknown(&uri) {
            save_text.clone()
        } else {
            save_text.clone().or_else(|| self.document_text(&uri))
        };
        let digest = text.as_deref().map(|text| content_digest(text.as_bytes()));
        // Update the per-document saved-content identity and quarantine
        // state first (#1970): the dedup decision below gates the refresh,
        // never the quarantine lift. A save whose buffer again matches the
        // analyzed saved content re-serves the document even when no
        // refresh is scheduled. A failed store lock means the save was never
        // registered; skip every downstream mutation so the store, the
        // dedup ledger, and the committed snapshot cannot diverge.
        let Some((transition, decision_version)) = self.save_document(&uri, digest.clone(), text)
        else {
            if let Some((change, change_version)) = prior_change {
                self.handle_document_quarantine_transition(&uri, change, change_version)
                    .await;
            }
            self.client
                .log_message(
                    MessageType::ERROR,
                    "ripr didSave dropped: the document store is unavailable; the save was not registered and no refresh was scheduled",
                )
                .await;
            return;
        };
        let transition = prior_change.map_or(transition, |(change, _)| change.then(transition));
        if let Some(digest) = &digest
            && self.saved_content_digest_matches(&uri, digest)
        {
            self.handle_document_quarantine_transition(&uri, transition, decision_version)
                .await;
            self.client
                .log_message(
                    MessageType::INFO,
                    "ripr didSave deduplicated: saved content is unchanged since the last recorded save; no refresh scheduled",
                )
                .await;
            return;
        }
        // Only the saved document's own resolution can change; a deduplicated
        // save returned above and leaves every cached key warm.
        self.invalidate_rust_index_key(&uri);
        match digest {
            Some(digest) => self.record_saved_content_digest_and_advance(&uri, digest),
            None => self.advance_workspace_revision(),
        }
        self.handle_document_quarantine_transition(&uri, transition, decision_version)
            .await;
        // Interactive path: defer the seam inventory (RIPR-SPEC-0105).
        // Diff-scoped findings are complete; seams run on explicit refresh only.
        self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::DidSave)
            .await;
    }

    /// Withdraw a dirty document's line-local diagnostics (#1970/#7771):
    /// publish one Information marker naming the quarantine reason and
    /// restore route (push delivery) and disclose the withdrawal once per
    /// episode. A document with nothing served stays silent — there is no
    /// stale line identity to withdraw.
    async fn withdraw_document_diagnostics(&self, uri: &Uri, decision_version: Option<i32>) {
        // #13441: the served empty-scope marker is not line-local evidence,
        // so an unsaved edit on a clean tree has nothing to withdraw.
        let had_visible = self
            .committed_served_diagnostics_for_uri(uri)
            .iter()
            .any(|diagnostic| !is_empty_scope_marker(diagnostic))
            || self.last_diagnostics_has_any(uri);
        if !had_visible {
            return;
        }
        self.disclose_withdrawal_once(uri).await;
        let items = self
            .document_quarantine(uri)
            .map(|(_, reason)| withdrawn_quarantine_diagnostics(reason))
            .unwrap_or_default();
        if !self.pull_diagnostics_enabled() {
            let version = self.negotiated_version(decision_version);
            self.publish_diagnostics(uri.clone(), items.clone(), version)
                .await;
        }
        self.set_last_diagnostics_for_uri(uri, items);
    }

    /// Re-serve a document whose quarantine lifted (#1970): the buffer again
    /// matches the analyzed saved content, so the committed snapshot's
    /// line-local diagnostics are valid for the client's buffer.
    async fn restore_document_diagnostics(
        &self,
        uri: &Uri,
        was_disclosed: bool,
        decision_version: Option<i32>,
    ) {
        // #8731/#8732 review: a quarantine exit re-serves the retained
        // snapshot, but a latched configuration failure has withdrawn it
        // from service — publishing here would revive pre-failure findings
        // the withdrawal marker replaced (a dirty-then-clean edit would
        // otherwise bring the stale payload back mid-failure). Republish
        // the withdrawal marker under the same guard that serializes
        // commit retraction, and keep the URI tracked so the first
        // post-repair commit retracts it. The committed baseline stays
        // untouched: the client's view is the marker, not these findings.
        if !self.pull_diagnostics_enabled() {
            let transition = self.workspace_root_transition.lock().await;
            if let Some(recovery) = self.retained_evidence_withdrawal() {
                let signature = Self::pending_push_marker_signature(&recovery, true);
                let items = analysis_pending_withdrawal_diagnostics(recovery);
                let version = self.negotiated_version(decision_version);
                // Always republish: the quarantine entry replaced the
                // client's withdrawal marker with a dirty-buffer marker
                // without touching the tracked signature, so an equal
                // signature does not mean the client still shows it.
                if let Ok(mut pending) = self.pending_push_marker_uris.lock() {
                    pending.insert(uri.clone(), signature);
                }
                self.publish_diagnostics(uri.clone(), items, version).await;
                drop(transition);
                return;
            }
            drop(transition);
        }
        let diagnostics = self.committed_served_diagnostics_for_uri(uri);
        if !self.pull_diagnostics_enabled() {
            let version = self.negotiated_version(decision_version);
            self.publish_diagnostics(uri.clone(), diagnostics.clone(), version)
                .await;
        }
        self.set_last_diagnostics_for_uri(uri, diagnostics);
        if was_disclosed && let Some(path) = self.document_path_for_uri(uri) {
            self.client
                .log_message(MessageType::INFO, quarantine_restored_log_message(&path))
                .await;
        }
    }

    /// The per-batch publication decision for one URI: pending quarantine,
    /// bound version and current quarantine, from one state projection. A
    /// URI with no stored state reads through the latch-aware accessor, so an
    /// untracked overflow buffer is withdrawn rather than published
    /// (#11666).
    fn transaction_publication_projection(
        &self,
        uri: &Uri,
        pending_analyzed: &BTreeMap<Uri, Option<String>>,
    ) -> (
        Option<(PathBuf, DocumentStalenessReason)>,
        Option<i32>,
        bool,
    ) {
        let (pending, version, is_quarantined) = self
            .with_document_state(uri, |state| {
                let pending = quarantine_for_pending_from_state(state, pending_analyzed);
                let version = if state.buffer_authority_unknown {
                    None
                } else {
                    state.version
                };
                (pending, version, quarantine_from_state(state).is_some())
            })
            .unwrap_or((None, None, false));
        (self.disclosed_quarantine(pending), version, is_quarantined)
    }

    #[cfg(test)]
    pub(super) fn transaction_publication_projection_for_test(
        &self,
        uri: &Uri,
    ) -> (bool, Option<i32>, bool) {
        let (pending, version, quarantined) =
            self.transaction_publication_projection(uri, &BTreeMap::new());
        (pending.is_some(), version, quarantined)
    }

    /// Publish one document's selection-filtered diagnostics during a
    /// refresh transaction, honoring the dirty-buffer quarantine against the
    /// transaction's pending analyzed identity (#1970/#7771): a document
    /// quarantined under the pending identity is published as the
    /// quarantine marker and its withdrawal disclosed, instead of receiving
    /// saved-state line-local diagnostics whose line identity no longer
    /// matches the client's buffer. Does not touch `last_diagnostics`; the
    /// refresh transaction commit owns that baseline.
    async fn publish_served_diagnostics_for_transaction(
        &self,
        uri: &Uri,
        diagnostics: Vec<Diagnostic>,
        pending_analyzed: &BTreeMap<Uri, Option<String>>,
    ) {
        // One projection couples the quarantine decision to the bound
        // version (#1747): both derive from one read, so a concurrent
        // edit cannot make analyzed diagnostics look current. Unknown
        // buffer authority binds no version (see the pending-entered
        // pass).
        let (pending_quarantine, raw_version, is_quarantined) =
            self.transaction_publication_projection(uri, pending_analyzed);
        let version = self.negotiated_version(raw_version);
        if pending_quarantine.is_some() {
            if !diagnostics.is_empty() {
                // When the quarantine episode is already registered the
                // once-per-episode marker applies; a pending-entered episode
                // is disclosed by the pending_entered publication pass (or
                // here directly when the batch covers it) and marked at
                // commit.
                if is_quarantined {
                    self.disclose_withdrawal_once(uri).await;
                } else if let Some((path, reason)) = pending_quarantine.as_ref() {
                    self.client
                        .log_message(
                            MessageType::WARNING,
                            quarantine_withdrawal_log_message(path, *reason),
                        )
                        .await;
                }
            }
            let items = pending_quarantine
                .map(|(_, reason)| withdrawn_quarantine_diagnostics(reason))
                .unwrap_or_default();
            self.publish_diagnostics(uri.clone(), items, version).await;
            return;
        }
        self.publish_diagnostics(uri.clone(), diagnostics, version)
            .await;
    }

    fn saved_content_digest_matches(
        &self,
        uri: &tower_lsp_server::ls_types::Uri,
        digest: &str,
    ) -> bool {
        self.quarantine.saved_content_digest_matches(uri, digest)
    }

    /// Record a save digest and advance the workspace revision as one step,
    /// stamping the digest with the exact revision this advance produces. The
    /// record lands before any refresh for the revision can be scheduled, so a
    /// fast failure cannot precede it, and a concurrent advance cannot make
    /// the stamp an under-estimate.
    fn record_saved_content_digest_and_advance(
        &self,
        uri: &tower_lsp_server::ls_types::Uri,
        digest: String,
    ) {
        let Ok(mut revision) = self.workspace_revision.lock() else {
            return;
        };
        let next = revision.saturating_add(1);
        self.quarantine
            .record_saved_content_digest(uri, digest, next);
        *revision = next;
    }

    /// Drop the save digests no published snapshot has covered. Called when a
    /// refresh ends without publishing and without a successor (failed,
    /// cancelled, deadline-exceeded, never started): nothing analyzed those
    /// bytes, so an identical re-save must retry (#9366). Digests a published
    /// snapshot covered stay, so unrelated unchanged saves still dedup.
    fn invalidate_uncovered_save_digests(&self) {
        let covered = self
            .last_published_workspace_revision
            .load(Ordering::Acquire);
        self.quarantine.retain_covered_digests(covered);
    }

    pub(super) fn hover_for_position(&self, params: &HoverParams) -> Option<Hover> {
        // Capture health before any snapshot lock: completion records health
        // while reading the snapshot. Every retained-evidence branch uses
        // this same lifecycle projection without reversing that lock order.
        let health = self.analysis_health_for_currentness();
        let with_status = |hover, snapshot: &AnalysisSnapshot| {
            let effective = self.effective_health_for_snapshot(health.clone(), snapshot);
            hover_with_analysis_health(hover, snapshot, &effective)
        };
        let uri = &params.text_document_position_params.text_document.uri;
        let position = &params.text_document_position_params.position;
        // A quarantined (dirty-buffer) document has no valid saved-state
        // line identity (#1970): do not hover stale line-local evidence.
        if self.document_quarantine(uri).is_some() {
            return None;
        }
        // Clone the snapshot Arc and release the lock before rendering: the
        // seam hover assembles the repair card (#4668), which resolves the
        // live repository head and the attempt inventory — blocking I/O
        // that must not hold the snapshot mutex against refresh commits
        // and concurrent hovers.
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone));
        if let Some(snapshot) = snapshot
            && let Some(diagnostics) = snapshot.diagnostics_for_uri(uri)
        {
            // Walk every diagnostic that covers the cursor, not just
            // the first. When seamDiagnostics is enabled a Finding
            // diagnostic can overlap a seam diagnostic on the same
            // line, and findings are pushed before seams in the
            // diagnostic batch — first-match scanning would silently
            // shadow the new seam-evidence hover. Prefer the
            // seam-bearing diagnostic, then the finding-bearing one.
            // Caught by chatgpt-codex on PR #242.
            let mut overlapping: Vec<&Diagnostic> = diagnostics
                .iter()
                .filter(|d| diagnostic_covers_position(d, position))
                .collect();
            // A line-level diagnostic covers its whole line, so it must not
            // shadow a column-precise one the cursor is on.
            overlapping.sort_by_key(|d| super::hover::is_line_level_range(&d.range));
            for diagnostic in &overlapping {
                if let Some(seam) = snapshot.classified_seam_for_diagnostic(diagnostic) {
                    return Some(with_status(
                        classified_seam_hover_response(seam, diagnostic, Some(&snapshot)),
                        &snapshot,
                    ));
                }
            }
            // A producer-backed gap decision is more specific than the
            // overlapping language finding: it carries the bounded repair,
            // verification, and receipt route the user asked to inspect.
            // Prefer it before the generic finding hover while retaining seam
            // evidence as the highest-priority structural projection.
            for diagnostic in &overlapping {
                if is_gap_diagnostic(diagnostic) {
                    return Some(with_status(
                        diagnostic_hover_response(diagnostic),
                        &snapshot,
                    ));
                }
            }
            for diagnostic in &overlapping {
                if let Some(finding) = snapshot.finding_for_diagnostic(diagnostic) {
                    // #15335: removed lines of one run share this position;
                    // the hover lists the others with their old-file lines.
                    let others: Vec<&crate::domain::Finding> = overlapping
                        .iter()
                        .filter_map(|other| snapshot.finding_for_diagnostic(other))
                        .filter(|other| other.id != finding.id)
                        .collect();
                    return Some(with_status(
                        super::hover::finding_hover_response_among(finding, diagnostic, &others),
                        &snapshot,
                    ));
                }
            }
            if let Some(diagnostic) = overlapping.first() {
                return Some(with_status(
                    diagnostic_hover_response(diagnostic),
                    &snapshot,
                ));
            }
        }
        // No published diagnostic covers the cursor, but the code lens on
        // this line may still show snapshot findings (route-less or exposed
        // findings the actionable profile does not publish). Describe those
        // instead of falling back to the generic CLI pointer.
        if let Ok(snapshot) = self.latest_analysis.lock()
            && let Some(snapshot) = snapshot.as_ref()
        {
            // A finding that already has a published diagnostic is described
            // by that diagnostic's hover; list only the unpublished ones.
            let published = snapshot
                .diagnostics_for_uri(uri)
                .into_iter()
                .flatten()
                .filter_map(|diagnostic| snapshot.finding_for_diagnostic(diagnostic))
                .map(|finding| finding.id.as_str())
                .collect::<BTreeSet<_>>();
            let findings = super::lens::lens_findings_at_line(uri, snapshot, position.line)
                .into_iter()
                .filter(|finding| !published.contains(finding.id.as_str()))
                .collect::<Vec<_>>();
            if !findings.is_empty() {
                return Some(with_status(
                    super::hover::line_findings_hover_response(
                        &findings,
                        snapshot.diagnostic_profile,
                        &self.client_feature_profile(),
                    ),
                    snapshot,
                ));
            }
        }

        let Ok(last_diagnostics) = self.quarantine.last_diagnostics.lock() else {
            return None;
        };
        let diagnostics = last_diagnostics.get(uri)?;
        diagnostic_at_position(diagnostics, position).map(diagnostic_hover_response)
    }
}

/// Which invalidation paths one `workspace/didChangeWatchedFiles` batch
/// drives.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct WatchedFileChanges {
    pub(super) config_changed: bool,
    pub(super) workspace_graph_changed: bool,
    /// A TypeScript detection input (root `tsconfig.json`/`jsconfig.json` or
    /// detectable TypeScript source) changed. The adapter reads `tsconfig`
    /// path aliases and indexes sources even when it is already enabled, so
    /// the analysis input is invalidated and refreshed even if the reloaded
    /// configuration is unchanged.
    pub(super) typescript_input_changed: bool,
    /// A non-buffer diagnostics input changed without changing configuration
    /// or the Cargo graph: only a diagnostics refresh is needed (#4896).
    pub(super) diagnostics_input_changed: bool,
}

/// Root `.git/HEAD`: a branch checkout moves it without touching any open
/// buffer, and the current checkout is a diagnostics input.
const GIT_HEAD_WATCH_PATH: &str = ".git/HEAD";

/// Root-relative non-buffer inputs that change published diagnostics
/// without reloading configuration or invalidating the workspace graph
/// (#4896). Only these exact root paths qualify: a nested ledger or
/// `.git/HEAD` belongs to another checkout, not this workspace's inputs.
const DIAGNOSTICS_INPUT_PATHS: [&str; 2] = [DEFAULT_GAP_DECISION_LEDGER_OUT, GIT_HEAD_WATCH_PATH];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WorkspaceInputKind {
    CargoGraph,
    /// Canonical root Python project-marker file: the first no-config
    /// detection input class (#3503).
    PythonProjectMarker,
    /// Detectable Python source below a root `src`/`tests` directory: the
    /// second no-config detection input class (#3553). Watched through
    /// detectable-file events because watched-file globs cannot express
    /// directory presence.
    PythonSourcePresence,
    /// Canonical root `tsconfig.json`/`jsconfig.json`: the TypeScript
    /// no-config detection marker class.
    TypescriptProjectMarker,
    /// Detectable TypeScript source below a root `src`/`tests` directory.
    TypescriptSourcePresence,
    /// Package-led JavaScript detection input (#11336): root `package.json`,
    /// or a detectable JS/TS source file at the root or below `src`/`test`/
    /// `tests`. Presence-only like the source classes: a content-only edit is
    /// not an input.
    JavascriptPackagePresence,
    /// Root gap decision ledger or root `.git/HEAD` (#4896): diagnostics
    /// read both on every refresh, but neither is a configuration or
    /// workspace-graph input.
    DiagnosticsInput,
}

impl WorkspaceInputKind {
    fn reloads_repository_config(self) -> bool {
        matches!(
            self,
            Self::PythonProjectMarker
                | Self::PythonSourcePresence
                | Self::TypescriptProjectMarker
                | Self::TypescriptSourcePresence
                | Self::JavascriptPackagePresence
        )
    }

    fn invalidates_workspace_graph(self) -> bool {
        matches!(self, Self::CargoGraph)
    }
}

/// Whether `path` is the root file at `relative`, a `/`-separated
/// root-relative path. Components are joined one at a time so multi-segment
/// paths use the platform separator.
fn path_matches_root_file(root: &Path, path: &Path, relative: &str) -> bool {
    let expected = relative
        .split('/')
        .fold(root.to_path_buf(), |expected, component| {
            expected.join(component)
        });
    let Ok(expected) = file_uri_for_path(&expected) else {
        return false;
    };
    let Ok(actual) = file_uri_for_path(path) else {
        return false;
    };
    file_uris_match(&expected, &actual)
}

fn workspace_input_kind(root: &Path, path: &Path) -> Option<WorkspaceInputKind> {
    if !path_is_within_root(root, path) {
        return None;
    }
    if DIAGNOSTICS_INPUT_PATHS
        .iter()
        .any(|relative| path_matches_root_file(root, path, relative))
    {
        return Some(WorkspaceInputKind::DiagnosticsInput);
    }
    let name = path.file_name().and_then(|name| name.to_str())?;
    if matches!(name, "Cargo.toml" | "Cargo.lock") {
        return Some(WorkspaceInputKind::CargoGraph);
    }
    if let Some(marker) = python_project_marker_name(name)
        && path_matches_root_file(root, path, marker)
    {
        return Some(WorkspaceInputKind::PythonProjectMarker);
    }
    if let Some(marker) = typescript_project_marker_name(name)
        && path_matches_root_file(root, path, marker)
    {
        return Some(WorkspaceInputKind::TypescriptProjectMarker);
    }
    if path_is_detectable_source_dir_python(root, path) {
        return Some(WorkspaceInputKind::PythonSourcePresence);
    }
    if path_is_detectable_source_dir_typescript(root, path) {
        return Some(WorkspaceInputKind::TypescriptSourcePresence);
    }
    if let Some(manifest) = javascript_led_manifest_name(name)
        && path_matches_root_file(root, path, manifest)
    {
        return Some(WorkspaceInputKind::JavascriptPackagePresence);
    }
    if path_is_detectable_package_source(root, path) {
        return Some(WorkspaceInputKind::JavascriptPackagePresence);
    }
    nested_package_input_kind(root, path)
}

/// The TypeScript/JavaScript detection inputs of a package below the root
/// (#15988). The detector's own path form decides, so the watcher and
/// `detect_nested_typescript_package` cannot drift.
#[cfg(feature = "lang-typescript")]
fn nested_package_input_kind(root: &Path, path: &Path) -> Option<WorkspaceInputKind> {
    use crate::config::NestedDetectionInput;
    let relative = root_relative_components(root, path)?;
    Some(
        match crate::config::nested_typescript_detection_input(&relative)? {
            NestedDetectionInput::ProjectMarker => WorkspaceInputKind::TypescriptProjectMarker,
            NestedDetectionInput::TypescriptSource => WorkspaceInputKind::TypescriptSourcePresence,
            NestedDetectionInput::PackageLedPresence => {
                WorkspaceInputKind::JavascriptPackagePresence
            }
        },
    )
}

#[cfg(not(feature = "lang-typescript"))]
fn nested_package_input_kind(_root: &Path, _path: &Path) -> Option<WorkspaceInputKind> {
    None
}

/// Package-led JavaScript form of [`path_is_detectable_source_dir_typescript`]:
/// a detectable JS/TS source file directly at the root or below a root
/// `src`/`test`/`tests` directory, outside dot-directories and the excluded
/// directories, exactly as `detect_javascript_led_root` walks. Presence-only.
fn path_is_detectable_package_source(root: &Path, path: &Path) -> bool {
    let Some(relative) = root_relative_components(root, path) else {
        return false;
    };
    let Some((file_name, directories)) = relative.split_last() else {
        return false;
    };
    if !is_detectable_package_source_name(file_name) {
        return false;
    }
    let Some((marker, below)) = directories.split_first() else {
        return true;
    };
    javascript_led_source_dir_marker_name(marker).is_some()
        && below
            .iter()
            .all(|dir| !dir.starts_with('.') && !is_typescript_excluded_dir_everywhere(dir))
}

/// TypeScript form of [`path_is_detectable_source_dir_python`]: a detectable
/// TypeScript source file below a root `src`/`tests` directory, outside the
/// excluded directories. Presence-only; the file is never read.
fn path_is_detectable_source_dir_typescript(root: &Path, path: &Path) -> bool {
    let Some(relative) = root_relative_components(root, path) else {
        return false;
    };
    let Some((marker, below)) = relative.split_first() else {
        return false;
    };
    if typescript_source_dir_marker_name(marker).is_none() {
        return false;
    }
    let Some((file_name, directories)) = below.split_last() else {
        return false;
    };
    directories
        .iter()
        .all(|dir| !is_typescript_excluded_dir_everywhere(dir))
        && is_detectable_typescript_source_name(file_name)
}

/// Whether `path` resolves below the workspace root to a detectable Python
/// source file at the root or under a root source-directory marker (`src` or
/// `tests`), classified with the canonical detector vocabulary —
/// source-directory marker, excluded directories, generated file names,
/// `.py` extension. Presence-only: the file is never read, so deleted files
/// classify the same as created ones.
fn path_is_detectable_source_dir_python(root: &Path, path: &Path) -> bool {
    let Some(relative) = root_relative_components(root, path) else {
        return false;
    };
    if relative.len() == 1 {
        return is_detectable_python_source_name(&relative[0]);
    }
    let Some((marker, below)) = relative.split_first() else {
        return false;
    };
    if python_source_dir_marker_name(marker).is_none() {
        return false;
    }
    let Some((file_name, directories)) = below.split_last() else {
        return false;
    };
    directories
        .iter()
        .all(|dir| !is_python_excluded_dir_everywhere(dir))
        && is_detectable_python_source_name(file_name)
}

/// Root-relative components of `path` when `path` sits below `root`. Root
/// components compare with the platform path rule (case-insensitive on
/// Windows and macOS), mirroring the LSP URI authority's containment rule. `.` and
/// `..` resolve on both sides first, including a root this process built
/// with a relative join (`crates/ripr/../..`). A collapsed file URI and
/// that uncollapsed root are the same directory.
fn root_relative_components(root: &Path, path: &Path) -> Option<Vec<String>> {
    root_relative_components_on(
        root,
        path,
        crate::output::path::host_paths_case_insensitive(),
    )
}

fn root_relative_components_on(
    root: &Path,
    path: &Path,
    case_insensitive: bool,
) -> Option<Vec<String>> {
    let root = super::uri::normalize_path(root);
    let path = super::uri::normalize_path(path);
    fn component_names(path: &Path) -> Vec<Option<String>> {
        path.components()
            .filter(|component| {
                !matches!(
                    component,
                    std::path::Component::Prefix(_) | std::path::Component::RootDir
                )
            })
            .map(|component| component.as_os_str().to_str().map(str::to_string))
            .collect()
    }

    let root_names = component_names(&root);
    let path_names = component_names(&path);
    if path_names.len() < root_names.len() {
        return None;
    }
    for (expected, actual) in root_names.iter().zip(path_names.iter()) {
        let (Some(expected), Some(actual)) = (expected, actual) else {
            return None;
        };
        let key = |name: &str| {
            crate::output::path::path_identity_key_on(Path::new(name), false, case_insensitive)
        };
        let matched = key(expected) == key(actual);
        if !matched {
            return None;
        }
    }
    let mut relative = Vec::new();
    for name in &path_names[root_names.len()..] {
        let Some(name) = name else {
            return None;
        };
        if name == "." {
            continue;
        }
        if name == ".." {
            relative.pop();
            continue;
        }
        relative.push(name.clone());
    }
    Some(relative)
}

/// Return whether a watched path can change the effective analysis input.
/// Cargo inputs remain recursive for workspace members. The diagnostics
/// inputs (root gap ledger, root `.git/HEAD`) and the Python inputs
/// are root-scoped — root marker presence and detectable `.py` source at the
/// root or below root `src`/`tests` drive configuration reloads. Python in
/// arbitrary child trees is not a detection input and stays unwatched.
pub(super) fn workspace_input_path_is_relevant(root: &Path, path: &Path) -> bool {
    workspace_input_kind(root, path).is_some()
}

/// Dynamic watcher registrations for the configuration and graph inputs.
/// The root-anchored diagnostics inputs register separately
/// (`diagnostics_input_watchers`) because they follow root transitions.
fn workspace_input_watchers() -> Vec<LSPAny> {
    std::iter::once(CONFIG_FILE_NAME)
        .chain(["Cargo.toml", "Cargo.lock"])
        .chain(PYTHON_PROJECT_MARKERS.iter().copied())
        .chain(TYPESCRIPT_PROJECT_MARKERS.iter().copied())
        .map(|name| serde_json::json!({"globPattern": format!("**/{name}")}))
        .chain(PYTHON_SOURCE_DIR_MARKERS.iter().map(|dir| {
            // Root-scoped relative glob: relative patterns resolve against
            // the workspace root and `**` matches zero or more segments, so
            // this covers `<root>/dir/**/*.py` only — never a workspace-wide
            // `**/*.py` watcher. Directory presence itself is not watchable;
            // detectable-file events are the transport hint, and the reload
            // path's config comparison stays the semantic authority.
            serde_json::json!({"globPattern": format!("{dir}/**/*.py")})
        }))
        .chain(TYPESCRIPT_SOURCE_DIR_MARKERS.iter().map(|dir| {
            // Same root-scoped shape for the TypeScript detection extensions.
            serde_json::json!({"globPattern": format!("{dir}/**/*.{{ts,tsx,mts,cts}}")})
        }))
        .chain(JAVASCRIPT_LED_MANIFESTS.iter().map(|manifest| {
            // Package-led JavaScript detection (#11336): the root manifest
            // plus JS/TS source at the root or below its source directories.
            serde_json::json!({"globPattern": *manifest})
        }))
        .chain(javascript_led_source_globs())
        .collect()
}

/// Globs for the detection inputs of packages below the root (#15988), the
/// transport for [`nested_package_input_kind`]: TypeScript source in a
/// directory one level down, and in a workspace container's packages that
/// plus the package-led JavaScript manifest and source. Project markers are
/// already watched recursively. Empty when the adapter is compiled out.
/// Root-relative: [`nested_package_watchers`] anchors them.
fn nested_package_globs() -> Vec<String> {
    if TYPESCRIPT_WORKSPACE_CONTAINERS.is_empty() {
        return Vec::new();
    }
    let containers = format!("{{{}}}/*", TYPESCRIPT_WORKSPACE_CONTAINERS.join(","));
    let typescript = "{ts,tsx,mts,cts}";
    let package_source = crate::analysis::TYPESCRIPT_SOURCE_EXTENSIONS
        .iter()
        .chain(crate::analysis::JAVASCRIPT_SOURCE_EXTENSIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(",");
    let mut globs = Vec::new();
    for dir in TYPESCRIPT_SOURCE_DIR_MARKERS {
        globs.push(format!("*/{dir}/**/*.{typescript}"));
        globs.push(format!("{containers}/{dir}/**/*.{typescript}"));
    }
    for manifest in JAVASCRIPT_LED_MANIFESTS {
        globs.push(format!("{containers}/{manifest}"));
    }
    globs.push(format!("{containers}/*.{{{package_source}}}"));
    for dir in JAVASCRIPT_LED_SOURCE_DIRS {
        globs.push(format!("{containers}/{dir}/**/*.{{{package_source}}}"));
    }
    globs
}

/// [`nested_package_globs`] anchored at the root, registered with the root
/// diagnostics inputs so they follow root transitions. A client such as VS
/// Code matches a string glob against the absolute path, so a bare relative
/// string never reports a created file; `root_uri` anchors a
/// `RelativePattern`, and without it `absolute_root` (glob-safe, validated by
/// the caller) prefixes each pattern.
fn nested_package_watchers(root_uri: Option<&Uri>, absolute_root: &str) -> Vec<LSPAny> {
    nested_package_globs()
        .into_iter()
        .map(|pattern| match root_uri {
            Some(base) => serde_json::json!({
                "globPattern": {"baseUri": base.as_str(), "pattern": pattern}
            }),
            None => serde_json::json!({"globPattern": format!("{absolute_root}/{pattern}")}),
        })
        .collect()
}

/// Whether a watched event that no input kind names can still change
/// no-config detection (#15988), so the configuration reload should run and
/// its comparison decide. Two shapes, both read through
/// [`workspace_input_kind`] so they follow the detector:
///
/// - a `Cargo.toml` created or deleted beside a package-led manifest: with a
///   Cargo manifest only `src` counts as the package's JavaScript source
///   (#11418);
/// - a deleted path that could be a folder holding detection inputs. A folder
///   removed as one entry is reported as the folder, not as the files it
///   held, so the test is whether a project marker or a source file directly
///   inside it would be an input.
///
/// A content-only change is never one of these.
fn event_may_change_detection_unclassified(root: &Path, path: &Path, typ: FileChangeType) -> bool {
    if typ == FileChangeType::CHANGED || !path_is_within_root(root, path) {
        return false;
    }
    let reloads = |candidate: &Path| {
        workspace_input_kind(root, candidate)
            .is_some_and(WorkspaceInputKind::reloads_repository_config)
    };
    if path.file_name().is_some_and(|name| name == "Cargo.toml") {
        return JAVASCRIPT_LED_MANIFESTS
            .iter()
            .any(|manifest| reloads(&path.with_file_name(manifest)));
    }
    typ == FileChangeType::DELETED
        && workspace_input_kind(root, path).is_none()
        && TYPESCRIPT_PROJECT_MARKERS
            .iter()
            .copied()
            .chain(["index.ts", "index.js"])
            .any(|inside| reloads(&path.join(inside)))
}

/// Root-scoped globs for the package-led JavaScript source files: direct
/// children of the root plus each `JAVASCRIPT_LED_SOURCE_DIRS` subtree. Empty
/// when the adapter is compiled out, like the other detection inputs.
fn javascript_led_source_globs() -> Vec<LSPAny> {
    if JAVASCRIPT_LED_MANIFESTS.is_empty() {
        return Vec::new();
    }
    let extensions = crate::analysis::TYPESCRIPT_SOURCE_EXTENSIONS
        .iter()
        .chain(crate::analysis::JAVASCRIPT_SOURCE_EXTENSIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(",");
    std::iter::once(format!("*.{{{extensions}}}"))
        .chain(
            JAVASCRIPT_LED_SOURCE_DIRS
                .iter()
                .map(|dir| format!("{dir}/**/*.{{{extensions}}}")),
        )
        .map(|glob| serde_json::json!({"globPattern": glob}))
        .collect()
}

/// Watchers for the diagnostics inputs of `root` (#4896): exactly the root
/// ledger, root `.git/HEAD`, and direct root Python source, never nested
/// copies. Clients such as VS Code match string globs against absolute paths,
/// so a bare relative string
/// never fires; the patterns are a `RelativePattern` anchored at the root
/// when the client supports it, otherwise absolute string globs. Returns
/// `Err` when no reliable pattern exists; `workspace_input_kind` stays the
/// semantic authority over which events count.
fn diagnostics_input_watchers(
    root: &Path,
    relative_pattern_support: bool,
) -> Result<Vec<LSPAny>, String> {
    anchored_input_watchers(
        root,
        relative_pattern_support,
        DIAGNOSTICS_INPUT_PATHS.iter().copied().chain(["*.py"]),
    )
}

fn anchored_input_watchers<'a>(
    root: &Path,
    relative_pattern_support: bool,
    patterns: impl Iterator<Item = &'a str>,
) -> Result<Vec<LSPAny>, String> {
    if relative_pattern_support {
        let base = file_uri_for_path(root)?;
        return Ok(patterns
            .map(|relative| {
                serde_json::json!({
                    "globPattern": {"baseUri": base.as_str(), "pattern": relative}
                })
            })
            .collect());
    }
    // Display/glob text, not an identity key: lossy for non-UTF-8, `\`
    // rewritten only on Windows (a Unix `\` is a filename byte).
    let absolute = crate::output::path::path_display_lossy(root);
    // Glob syntax has no portable escape, so a root containing
    // metacharacters would match other paths or none at all.
    if absolute.contains(['*', '?', '[', ']', '{', '}']) {
        return Err(format!(
            "workspace root {absolute} contains glob metacharacters"
        ));
    }
    let absolute = absolute.trim_end_matches('/');
    Ok(patterns
        .map(|relative| serde_json::json!({"globPattern": format!("{absolute}/{relative}")}))
        .collect())
}

#[cfg(test)]
mod flat_python_watch_tests;
#[cfg(test)]
mod reftable_watch_tests;

#[cfg(test)]
mod workspace_input_tests;

struct RefreshCancellationGuard<'a> {
    backend: &'a Backend,
    scheduler: &'a RefreshScheduler,
    idle: &'a Notify,
    request: RefreshRequest,
    armed: bool,
}

impl<'a> RefreshCancellationGuard<'a> {
    fn new(
        backend: &'a Backend,
        scheduler: &'a RefreshScheduler,
        idle: &'a Notify,
        request: RefreshRequest,
    ) -> Self {
        Self {
            backend,
            scheduler,
            idle,
            request,
            armed: true,
        }
    }

    fn update(&mut self, request: RefreshRequest) {
        self.request = request;
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RefreshCancellationGuard<'_> {
    fn drop(&mut self) {
        if self.armed && self.scheduler.cancel(&self.request) {
            self.backend.mark_attempt_cancelled(&self.request);
            // The refresh loop is being dropped mid-flight (e.g. the
            // dispatcher cancelled the future), so its outcome-based end
            // never runs. Terminate this generation's token plus any queued
            // token the scheduler just cancelled. Best-effort: the send is
            // spawned because Drop is synchronous; the tracker's registry
            // keeps the end exactly-once.
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let progress = Arc::clone(&self.backend.progress);
                let generation = self.request.generation;
                runtime.spawn(async move {
                    progress
                        .end(generation, AnalysisProgressEnd::Cancelled)
                        .await;
                    progress.end_queued(AnalysisProgressEnd::Cancelled).await;
                });
            }
            // Invariant: guard drops outside a current tokio runtime (sync
            // teardown) skip the best-effort end entirely. That is accepted
            // rather than hidden: the tracker's registry never emits a second
            // end, and a skipped end only leaves the client without a terminal
            // for a generation that never produced diagnostics.
            self.idle.notify_waiters();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RefreshLogSummary {
    generation: u64,
    duration: Duration,
    diagnostics: usize,
    files: usize,
    findings: usize,
    preview_findings: usize,
    static_limits: usize,
    seam_diagnostics: usize,
    gap_artifacts: usize,
    actionable_gap_artifacts: usize,
    preview_gap_artifacts: usize,
    no_action_gap_artifacts: usize,
    gap_static_limits: usize,
    gap_artifact_rejections: usize,
    gap_artifact_rejection_kinds: Vec<&'static str>,
    withheld_unknown: usize,
    withheld_preview: usize,
    withheld_gap: usize,
    enabled_languages: usize,
    enabled_language_names: Vec<&'static str>,
    /// #12416: the committed snapshot's typed outcome kind, appended to the
    /// completion line so a no-scope refresh never reads as an ordinary run.
    /// `None` when the snapshot carries no typed outcome (no token is
    /// invented).
    analysis_outcome_kind: Option<crate::analysis_outcome::AnalysisOutcomeKind>,
    /// #12416: the not-all-clear scope sentence under the MCP
    /// `empty_scope_hint` gate, carried for the deduplicated post-commit
    /// human disclosure. `None` for a populated or complete-clean scope.
    scope_disclosure: Option<String>,
}

impl RefreshLogSummary {
    pub(super) fn from_snapshot(
        generation: u64,
        snapshot: &AnalysisSnapshot,
        requested_base: Option<&str>,
    ) -> Self {
        let duration = match snapshot.refresh.duration {
            Some(duration) => duration,
            None => Duration::ZERO,
        };
        Self {
            generation,
            duration,
            diagnostics: snapshot.diagnostic_count(),
            files: snapshot.diagnostic_uri_count(),
            findings: snapshot.finding_count(),
            preview_findings: snapshot
                .findings
                .iter()
                .filter(|finding| {
                    finding
                        .language_status
                        .as_ref()
                        .is_some_and(|status| status.as_str() == "preview")
                })
                .count(),
            static_limits: snapshot
                .findings
                .iter()
                .filter(|finding| finding.static_limit_kind.is_some())
                .count(),
            seam_diagnostics: snapshot.seam_diagnostic_count(),
            gap_artifacts: snapshot.gap_artifacts.len(),
            actionable_gap_artifacts: snapshot
                .gap_artifacts
                .iter()
                .filter(|artifact| artifact.is_actionable_gap())
                .count(),
            preview_gap_artifacts: snapshot
                .gap_artifacts
                .iter()
                .filter(|artifact| artifact.is_preview())
                .count(),
            no_action_gap_artifacts: snapshot
                .gap_artifacts
                .iter()
                .filter(|artifact| artifact.is_no_action_gap())
                .count(),
            gap_static_limits: snapshot
                .gap_artifacts
                .iter()
                .filter(|artifact| artifact.has_static_limit())
                .count(),
            gap_artifact_rejections: snapshot.gap_artifact_rejections.len(),
            gap_artifact_rejection_kinds: snapshot
                .gap_artifact_rejections
                .iter()
                .map(|rejection| rejection.as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            withheld_unknown: withheld_unknown_summary(snapshot).map_or(0, |(count, _)| count),
            withheld_preview: withheld_preview_summary(snapshot).0,
            withheld_gap: withheld_static_gap_summary(snapshot).0,
            enabled_languages: 1,
            enabled_language_names: vec!["rust"],
            analysis_outcome_kind: snapshot
                .analysis_outcome
                .as_ref()
                .map(|outcome| outcome.kind),
            scope_disclosure: empty_scope_disclosure(
                snapshot.analysis_outcome.as_ref(),
                requested_base,
                snapshot.diagnostic_count() != 0
                    || !snapshot.findings.is_empty()
                    || !snapshot.gap_artifacts.is_empty(),
            ),
        }
    }

    pub(super) fn with_enabled_languages(
        mut self,
        enabled_languages: &[crate::domain::LanguageId],
    ) -> Self {
        self.enabled_languages = enabled_languages.len();
        self.enabled_language_names = enabled_languages
            .iter()
            .map(crate::domain::LanguageId::as_str)
            .collect();
        self
    }
}

impl Backend {
    async fn log_refresh_queued(&self, generation: u64) {
        self.client
            .log_message(
                MessageType::INFO,
                format!("ripr analysis refresh queued: generation={generation}"),
            )
            .await;
    }

    async fn log_refresh_started(&self, request: &RefreshRequest) {
        // Name the one Git-input record this attempt consumes (#2000,
        // RIPR-SPEC-0142): the resolution state and requested/resolved base
        // are visible at the phase boundary, and an unresolved base is
        // observable before the analysis error path reports it.
        self.client
            .log_message(
                MessageType::INFO,
                format!(
                    "ripr analysis refresh started: generation={}, git_input_resolution={}, requested_base={:?}, resolved_base={:?}",
                    request.generation,
                    request.git_inputs.resolution().as_str(),
                    request.git_inputs.requested_base(),
                    request.git_inputs.resolved_base(),
                ),
            )
            .await;
    }

    async fn log_refresh_attempt_outcome(
        &self,
        outcome: RefreshAttemptOutcome,
        duration: Duration,
    ) {
        let telemetry = self.refresh_scheduler.telemetry();
        self.client
            .log_message(
                MessageType::INFO,
                format!(
                    "ripr analysis refresh attempt outcome={}, duration={}, coalesced={}, cancelled={}, superseded={}, published={}, failed={}, queue_high_water={}, last_superseded_ms={}",
                    outcome.as_str(),
                    format_duration(duration),
                    telemetry.requests_coalesced,
                    telemetry.active_attempts_cooperatively_cancelled,
                    telemetry.completed_but_superseded,
                    telemetry.snapshots_published,
                    telemetry.failed_attempts,
                    telemetry.pending_queue_high_water,
                    telemetry
                        .last_superseded_attempt_ms
                        .map_or_else(|| "none".to_string(), |value| value.to_string()),
                ),
            )
            .await;
    }

    async fn log_refresh_completed(
        &self,
        summary: &RefreshLogSummary,
        published_uri_count: usize,
        unchanged_uri_count: usize,
        cleared_uri_count: usize,
        published_payload_bytes: usize,
        suppressed_payload_bytes: usize,
    ) {
        self.client
            .log_message(
                MessageType::INFO,
                refresh_completed_log_message_with_telemetry(
                    summary,
                    published_uri_count,
                    unchanged_uri_count,
                    cleared_uri_count,
                    published_payload_bytes,
                    suppressed_payload_bytes,
                ),
            )
            .await;
    }

    /// Emit the deduplicated client-visible component-degradation warning for
    /// one committed snapshot (#1997, RIPR-SPEC-0141). A byte-identical
    /// repeated degradation warns once per distinct signature; a changed
    /// signature warns again; a cleared signature logs one recovery line.
    /// Routine partial evidence stays in this standard log channel —
    /// `window/showMessage` remains reserved for reviewed hard failures.
    async fn log_component_degradations(
        &self,
        outcomes: &[super::component_outcome::ComponentOutcome],
    ) {
        let signature = super::component_outcome::degradation_signature(outcomes);
        let previous = {
            let Ok(mut last) = self.last_component_degradation.lock() else {
                return;
            };
            std::mem::replace(&mut *last, signature.clone())
        };
        if previous == signature {
            return;
        }
        if let Some(message) = super::component_outcome::degradation_log_message(
            outcomes,
            &self.client_feature_profile(),
        ) {
            self.client.log_message(MessageType::WARNING, message).await;
        } else if previous.is_some() {
            self.client
                .log_message(
                    MessageType::INFO,
                    "ripr analysis recovered: all recorded analysis components are complete",
                )
                .await;
        }
    }

    /// Emit the deduplicated filtered-findings disclosure for one committed
    /// snapshot: analysis completed, but the actionable diagnostic profile
    /// withheld findings, so a quiet editor must not read as zero findings.
    /// Fires only on a complete (`full`) run status, distinct from zero
    /// findings, incomplete, failed, unsupported and stale states; offers the
    /// full-profile route the hover guidance names.
    async fn log_profile_filtered_findings(
        &self,
        (profile, filtered_count, run_status): (LspDiagnosticProfile, usize, &'static str),
    ) {
        let signature = (profile == LspDiagnosticProfile::Actionable
            && filtered_count > 0
            && run_status == "full")
            .then(|| format!("{}:{filtered_count}", profile.as_str()));
        // Only a qualifying run moves the dedup state: a non-qualifying run
        // (incomplete, failed, stale) must not clear it, or a flaky sequence
        // would disclose the same count again. A complete run with nothing
        // filtered is the one genuine clear.
        let clears = filtered_count == 0 && run_status == "full";
        if signature.is_none() && !clears {
            return;
        }
        let previous = {
            let Ok(mut last) = self.last_profile_filtered_notice.lock() else {
                return;
            };
            std::mem::replace(&mut *last, signature.clone())
        };
        if signature.is_none() || previous == signature {
            return;
        }
        self.client
            .log_message(
                MessageType::INFO,
                format!(
                    "ripr: analysis complete; {filtered_count} finding(s) are hidden by the actionable diagnostic profile (it publishes only repair-ready findings). Set diagnosticProfile to full (VS Code setting `ripr.diagnosticProfile`, or `[lsp] diagnostic_profile = \"full\"` in ripr.toml) to publish them, or hover a changed line for per-finding detail"
                ),
            )
            .await;
    }

    /// Decide whether this refresh must emit the deduplicated empty-scope
    /// disclosure (#12416). `Some(sentence)` under the MCP `empty_scope_hint`
    /// gate; the sentence doubles as the dedup signature, exactly like the
    /// component-degradation warning: a byte-identical repeated empty scope
    /// discloses once, a changed sentence discloses again, and a populated
    /// scope clears the state so a later empty scope discloses again.
    fn scope_disclosure_should_log(&self, disclosure: &Option<String>) -> bool {
        let previous = {
            let Ok(mut last) = self.last_scope_outcome.lock() else {
                return false;
            };
            std::mem::replace(&mut *last, disclosure.clone())
        };
        disclosure.is_some() && previous.as_ref() != disclosure.as_ref()
    }

    /// Emit the deduplicated client-visible empty-scope disclosure for one
    /// committed snapshot (#12416): the same not-all-clear fact MCP's
    /// `empty_scope_hint` carries, so an editor agent watching the log
    /// cannot conclude tested-ness from a clean counter line.
    async fn log_scope_outcome_disclosure(&self, summary: &RefreshLogSummary) {
        if self.scope_disclosure_should_log(&summary.scope_disclosure)
            && let Some(disclosure) = &summary.scope_disclosure
        {
            self.client
                .log_message(MessageType::INFO, disclosure.clone())
                .await;
        }
    }
}

#[cfg(test)]
pub(super) fn refresh_completed_log_message(
    summary: &RefreshLogSummary,
    published_uri_count: usize,
    cleared_uri_count: usize,
) -> String {
    refresh_completed_log_message_with_telemetry(
        summary,
        published_uri_count,
        0,
        cleared_uri_count,
        0,
        0,
    )
}

fn refresh_completed_log_message_with_telemetry(
    summary: &RefreshLogSummary,
    published_uri_count: usize,
    unchanged_uri_count: usize,
    cleared_uri_count: usize,
    published_payload_bytes: usize,
    suppressed_payload_bytes: usize,
) -> String {
    let duration = format_duration(summary.duration);
    // #12416: the typed outcome kind rides the machine-readable line as an
    // appended token, so a no-scope refresh never reads as an ordinary run.
    // Appending keeps the many `.contains("ripr analysis refresh completed
    // in")` assertions intact; a snapshot without a typed outcome adds no
    // invented token.
    let outcome_token = summary
        .analysis_outcome_kind
        .map(|kind| format!(", analysis_outcome={}", kind.as_str()))
        .unwrap_or_default();
    format!(
        "ripr analysis refresh completed in {duration}: generation={}, diagnostics={}, files={}, findings={}, preview_findings={}, static_limits={}, seam_diagnostics={}, gap_artifacts={}, actionable_gap_artifacts={}, preview_gap_artifacts={}, no_action_gap_artifacts={}, gap_static_limits={}, gap_artifact_rejections={}, gap_artifact_rejection_kinds={}, withheld_unknown={}, withheld_preview={}, withheld_gap={}, enabled_languages={}, enabled_language_names={}, computed_files={}, published_files={}, unchanged_files={}, cleared_files={}, published_payload_bytes={}, suppressed_payload_bytes={}{}",
        summary.generation,
        summary.diagnostics,
        summary.files,
        summary.findings,
        summary.preview_findings,
        summary.static_limits,
        summary.seam_diagnostics,
        summary.gap_artifacts,
        summary.actionable_gap_artifacts,
        summary.preview_gap_artifacts,
        summary.no_action_gap_artifacts,
        summary.gap_static_limits,
        summary.gap_artifact_rejections,
        summary.gap_artifact_rejection_kinds.join("|"),
        summary.withheld_unknown,
        summary.withheld_preview,
        summary.withheld_gap,
        summary.enabled_languages,
        summary.enabled_language_names.join("|"),
        summary.files,
        published_uri_count,
        unchanged_uri_count,
        cleared_uri_count,
        published_payload_bytes,
        suppressed_payload_bytes,
        outcome_token
    )
}

pub(super) fn refresh_failed_log_message(message: &str, duration: Duration) -> String {
    format!(
        "ripr analysis refresh failed after {}: {message}",
        format_duration(duration)
    )
}

/// #12416: the editor-surface recovery route appended to the shared
/// empty-scope cause sentence
/// ([`crate::analysis_outcome::AnalysisOutcomeKind::empty_scope_cause_sentence`]).
/// The fact content and the recovery route are shared across surfaces; the
/// LSP names its own configuration surface rather than MCP's `ripr_refresh`
/// arguments.
///
/// The base is a session setting only: `ripr.toml` has no base key (its
/// `[lsp]` table rejects `base_ref`, and a rejected `ripr.toml` pauses all
/// analysis), so the route must not name one.
pub(super) const EMPTY_SCOPE_LSP_RETRY_ROUTE: &str = "Set the analysis base to the revision your change branches from (the `baseRef` initialization option; in VS Code, the `ripr.baseRef` setting) and run ripr.refresh to re-analyze.";

/// #12416: the not-all-clear scope sentence for an empty-scope snapshot,
/// `Some` exactly under the MCP `empty_scope_hint` gate: an empty-scope
/// outcome kind (`no_scope` | `no_changed_lines` | `no_behavioral_candidates`)
/// AND a zero-item projection. The LSP reads one saved-content capture (the
/// saved bytes the editor holds), so MCP's committed-vs-worktree source
/// distinction has no separate arm here. `CompleteNoFindings` and
/// `CompleteWithFindings` are real answers and stay silent.
pub(super) fn empty_scope_disclosure(
    outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    requested_base: Option<&str>,
    has_items: bool,
) -> Option<String> {
    let outcome = outcome?;
    let kind = outcome.kind;
    if !kind.is_empty_scope() || has_items {
        return None;
    }
    if let Some(deletion) = deletion_only_scope_disclosure(outcome, requested_base) {
        return Some(deletion);
    }
    let mut sentence = kind.empty_scope_cause_sentence(
        requested_base,
        crate::analysis_outcome::EmptyScopeDiffAuthority::SavedWorktree,
    );
    sentence.push_str(". ");
    sentence.push_str(EMPTY_SCOPE_LSP_RETRY_ROUTE);
    Some(sentence)
}

/// #16992: the saved diff only deleted files, so a base retry cannot help:
/// deleted code has no new side to analyze. The deleted paths and the
/// no-other-section fact are the producer's own record on the run-local
/// changed-line index, under the same gate as MCP's `empty_scope_hint`
/// deletion arm (`no_scope`, zero changed files, deletion-only index).
pub(super) fn deletion_only_scope_disclosure(
    outcome: &crate::analysis_outcome::AnalysisOutcome,
    requested_base: Option<&str>,
) -> Option<String> {
    if outcome.kind != crate::analysis_outcome::AnalysisOutcomeKind::NoScope
        || outcome.counts.changed_file_count != 0
    {
        return None;
    }
    let index = outcome.changed_lines.as_ref()?;
    if !index.is_deletion_only() {
        return None;
    }
    let deleted = index
        .deleted_files()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut sentence = crate::analysis::deletion_only_scope_sentence_for(
        crate::analysis_outcome::EmptyScopeDiffAuthority::SavedWorktree,
        requested_base,
        &deleted,
    )?;
    sentence.push_str(". ");
    sentence.push_str(EMPTY_SCOPE_LSP_DELETION_ROUTE);
    Some(sentence)
}

/// The recovery for a deletion-only saved diff (#16992): nothing to retry,
/// the next saved edit to a file ripr reads is analyzed on refresh.
pub(super) const EMPTY_SCOPE_LSP_DELETION_ROUTE: &str =
    "Save a change to a file ripr reads and run ripr.refresh to analyze it.";

pub(super) fn deadline_exceeded_log_message(deadline_ms: u64) -> String {
    format!(
        "ripr: background analysis exceeded the {deadline_ms}ms deadline and was stopped; adjust the 'refreshDeadlineMs' initialization option or editor setting if the workspace requires more time."
    )
}

fn refresh_deadline_ms(deadline: Duration) -> u64 {
    u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX)
}

/// The on-screen config failure notice (#4532): the source-free summary, not
/// the parser's source excerpt, which stays in the local log
/// (RIPR-SPEC-0007).
fn config_failure_notice(error: &str) -> String {
    format!(
        "ripr config load failed; analysis is paused: {}",
        crate::config::config_error_summary(error)
    )
}

/// On-screen notice for changed files of a language whose adapter is not
/// enabled (#8585): the count, the fact that they were not analyzed, and the
/// shared recovery route.
fn unavailable_language_notice(
    config: Option<&crate::lsp::config::LspAnalysisConfig>,
    language: &str,
    file_count: usize,
) -> String {
    format!(
        "ripr did not analyze {file_count} changed {language} file(s): the {language} adapter is not enabled; {}",
        unavailable_language_recovery(config, language, file_count)
    )
}

fn bounded_failure_message(message: &str) -> String {
    // Single-source bounding/redaction for LSP client-visible error text
    // (#1997): the implementation lives in the component-outcome module so
    // health failures and component outcomes are governed identically.
    super::component_outcome::bounded_message(message)
}

/// The `window/showMessage` text for a failed analysis (#8583), bounded and
/// path-redacted like every client-visible failure message.
fn analysis_failure_shown_message(message: &str) -> String {
    bounded_failure_message(&format!("ripr analysis failed: {message}"))
}

#[cfg(test)]
mod interactive_debounce_fold_tests;

#[cfg(test)]
mod bounded_failure_message_tests;

/// #4860: whether a refresh analysis error is the attempt's cancellation.
/// The attempt's token, not the error text, says whether the work stopped
/// because a checkpoint handed it an abort. A wrapped cancellation is still a
/// cancellation; an ordinary failure that reads like one is still a failure.
/// The observed abort is sticky for a sequential walk, whose later failure
/// cannot happen once the abort stopped it. A parallel batch that propagates
/// a sibling's ordinary failure instead names the attempt as that failure
/// (#6721).
fn analysis_error_was_cancellation(
    cancellation: &crate::analysis::cancellation::AnalysisCancellationToken,
) -> bool {
    cancellation.observed_abort().is_some()
}

fn cancellation_outcome(request: &RefreshRequest) -> RefreshAttemptOutcome {
    match request.cancellation.checkpoint() {
        Err(error) if error.kind == AnalysisAbortKind::Cancelled => {
            RefreshAttemptOutcome::Cancelled
        }
        Err(error) if error.kind == AnalysisAbortKind::DeadlineExceeded => {
            RefreshAttemptOutcome::DeadlineExceeded
        }
        Err(_) => RefreshAttemptOutcome::Superseded,
        Ok(()) => RefreshAttemptOutcome::Superseded,
    }
}

pub(super) fn diagnostics_by_uri_from_batches(
    batches: &[DiagnosticBatch],
) -> BTreeMap<Uri, Vec<Diagnostic>> {
    batches
        .iter()
        .map(|batch| (batch.uri.clone(), batch.diagnostics.clone()))
        .collect()
}

fn snapshot_id_for_generation(generation: u64) -> String {
    crate::domain::AnalysisAttemptId::from_refresh_generation(generation)
        .as_str()
        .to_string()
}

fn bind_seam_evidence_identity(snapshot: &mut AnalysisSnapshot, batches: &mut [DiagnosticBatch]) {
    let evidence_identity = snapshot.evidence_identity();
    for diagnostics in snapshot.diagnostics_by_uri.to_mut().values_mut() {
        for diagnostic in diagnostics {
            bind_seam_diagnostic_identity(diagnostic, &evidence_identity);
        }
    }
    for batch in batches {
        for diagnostic in &mut batch.diagnostics {
            bind_seam_diagnostic_identity(diagnostic, &evidence_identity);
        }
    }
}

fn bind_seam_diagnostic_identity(
    diagnostic: &mut Diagnostic,
    evidence_identity: &serde_json::Value,
) {
    let Some(data) = diagnostic
        .data
        .as_mut()
        .and_then(|data| data.as_object_mut())
    else {
        return;
    };
    if data
        .get("seam_id")
        .and_then(|value| value.as_str())
        .is_some()
    {
        data.insert("evidence_identity".to_string(), evidence_identity.clone());
    }
}

fn workspace_diagnostics_are_root_contained(
    root: &Path,
    diagnostics: &WorkspaceDiagnostics,
) -> bool {
    let snapshot_root_matches = super::uri::path_is_within_root(root, &diagnostics.snapshot.root)
        && super::uri::path_is_within_root(&diagnostics.snapshot.root, root);
    // One projector for the whole check: the root and each directory are
    // resolved once, not once per diagnostic URI (#11763).
    let mut projector = super::uri::RelativeKeyProjector::new(root);
    snapshot_root_matches
        && diagnostics.batches.iter().all(|batch| {
            projector.is_within_root(&batch.uri)
                && batch.diagnostics.iter().all(|diagnostic| {
                    diagnostic
                        .related_information
                        .as_ref()
                        .is_none_or(|related| {
                            related
                                .iter()
                                .all(|item| projector.is_within_root(&item.location.uri))
                        })
                })
        })
}

/// The user-facing warning body (callers prefix `ripr`) for a root that
/// blocks analysis, or `None` when analysis may run. Names the folders for an
/// ambiguous set so the user can see which roots the editor sent.
fn blocked_root_message(root: &WorkspaceRootAuthority) -> Option<String> {
    if root.allows_analysis() {
        return None;
    }
    let detail = root.detail.as_deref().unwrap_or("no usable workspace root");
    let folders = if root.candidate_roots.is_empty() {
        String::new()
    } else {
        let listed =
            super::workspace_folder_bounds::bounded_path_list_phrase(&root.candidate_roots);
        // Removed and changed roots carry the previous root, not the
        // folders the client sent.
        let label = match root.state {
            WorkspaceRootState::RootRemoved | WorkspaceRootState::RootChanged => "Previous root",
            _ => "Folders",
        };
        format!(" {label}: {listed}.")
    };
    // The stored details already name the recovery for removed and changed
    // roots; an unavailable root only says what the client sent. An
    // ambiguous set lists its folders above, so the guidance names the only
    // recovery the server implements: one folder per window, then a restart
    // (#7461). No server command, setting, or request selects a root.
    let guidance = match root.state {
        WorkspaceRootState::WorkspaceAmbiguous => {
            " ripr analyzes one workspace root per server. Remove the extra folder from the workspace (or open each repository in its own editor session), then restart the language server. In VS Code, the `ripr: Select Workspace Root` command picks one folder and restarts instead."
        }
        WorkspaceRootState::RootUnavailable => {
            " Open the repository folder as the editor's workspace root, then restart the language server."
        }
        WorkspaceRootState::SelectedSingleRoot
        | WorkspaceRootState::RootRemoved
        | WorkspaceRootState::RootChanged => "",
    };
    Some(format!(
        "analysis is stopped ({}): {detail}.{folders}{guidance}",
        root.state.as_str()
    ))
}

/// Recovery route for workspace-root states that stop analysis until the
/// editor holds a single workspace root and the server restarts (#7461).
/// The name describes the end state the user must produce because no server
/// command, setting, or request implements a root-selection step; a
/// `select_*` route would name a phantom action. One wording owner for both
/// the status projection and the top-limitation payload so they cannot drift
/// apart.
const SINGLE_ROOT_RESTART_ROUTE: &str = "use_single_workspace_root_and_restart";

fn root_recovery_route(state: &WorkspaceRootState) -> &'static str {
    match state {
        WorkspaceRootState::SelectedSingleRoot => "refresh",
        WorkspaceRootState::WorkspaceAmbiguous => SINGLE_ROOT_RESTART_ROUTE,
        WorkspaceRootState::RootUnavailable => SINGLE_ROOT_RESTART_ROUTE,
        WorkspaceRootState::RootRemoved => SINGLE_ROOT_RESTART_ROUTE,
        WorkspaceRootState::RootChanged => "refresh",
    }
}

fn root_authority_block_reason(state: &WorkspaceRootState) -> &'static str {
    match state {
        WorkspaceRootState::WorkspaceAmbiguous => "workspace_root_ambiguous",
        WorkspaceRootState::RootUnavailable => "workspace_root_unavailable",
        WorkspaceRootState::RootRemoved => "workspace_root_removed",
        WorkspaceRootState::RootChanged => "workspace_root_changed",
        WorkspaceRootState::SelectedSingleRoot => "analysis_snapshot_stale",
    }
}

fn root_authority_receipt_status(state: &WorkspaceRootState, client_features: LSPAny) -> LSPAny {
    serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt_status",
        "status": "workspace_root_blocked",
        "receipt_status": "not_available",
        "missing_receipt_reason": root_authority_block_reason(state),
        "copy_receipt_command": "not_available",
        "open_attempt_ledger": "not_available",
        "latest_attempt_outcome": "not_available",
        "route_quality_summary": "not_available",
        "client_features": client_features,
        "limits_note": "Static evidence only; advisory, not a gate decision.",
    })
}

/// Standard LSP protocol tracing (`$/setTrace` / `$/logTrace`, #2035,
/// RIPR-SPEC-0137).
///
/// Trace state is session-local volatile observability: it never enters
/// snapshot, input-identity, diagnostic, action, command, status, or receipt
/// state, and toggling it never triggers analysis, refresh, configuration
/// reload, or source access. Traces are never a semantic or evidence
/// authority.
///
/// Emission is STRUCTURALLY redacted by construction: a trace only ever
/// carries the direction, the method name, the message class, and — at
/// `verbose` — bounded numeric metadata (byte counts, outcome classes, error
/// codes). Source text, paths, configuration values, repair packets, command
/// arguments, and arbitrary client-provided strings never enter the trace
/// because the emission sites never receive them as free text; params are
/// serialized only to count bytes and the serialized form is dropped
/// immediately.
impl Backend {
    pub(super) fn trace_level(&self) -> TraceValue {
        self.trace
            .lock()
            .map(|level| *level)
            .unwrap_or(TraceValue::Off)
    }

    fn set_trace_level(&self, level: TraceValue) {
        if let Ok(mut current) = self.trace.lock() {
            *current = level;
        }
    }

    /// `$/setTrace` notification handler, registered through
    /// `LspServiceBuilder::custom_method` (tower-lsp-server has no native
    /// `$/setTrace`; unregistered notifications are silently dropped).
    /// Updates the session trace level immediately; it never triggers
    /// analysis, refresh, configuration reload, or source access.
    ///
    /// Params arrive as `LSPAny` rather than typed `SetTraceParams` so an
    /// unknown value is a handled rejection instead of a silently dropped
    /// parse failure: the current state is kept, and the rejection is
    /// observable through `$/logTrace` when tracing is enabled. The
    /// client-provided value is never reflected verbatim. Trace lifecycle
    /// notifications are never themselves traced, so the trace channel
    /// cannot recurse.
    pub(super) async fn set_trace(&self, params: LSPAny) {
        let level = params
            .get("value")
            .and_then(LSPAny::as_str)
            .and_then(|value| match value {
                "off" => Some(TraceValue::Off),
                "messages" => Some(TraceValue::Messages),
                "verbose" => Some(TraceValue::Verbose),
                _ => None,
            });
        match level {
            Some(level) => self.set_trace_level(level),
            None => {
                if self.trace_level() != TraceValue::Off {
                    self.emit_log_trace(
                        "ripr trace: $/setTrace rejected (class=unknown_value); trace state unchanged"
                            .to_string(),
                        None,
                    )
                    .await;
                }
            }
        }
    }

    /// `ripr/listActionableItems` custom request handler (#1603).
    ///
    /// Returns the diagnostic-budget selected/omitted items as a typed
    /// envelope. The budget result already carries every field the response
    /// needs — this is a pure transform, no new analysis.
    pub(super) async fn ripr_list_actionable_items(
        &self,
        params: LSPAny,
    ) -> LspResult<Option<LSPAny>> {
        // Ingress payload bound (#2034) before any snapshot access or
        // early-return fast path; the handler reads no client-supplied
        // fields, so only the params blob size is enforced.
        check_list_actionable_items_params(&params)?;
        // A poisoned lock and an empty slot both fail closed to `no_snapshot`;
        // `and_then` flattens the stored `Option<Arc<AnalysisSnapshot>>`.
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|guard| (*guard).clone());
        let Some(snapshot) = snapshot else {
            return Ok(Some(serde_json::json!({
                "error": {
                    "kind": "no_snapshot",
                    "message": "No analysis snapshot is available.",
                    "recovery_route": "refresh",
                }
            })));
        };
        let Some(delivery) = &snapshot.delivery_selection else {
            return Ok(Some(serde_json::json!({
                "error": {
                    "kind": "analysis_in_flight",
                    "message": "Analysis is in progress.",
                    "recovery_route": "refresh",
                }
            })));
        };
        let result = match &delivery.outcome {
            crate::lsp::diagnostic_budget::DiagnosticDeliveryOutcome::Applied {
                result, ..
            } => result,
            crate::lsp::diagnostic_budget::DiagnosticDeliveryOutcome::Unavailable { .. } => {
                return Ok(Some(serde_json::json!({
                    "error": {
                        "kind": "analysis_in_flight",
                        "message": "Diagnostic budget is unavailable for this snapshot.",
                        "recovery_route": "refresh",
                    }
                })));
            }
        };
        // The item lists make this route an answer rather than a loop: it
        // names itself as the continuation route, so counts alone left a
        // client with nothing new to inspect. `selected` is already bounded
        // by the workspace item budget; `omitted` is capped here.
        let selected = result
            .selected
            .iter()
            .map(|item| {
                serde_json::json!({
                    "canonical_id": item.canonical_id,
                    "document": item.document,
                })
            })
            .collect::<Vec<_>>();
        let omitted = result
            .omitted
            .iter()
            .take(LIST_ACTIONABLE_OMITTED_MAX)
            .map(|item| {
                serde_json::json!({
                    "canonical_id": item.canonical_id,
                    "reason": omitted_diagnostic_reason_name(item.reason),
                })
            })
            .collect::<Vec<_>>();
        // Gaps the actionable profile hides because they have no bounded repair
        // route (a new function no test calls is the common case). They are not
        // diagnostics by design (RIPR-SPEC-0069), so this list is the only
        // LSP surface that names them for an agent; each id is a valid
        // `ripr.collectContext` `finding_id`.
        // Filter canonical-group primaries, as publishing does, so a group
        // counts once and a published group's other members are not listed.
        // Only the three gap classes qualify: the `*_unknown` classes are
        // missing static evidence, not gaps, and must not be named as such.
        let hidden = if snapshot.diagnostic_profile == LspDiagnosticProfile::Actionable {
            super::diagnostics::canonical_finding_groups(&snapshot.findings)
                .into_iter()
                .map(|(primary, _)| primary)
                .filter(|finding| {
                    finding.is_candidate_actionable()
                        && matches!(
                            finding.class,
                            crate::domain::ExposureClass::WeaklyExposed
                                | crate::domain::ExposureClass::ReachableUnrevealed
                                | crate::domain::ExposureClass::NoStaticPath
                        )
                        && !super::diagnostics::finding_is_visible_in_profile(
                            LspDiagnosticProfile::Actionable,
                            finding,
                        )
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let hidden_gaps = hidden
            .iter()
            .take(LIST_ACTIONABLE_HIDDEN_MAX)
            .map(|finding| {
                serde_json::json!({
                    "finding_id": finding.id,
                    // The shared finding-location owner (#5996): the same
                    // workspace-relative string the check/context/MCP
                    // surfaces emit for this finding.
                    "file": crate::analysis::finding_location_text(
                        &snapshot.root,
                        &finding.probe.location.file,
                    ),
                    "line": finding.probe.location.line,
                    "class": finding.class.as_str(),
                })
            })
            .collect::<Vec<_>>();
        // The `*_unknown` findings the actionable profile withholds from
        // diagnostics AND from `hidden_gaps` (#4418) are disclosed as their
        // own additive list (#5276): `status: "ok"` with all-zero counts
        // must never be the only word about a live finding.
        // The `*_unknown` findings the actionable profile withholds from
        // diagnostics AND from `hidden_gaps` (#4418) are disclosed as their
        // own additive list (#5276): `status: "ok"` with all-zero counts
        // must never be the only word about a live finding. A member of a
        // mixed canonical group counts only when the group itself is not
        // published; a published group already represents its members.
        let withheld_unknown = if snapshot.diagnostic_profile == LspDiagnosticProfile::Actionable {
            super::diagnostics::canonical_group_members(&snapshot.findings)
                .into_iter()
                .filter(|(primary, _)| {
                    !super::diagnostics::finding_is_visible_in_profile(
                        LspDiagnosticProfile::Actionable,
                        primary,
                    )
                })
                .flat_map(|(_, members)| {
                    members
                        .into_iter()
                        .filter(|finding| finding_is_withheld_unknown(finding))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let withheld_unknown_items = withheld_unknown
            .iter()
            .take(LIST_ACTIONABLE_HIDDEN_MAX)
            .map(|finding| {
                serde_json::json!({
                    "finding_id": finding.id,
                    // The shared finding-location owner (#5996): the same
                    // workspace-relative string the check/context/MCP
                    // surfaces emit for this finding.
                    "file": crate::analysis::finding_location_text(
                        &snapshot.root,
                        &finding.probe.location.file,
                    ),
                    "line": finding.probe.location.line,
                    "class": finding.class.as_str(),
                })
            })
            .collect::<Vec<_>>();
        let suppression_disclosure = (!withheld_unknown.is_empty()).then(|| {
            format!(
                "{} finding(s) withheld by the actionable diagnostic profile (RIPR-SPEC-0069: missing static evidence is not published as a diagnostic or a gap); {}",
                withheld_unknown.len(),
                diagnostic_profile_full_recovery_route()
            )
        });
        // #12416: an empty-scope committed snapshot must not read as an
        // all-clear through a clean zero-item envelope. The typed outcome
        // (the same Serialize the status payload emits) and the
        // not-all-clear scope sentence ride additive fields under exactly
        // the MCP `empty_scope_hint` gate; the suppression contract above is
        // a different fact about withheld live findings and stays separate.
        let analysis_outcome = snapshot.analysis_outcome.clone();
        let scope_disclosure = empty_scope_disclosure(
            snapshot.analysis_outcome.as_ref(),
            self.analysis_config()
                .as_ref()
                .and_then(|config| config.base_ref.as_deref()),
            result.total_canonical_items != 0,
        );
        Ok(Some(serde_json::json!({
            "kind": "actionable_items",
            "status": "ok",
            // `snapshot_id` echoes the refresh-transaction generation
            // identity (`RefreshMetadata::snapshot_id`). This is an interim
            // compatibility state for the first #1603 slice — it is NOT
            // #1602's immutable snapshot-handle contract, and neither
            // responses nor docs may represent it as that contract. The
            // immutable handle binding lands with #1602.
            "snapshot_id": snapshot.refresh.snapshot_id,
            // The seam continuation identity (#6848 review): a listed seam
            // `canonical_id` resolves through `ripr.collectContext` /
            // `ripr.collectEvidenceContext` only together with this value as
            // `evidence_identity` (`seam_command_stale_reason` rejects a
            // seam id cited without one on a current snapshot).
            "seam_evidence_identity": snapshot.evidence_identity(),
            "selected_count": result.selected.len(),
            "omitted_count": result.omitted.len(),
            "total_count": result.total_canonical_items,
            "selected": selected,
            "omitted": omitted,
            "omitted_truncated": result.omitted.len() > LIST_ACTIONABLE_OMITTED_MAX,
            "hidden_gaps": hidden_gaps,
            "hidden_gap_count": hidden.len(),
            "withheld_unknown_count": withheld_unknown.len(),
            "withheld_unknown_findings": withheld_unknown_items,
            "withheld_unknown_truncated": withheld_unknown.len() > LIST_ACTIONABLE_HIDDEN_MAX,
            "suppression_disclosure": suppression_disclosure,
            // #12416: the typed producer outcome and, for an empty scope,
            // the not-all-clear sentence. Additive; `null` when the snapshot
            // carries no typed outcome or the scope is a real answer.
            "analysis_outcome": analysis_outcome,
            "scope_disclosure": scope_disclosure,
            "budget_identity": result.snapshot_profile_budget_identity,
            "complete_evidence_identity": result.complete_evidence_identity,
            "continuation_or_inspect_route": result.continuation_or_inspect_route,
            "allowed_edit_surface": "read_only",
            "must_not_change": ["source_edits", "workspace_edit", "autonomous_repair"],
        })))
    }

    /// Bounded params byte count for `verbose` traces, or `None` below
    /// `verbose`. The serialized form is used only for its length and is
    /// dropped immediately.
    fn verbose_params_bytes(&self, params: &impl serde::Serialize) -> Option<usize> {
        (self.trace_level() == TraceValue::Verbose).then(|| {
            serde_json::to_string(params)
                .map(|text| text.len())
                .unwrap_or(0)
        })
    }

    /// Emit a redacted `$/logTrace` for one inbound message: direction,
    /// method name, and message class at `messages`; a bounded byte count
    /// added at `verbose`.
    async fn trace_inbound(&self, class: &str, method: &str, params_bytes: Option<usize>) {
        if self.trace_level() == TraceValue::Off {
            return;
        }
        let verbose = params_bytes.map(|bytes| format!("params_bytes={bytes}"));
        self.emit_log_trace(format!("ripr trace <- {class} {method}"), verbose)
            .await;
    }

    /// Emit a redacted `$/logTrace` for one outbound result: direction,
    /// method name, and the response/error class at `messages`; the outcome
    /// class plus a bounded byte count (or the error code) added at
    /// `verbose`.
    async fn trace_response<T: serde::Serialize>(&self, method: &str, result: &LspResult<T>) {
        if self.trace_level() == TraceValue::Off {
            return;
        }
        let class = if result.is_ok() { "response" } else { "error" };
        let verbose = (self.trace_level() == TraceValue::Verbose).then(|| match result {
            Ok(value) => format!(
                "outcome=ok response_bytes={}",
                serde_json::to_string(value)
                    .map(|text| text.len())
                    .unwrap_or(0)
            ),
            Err(error) => format!("outcome=error code={}", error.code),
        });
        self.emit_log_trace(format!("ripr trace -> {class} {method}"), verbose)
            .await;
    }

    /// Fire-and-forget `$/logTrace` emission. Emission failure is non-fatal:
    /// `send_notification` never blocks analysis or shutdown, and it is
    /// suppressed by the library while the session is not initialized.
    async fn emit_log_trace(&self, message: String, verbose: Option<String>) {
        self.client
            .send_notification::<LogTrace>(LogTraceParams { message, verbose })
            .await;
    }
}

impl LanguageServer for Backend {
    async fn initialized(&self, _: InitializedParams) {
        self.trace_inbound("notification", "initialized", None)
            .await;
        self.code_lens_refresh_armed.store(true, Ordering::SeqCst);
        let supports_dynamic_registration = self
            .dynamic_file_watch_registration
            .lock()
            .map(|value| *value)
            .unwrap_or(false);
        if supports_dynamic_registration {
            let registration = Registration {
                id: "ripr-config-file-watch".to_string(),
                method: "workspace/didChangeWatchedFiles".to_string(),
                register_options: Some(serde_json::json!({
                    "watchers": workspace_input_watchers()
                })),
            };
            if let Err(error) = self
                .bounded_client_request(self.client.register_capability(vec![registration]))
                .await
            {
                self.client
                    .log_message(
                        MessageType::WARNING,
                        format!("ripr workspace input watching unavailable: {error}"),
                    )
                    .await;
            }
        }
        self.diagnostics_input_watch.lock().await.armed = true;
        self.sync_diagnostics_input_watch().await;
        // Emit ignored-initialization warnings before the first
        // `workspace/configuration` pull (#5092). A pull-mode client that
        // never answers must not suppress the bounded disclosure that a
        // default is in effect; the pull itself is bounded by the #5278
        // client-request liveness bound, so a non-answering client fails
        // the pull through the ordinary error arm instead of pinning this
        // handler task forever.
        self.disclose_ignored_initialization_options().await;
        // First configuration pull (#2031). This runs in `initialized`, not
        // `initialize`: tower-lsp-server rejects client requests with -32002
        // before the session is initialized.
        if self.configuration_mode() == ConfigurationMode::Pull {
            self.schedule_configuration_pull().await;
        }
        // tower-lsp-server suppresses custom notifications until `initialize`
        // has returned, so the status published by the initialize-time root
        // and config transitions never reached the client. Publish the
        // startup state once the session is live, and name a root that
        // blocks analysis over a standard channel: without this, a generic
        // editor opened on two folders or on no folder sees nothing at all.
        self.publish_analysis_status().await;
        self.disclose_blocked_startup_root().await;
    }

    async fn initialize(&self, params: InitializeParams) -> LspResult<InitializeResult> {
        // Trace emission is suppressed by the transport until the session is
        // initialized, so the initialize handshake itself is never traced;
        // this call documents the lifecycle boundary.
        self.trace_inbound("request", "initialize", None).await;
        // The standard trace lifecycle (#2035, RIPR-SPEC-0137): honor the
        // initial trace value selected by the client. An unknown value fails
        // typed initialize-param parsing per the library contract. Trace
        // state is volatile session observability only; it never enters
        // snapshot, input-identity, diagnostic, or action state.
        if let Some(trace) = params.trace {
            self.set_trace_level(trace);
        }
        // Typed ingress bound (#2034): reject oversized client options before
        // any config load, root resolution, or capability state mutation.
        check_initialization_options(params.initialization_options.as_ref())?;
        // Parse the typed client-feature profile exactly once (#1987,
        // RIPR-SPEC-0143); every negotiated session field below is populated
        // from it, and downstream surfaces consume session state or the
        // profile — never raw `InitializeParams` capability trees.
        let profile = ClientFeatureProfile::from_initialize_params(&params);
        // #9604 batch G finding 30: an advertised-but-rejected riprAgent block
        // gets exactly one typed warning at initialize (the rejection itself
        // is durable session state and rides every status projection); an
        // absent block stays silent, so the warning never nags unenhanced
        // clients.
        if let Some(rejection) = &profile.ripr_agent_rejection {
            let kind = serde_json::to_value(rejection.kind)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "unsupported_protocol_version".to_string());
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!(
                        "ripr agent protocol rejected at initialize: {kind} — {}; ripr_agent surfaces as null",
                        rejection.detail
                    ),
                )
                .await;
        }
        let supports_pull_diagnostics = profile.pull_diagnostics;
        let supports_diagnostic_refresh = profile.diagnostic_refresh;
        if let Ok(mut supported) = self.pull_diagnostics.lock() {
            *supported = supports_pull_diagnostics;
        }
        if let Ok(mut supported) = self.diagnostic_refresh_support.lock() {
            *supported = supports_diagnostic_refresh;
        }
        // CodeLens refresh negotiation (#2032, RIPR-SPEC-0138): from client
        // capabilities only, never inferred from the client name.
        let supports_code_lens_refresh = profile.code_lens_refresh;
        if let Ok(mut supported) = self.code_lens_refresh_support.lock() {
            *supported = supports_code_lens_refresh;
        }
        self.progress.set_supported(profile.work_done_progress);
        // Negotiate the session-configuration transport from capabilities
        // only (#2031, RIPR-SPEC-0136): pull when the client answers
        // `workspace/configuration`, push fallback when it advertises
        // `workspace/didChangeConfiguration`, otherwise initialization-only.
        let negotiated_mode = profile.configuration_mode;
        if let Ok(mut mode) = self.configuration_mode.lock() {
            *mode = negotiated_mode;
        }
        self.set_config_pull_state(match negotiated_mode {
            ConfigurationMode::Pull => ConfigPullState::Pending,
            _ => ConfigPullState::NotApplicable,
        });
        let supports_dynamic_registration = profile.watched_files_dynamic_registration;
        if let Ok(mut supported) = self.dynamic_file_watch_registration.lock() {
            *supported = supports_dynamic_registration;
        }
        self.watched_files_relative_pattern_support.store(
            profile.watched_files_relative_pattern_support,
            Ordering::SeqCst,
        );
        let resolution = root_from_initialize_params(&params);
        // Retain the canonical workspace-folder set (#2036, RIPR-SPEC-0139)
        // so `didChangeWorkspaceFolders` deltas apply to stored state
        // instead of being discarded. The root resolution is unchanged.
        let (folder_set, folder_rejection) = workspace_folder_set_from_initialize_params(&params);
        if let Ok(mut set) = self.workspace_folders.lock() {
            *set = folder_set;
        }
        let (repo_config, config_error) = match &resolution {
            WorkspaceRootResolution::Selected(root) if root.is_dir() => {
                match crate::config::load_for_root(root) {
                    Ok(config) => (config, None),
                    Err(err) => (crate::config::RiprConfig::default(), Some(err)),
                }
            }
            _ => (crate::config::RiprConfig::default(), None),
        };
        let analysis_config =
            LspAnalysisConfig::from_initialize_params(&params, repo_config, &profile);
        // The profile is the sole owner of the position-encoding negotiation;
        // read the chosen encoding back so the initialize response advertises
        // exactly what the config will use.
        let position_encoding = analysis_config.position_encoding.clone();
        self.set_analysis_config(analysis_config);
        self.set_workspace_root_authority(WorkspaceRootAuthority::unavailable(
            "initial workspace root resolution pending",
        ));
        self.apply_workspace_root_resolution(resolution).await;
        if let Some(rejection) = folder_rejection {
            let previous = self.workspace_root_authority();
            self.reject_workspace_folder_update(rejection).await;
            self.disclose_blocked_root_transition(&previous).await;
        }
        if let Some(error) = config_error {
            // Commit the owning config failure before the optional client
            // disclosures (#3802): the state transition must not depend on a
            // client await, so a wedged or undriven peer can delay only the
            // bounded disclosure window, never the failure itself.
            let warning = format!("ripr config load failed; analysis is paused: {error}");
            let shown = config_failure_notice(&error);
            self.set_configuration_failure(error);
            self.deliver_initialize_failure_disclosures(
                warning,
                profile.ripr_editor.is_none().then_some(shown),
            )
            .await;
        }
        // The profile store lands after the root application and config
        // failure handling because applying a workspace-root authority
        // resets the failure channel for the new input context; a failure
        // recorded here is the last writer and stays disclosed.
        if let Ok(mut features) = self.client_features.lock() {
            *features = profile.clone();
        } else {
            // Fail closed, never silent (#1987 review): a poisoned profile
            // store would leave the pre-initialize `unsupported()` profile
            // beside sibling session fields just populated from the parsed
            // profile — an internally inconsistent session. Surface it
            // through the same blocking-failure channel as a config load
            // failure so the status payload discloses the state and analysis
            // stays paused instead of running on a torn negotiation.
            // Commit the owning failure BEFORE any client delivery (#3802):
            // the state transition must not depend on an optional client
            // await, so a wedged or undriven peer can delay only the bounded
            // disclosure window and never leave the session hanging
            // half-initialized without its failure committed.
            self.record_blocking_failure(
                AnalysisFailureKind::SessionStateInconsistent,
                "client feature profile could not be stored after initialize negotiation; analysis is paused",
            );
            self.deliver_initialize_failure_disclosures(
                "ripr client feature profile could not be stored; analysis is paused".to_string(),
                profile.ripr_editor.is_none().then(|| {
                    "ripr client feature profile could not be stored; analysis is paused"
                        .to_string()
                }),
            )
            .await;
        }
        Ok(initialize_result_for_client(
            PullDiagnosticAdvertisement::for_client(
                supports_pull_diagnostics,
                profile.ripr_editor.is_some(),
            ),
            position_encoding,
        ))
    }

    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        self.trace_inbound(
            "notification",
            "workspace/didChangeConfiguration",
            self.verbose_params_bytes(&params),
        )
        .await;
        match self.configuration_mode() {
            // Pull mode (#2031): pushed values are not applied directly; the
            // notification invalidates the pulled layer and schedules one
            // coalesced re-pull.
            ConfigurationMode::Pull => self.handle_pull_mode_configuration_change().await,
            ConfigurationMode::PushFallback | ConfigurationMode::InitializationOnly => {
                self.apply_session_configuration_change(&params.settings)
                    .await;
            }
        }
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        self.trace_inbound(
            "notification",
            "workspace/didChangeWatchedFiles",
            self.verbose_params_bytes(&params),
        )
        .await;
        self.invalidate_rust_index_keys_for_events(&params.changes);
        let mut changes = self.watched_file_change_kinds(&params.changes);
        changes.diagnostics_input_changed |= self.reftable_input_changed(&params.changes).await;
        if changes.config_changed {
            self.reload_repository_config().await;
        }
        if changes.workspace_graph_changed || changes.typescript_input_changed {
            let reason = if changes.workspace_graph_changed {
                "workspace_manifest_or_lockfile_changed"
            } else {
                "typescript_project_input_changed"
            };
            self.invalidate_analysis_input_and_end_queued_progress(reason)
                .await;
            self.publish_analysis_status().await;
            self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::ConfigReload)
                .await;
        } else if changes.diagnostics_input_changed {
            // A rewritten gap ledger or a branch checkout changes published
            // diagnostics without touching an open buffer. The graph refresh
            // above already re-reads both; otherwise schedule one refresh.
            self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::WatchedInput)
                .await;
        }
    }

    async fn did_change_workspace_folders(&self, params: DidChangeWorkspaceFoldersParams) {
        self.trace_inbound(
            "notification",
            "workspace/didChangeWorkspaceFolders",
            self.verbose_params_bytes(&params),
        )
        .await;
        // 1. Apply the event delta to the stored workspace-folder set (#2036,
        //    RIPR-SPEC-0139); the delta is never discarded. Validation runs
        //    before any mutation, so a rejected event leaves the set
        //    untouched and surfaces a typed bounded status instead of a
        //    silent fallback. The folder-set and root epochs are captured
        //    under the same lock acquisition so the reconciliation
        //    round-trip below binds to this exact set state.
        let delta = {
            let Ok(mut set) = self.workspace_folders.lock() else {
                return;
            };
            set.apply_event(&params.event.added, &params.event.removed)
                .map(|outcome| (outcome, self.workspace_root_epoch.load(Ordering::SeqCst)))
        };
        let (outcome, root_epoch) = match delta {
            Ok(pair) => pair,
            Err(rejection) => {
                let previous = self.workspace_root_authority();
                self.reject_workspace_folder_update(rejection).await;
                self.disclose_blocked_root_transition(&previous).await;
                return;
            }
        };
        // 2. Optional full-list reconciliation: a separately versioned
        //    confirmation step, never a substitute for the delta. A client
        //    that cannot answer keeps the delta-derived state; the round
        //    trip is bounded by the #5278 client-request liveness bound.
        let queried = self
            .bounded_client_request(self.client.workspace_folders())
            .await
            .unwrap_or(None);
        // 3. Drop the round-trip when a newer event or transition won the
        //    race, then apply at most one transition derived from the stored
        //    set.
        let action = {
            let Ok(mut set) = self.workspace_folders.lock() else {
                return;
            };
            if set.folder_set_epoch() != outcome.folder_set_epoch
                || set.last_applied_event() != Some(outcome.event_id)
                || self.workspace_root_epoch.load(Ordering::SeqCst) != root_epoch
            {
                return;
            }
            match queried {
                Some(folders) if outcome.changed => {
                    // The accepted delta is authoritative over the
                    // round-trip: the answer is consistency-checked but
                    // NEVER installed. A consistent answer (same path set)
                    // merely confirms the stored set; a lagging,
                    // contradictory answer (e.g. the pre-delta list) is
                    // dropped without mutating — installing it would undo
                    // the accepted delta and reintroduce the stale
                    // full-list race this handler exists to close. Either
                    // way the delta-derived authority is applied below.
                    let _contradictory_answer_dropped = !set.matches_folder_list_paths(&folders);
                    Some(Ok(set.folder_set_epoch()))
                }
                Some(folders) => {
                    // No accepted delta: the full-list answer is the
                    // drift-correction path and may replace the set.
                    match set.replace_from_folder_list(&folders) {
                        Ok(replaced) => {
                            if replaced {
                                Some(Ok(set.folder_set_epoch()))
                            } else {
                                None
                            }
                        }
                        Err(rejection) => Some(Err(rejection)),
                    }
                }
                None if outcome.changed => Some(Ok(set.folder_set_epoch())),
                None => None,
            }
        };
        let folder_set_epoch = match action {
            None => return,
            Some(Err(rejection)) => {
                let previous = self.workspace_root_authority();
                self.reject_workspace_folder_update(rejection).await;
                self.disclose_blocked_root_transition(&previous).await;
                return;
            }
            Some(Ok(folder_set_epoch)) => folder_set_epoch,
        };
        // Derive the authority from the stored set in one lock acquisition
        // (re-reading the epoch alongside) and apply it epoch-bound: a set
        // that advanced in the meantime makes the guard drop this
        // application, and the newer event's handler converges the
        // authority to the latest set.
        let derived = {
            let Ok(set) = self.workspace_folders.lock() else {
                return;
            };
            let resolution = match set.selection() {
                WorkspaceFolderSelection::NoFolders => None,
                WorkspaceFolderSelection::SingleFolder => set
                    .entries()
                    .first()
                    .map(|entry| WorkspaceRootResolution::Selected(entry.path.clone())),
                WorkspaceFolderSelection::AmbiguousFolders => {
                    match self.kept_root_for_added_folders(set.entries()) {
                        Some(root) => Some(WorkspaceRootResolution::Selected(root)),
                        None => Some(WorkspaceRootResolution::Ambiguous(
                            set.entries()
                                .iter()
                                .map(|entry| entry.path.clone())
                                .collect(),
                        )),
                    }
                }
            };
            (resolution, set.folder_set_epoch())
        };
        // Reaching here means the stored set changed (an accepted delta or a
        // drift-correction replacement), so a kept root is announced once
        // per change.
        let kept_root = match &derived.0 {
            Some(WorkspaceRootResolution::Selected(root)) => {
                let others = {
                    let Ok(set) = self.workspace_folders.lock() else {
                        return;
                    };
                    set.entries()
                        .iter()
                        .filter(|entry| &entry.path != root)
                        .map(|entry| entry.path.clone())
                        .collect::<Vec<_>>()
                };
                (!others.is_empty()).then(|| (root.clone(), others))
            }
            _ => None,
        };
        if derived.1 != folder_set_epoch {
            return;
        }
        let authority = match derived.0 {
            None => WorkspaceRootAuthority::removed(self.effective_root()),
            Some(resolution) => WorkspaceRootAuthority::from_resolution(resolution),
        };
        let previous = self.workspace_root_authority();
        self.apply_workspace_folder_set_authority(authority, folder_set_epoch)
            .await;
        self.disclose_blocked_root_transition(&previous).await;
        // Announce only a root that actually stayed selected: a kept root
        // that is no longer a directory, or an application dropped for a
        // newer event, must not claim it is still analyzed.
        if let Some((root, others)) = kept_root {
            let current = self.workspace_root_authority();
            if current.allows_analysis()
                && current.effective_root.as_deref() == Some(root.as_path())
            {
                self.disclose_kept_root(&root, &others).await;
            }
        }
        self.reload_repository_config().await;
    }

    async fn shutdown(&self) -> LspResult<()> {
        self.trace_inbound("request", "shutdown", None).await;
        // Serialize the terminal clear with an in-flight refresh publication
        // (#5202): without the shared transition guard a refresh cancelled by
        // `stop()` can publish one more batch — or roll back the previous
        // diagnostics — after these empties, recreating the stale client
        // state this clear removes. The refresh publication/commit block
        // holds the same guard, so the clear either precedes the refresh's
        // terminal check or follows its last publish, never interleaves it.
        let transition = self.workspace_root_transition.lock().await;
        self.refresh_scheduler.stop();
        self.progress.end_all(AnalysisProgressEnd::Cancelled).await;
        // Mirror the root-change path: dropping the tracked URIs without
        // publishing leaves stale diagnostics in the client (#5202).
        let uris = self.clear_all_diagnostic_uris();
        // Shutdown is the only reset of untracked-overflow saturation: a root
        // transition keeps the documents (and the client's untracked buffers),
        // so it must not end the fail-closed withdrawal (#11666).
        if let Ok(mut documents) = self.quarantine.documents.lock() {
            documents.clear_untracked_overflow();
        }
        if !self.pull_diagnostics_enabled() {
            for uri in uris {
                self.publish_diagnostics(uri, Vec::new(), Self::clear_version())
                    .await;
            }
        }
        drop(transition);
        self.reset_health_for_input_change();
        self.publish_analysis_status().await;
        self.refresh_idle.notify_waiters();
        let result = Ok(());
        self.trace_response("shutdown", &result).await;
        result
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        self.trace_inbound(
            "notification",
            "textDocument/didOpen",
            self.verbose_params_bytes(&params),
        )
        .await;
        // No digest seeding from the didOpen text: it may carry unsaved or
        // recovered buffer text rather than persisted bytes (#2129). The
        // saved-content identity is read from the persisted bytes inside the
        // document store, and the dedup digest is still only recorded from
        // didSave, whose content is persisted by definition. Opening with a
        // buffer that diverges from the analyzed saved content quarantines
        // the document and withdraws its line-local diagnostics (#1970).
        // The store records exactly the params version with the open
        // decision (#1747); capture it before `params` moves.
        let decision_version = Some(params.text_document.version);
        let Some((uri, mut transition)) = self.open_document(params) else {
            // A failed store lock means the document was never registered;
            // skip every downstream mutation so the store, the workspace
            // revision, and the committed snapshot cannot diverge.
            self.client
                .log_message(
                    MessageType::ERROR,
                    "ripr didOpen dropped: the document store is unavailable; the document was not registered and no refresh was scheduled",
                )
                .await;
            return;
        };
        // #1908's principle applied to open: a didOpen whose buffer already
        // matches the persisted saved bytes recorded at open carries no new
        // saved-workspace input (the analysis reads persisted bytes). When
        // the session already holds refresh state, such an open neither
        // advances the workspace revision nor schedules an interactive
        // refresh: superseding a completed full-seam snapshot with a
        // same-input deferred snapshot withdrew real seam evidence
        // mid-journey and made every subsequent evidence-reading command
        // (collectContext, rooted copies) disclose staleness (#7408 matrix).
        // A fresh session still refreshes so the first opened document
        // establishes the session's analysis, and a diverging recovered
        // buffer, an unreadable saved identity, or a failed store lock all
        // keep today's interactive refresh. A buffer matching the persisted
        // bytes but differing from the digest the committed snapshot
        // captured for the same Rust path keeps the refresh too: the file
        // changed on disk while closed, so the session's committed evidence
        // predates the input it would otherwise keep serving.
        if transition == QuarantineTransition::Entered
            && self.refresh_scheduler_has_analysis_state()
            && self.adopt_committed_snapshot_for_clean_open(&uri)
        {
            // The open created the document already quarantined as never
            // analyzed and the adoption lifted that. Report the lift so the
            // committed diagnostics are re-served: a stale withdrawal marker
            // from an earlier dirty episode may still be the last publish.
            transition = QuarantineTransition::Exited {
                was_disclosed: false,
            };
        }
        let open_matches_saved = self.open_document_matches_saved_content(&uri);
        let session_has_analysis = self.refresh_scheduler_has_analysis_state();
        self.handle_document_quarantine_transition(&uri, transition, decision_version)
            .await;
        if !matches!(transition, QuarantineTransition::Exited { .. }) {
            self.serve_empty_scope_marker_on_open(&uri).await;
        }
        // A latched configuration failure falls through to the refresh path
        // even when the open matches the persisted state: the refresh guard
        // returns before scheduling, but its entry publishes the typed
        // pending marker (#8732) so a push client opening a document mid-
        // failure does not see silence or a stale restore.
        if open_matches_saved
            && session_has_analysis
            && !self.opened_file_differs_from_committed_snapshot(&uri)
            && self.configuration_failure().is_none()
        {
            return;
        }
        self.advance_workspace_revision();
        // Interactive path: defer the seam inventory (RIPR-SPEC-0105).
        // Diff-scoped findings are complete; seams run on explicit refresh only.
        self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::DidOpen)
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        self.trace_inbound(
            "notification",
            "textDocument/didChange",
            self.verbose_params_bytes(&params),
        )
        .await;
        // A buffer that starts or stops diverging from the analyzed saved
        // content crosses a quarantine edge (#1970): withdraw or re-serve
        // the document's line-local diagnostics immediately rather than
        // waiting for the next save-triggered refresh.
        // The store records exactly the params version with the change
        // decision (#1747); capture it before `params` moves.
        let decision_version = Some(params.text_document.version);
        let Some((uri, transition)) = self.change_document(params) else {
            self.client
                .log_message(
                    MessageType::ERROR,
                    "ripr didChange dropped: the document store is unavailable; the buffer change was not registered",
                )
                .await;
            return;
        };
        // An external rewrite (formatter, `git checkout`, a coding agent) that
        // the client reloads into an open buffer arrives as a change with no
        // `didSave`, so the evidence would stay paused behind advice to save
        // a file that is not dirty. When the new buffer is exactly the file
        // on disk it is saved content: record it as a save so the normal
        // digest dedup and refresh path analyze it. The change edge is
        // handed to the save so the client receives one marker for this
        // version, naming the saved-content state (#15316), instead of a
        // "buffer diverges" marker followed by a same-version re-clear.
        if self.buffer_equals_unanalyzed_disk_content(&uri) {
            self.register_save(uri, None, Some((transition, decision_version)))
                .await;
            return;
        }
        self.handle_document_quarantine_transition(&uri, transition, decision_version)
            .await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        self.trace_inbound(
            "notification",
            "textDocument/didClose",
            self.verbose_params_bytes(&params),
        )
        .await;
        self.quarantine
            .forget_saved_content_digest(&params.text_document.uri);
        // #8732: the closing client clears its own view; drop the URI from
        // the pending-marker set so a later commit or shutdown does not
        // publish a retraction for a document nobody tracks. Push clients
        // (publishDiagnostics transport) keep showing published diagnostics
        // for closed files in the Problems view, so when a pending marker
        // was actually in flight for this URI, retract it with an empty
        // clear instead of only forgetting it.
        let mut pending_marker_was_tracked = false;
        if let Ok(mut pending) = self.pending_push_marker_uris.lock() {
            pending_marker_was_tracked = pending.remove(&params.text_document.uri).is_some();
        }
        // #13441: the served empty-scope marker is not tracked as pending, so
        // retract it on close too; otherwise the closed file keeps showing it
        // after rows appear elsewhere.
        // Hold the root-transition guard from the check through removal of
        // the document so a refresh committing a newly marked snapshot cannot
        // publish the marker after this clear; released before the refresh.
        let close_guard = self.workspace_root_transition.lock().await;
        let marker_was_served = !self.pull_diagnostics_enabled()
            && self
                .committed_served_diagnostics_for_uri(&params.text_document.uri)
                .iter()
                .any(is_empty_scope_marker);
        if (pending_marker_was_tracked || marker_was_served) && !self.pull_diagnostics_enabled() {
            self.publish_diagnostics(
                params.text_document.uri.clone(),
                Vec::new(),
                Self::clear_version(),
            )
            .await;
        }
        self.close_document(params);
        drop(close_guard);
        self.advance_workspace_revision();
        // Interactive path: defer the seam inventory (RIPR-SPEC-0105).
        self.refresh_diagnostics(RefreshScope::Interactive, RefreshReason::DidClose)
            .await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        #[cfg(test)]
        if self
            .panic_in_next_did_save
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            std::panic::resume_unwind(Box::new("injected didSave handler panic"));
        }
        self.trace_inbound(
            "notification",
            "textDocument/didSave",
            self.verbose_params_bytes(&params),
        )
        .await;
        self.register_save(params.text_document.uri, params.text, None)
            .await;
    }

    async fn diagnostic(
        &self,
        params: DocumentDiagnosticParams,
    ) -> LspResult<DocumentDiagnosticReportResult> {
        self.trace_inbound(
            "request",
            "textDocument/diagnostic",
            self.verbose_params_bytes(&params),
        )
        .await;
        let result = self.document_diagnostic_inner(params).await;
        self.trace_response("textDocument/diagnostic", &result)
            .await;
        result
    }

    async fn workspace_diagnostic(
        &self,
        params: WorkspaceDiagnosticParams,
    ) -> LspResult<WorkspaceDiagnosticReportResult> {
        self.trace_inbound(
            "request",
            "workspace/diagnostic",
            self.verbose_params_bytes(&params),
        )
        .await;
        let result = self.workspace_diagnostic_inner(params).await;
        self.trace_response("workspace/diagnostic", &result).await;
        result
    }

    async fn hover(&self, params: HoverParams) -> LspResult<Option<Hover>> {
        #[cfg(test)]
        if self
            .panic_in_next_hover
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            std::panic::resume_unwind(Box::new("injected hover handler panic"));
        }
        self.trace_inbound(
            "request",
            "textDocument/hover",
            self.verbose_params_bytes(&params),
        )
        .await;
        let result = Ok(Some(self.hover_for_position(&params).unwrap_or_else(
            || self.hover_without_evidence(&params.text_document_position_params.text_document.uri),
        )));
        self.trace_response("textDocument/hover", &result).await;
        result
    }

    async fn code_action(&self, params: CodeActionParams) -> LspResult<Option<CodeActionResponse>> {
        self.trace_inbound(
            "request",
            "textDocument/codeAction",
            self.verbose_params_bytes(&params),
        )
        .await;
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        let health = self.analysis_health_for_currentness();
        let root_allows_analysis = self.workspace_root_authority().allows_analysis();
        // Negotiated client-command filter (#1776, RIPR-SPEC-0129): a
        // poisoned profile store fails closed to the unsupported profile,
        // which strips every client-executed command rather than offering
        // quick fixes the client may not have registered.
        let client_features = self
            .client_features
            .lock()
            .map(|features| features.clone())
            .unwrap_or_else(|_| ClientFeatureProfile::unsupported());
        // A valid-root retained snapshot can name the unavailable actions,
        // but only for a client that understands the inert disabled form.
        // Root/missing-snapshot and legacy-client gates stay omit-only.
        let retained_inert = root_allows_analysis
            && snapshot.is_some()
            && !health.allows_current_repairs()
            && client_features.code_action_disabled;
        let action_snapshot = (root_allows_analysis
            && (health.allows_current_repairs() || retained_inert))
            .then_some(snapshot)
            .flatten();
        let mut actions = code_action_response(
            &params,
            action_snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
            &client_features,
        );
        if retained_inert {
            disable_retained_analysis_actions(&mut actions, &health);
        }
        let result = Ok(Some(actions));
        self.trace_response("textDocument/codeAction", &result)
            .await;
        result
    }

    /// `codeAction/resolve` revalidation (#1751, RIPR-SPEC-0129): actions
    /// are emitted fully resolved, so resolve revalidates the versioned data
    /// payload, the current snapshot, and the negotiated client profile
    /// before the client executes. A malformed payload fails closed with
    /// `InvalidParams`; a lapsed action returns in the inert disabled form.
    async fn code_action_resolve(&self, params: CodeAction) -> LspResult<CodeAction> {
        self.trace_inbound(
            "request",
            "codeAction/resolve",
            self.verbose_params_bytes(&params),
        )
        .await;
        let result = self.code_action_resolve_inner(params);
        self.trace_response("codeAction/resolve", &result).await;
        result
    }

    /// Advisory `textDocument/codeLens` handler (RIPR-SPEC-0099).
    ///
    /// Locks `latest_analysis` read-only exactly like `hover_for_position` and
    /// `code_action`, then delegates to the pure `code_lens_response` helper in
    /// `lsp/lens.rs`. Returns `Some([])` (not `None`) so the client removes any
    /// stale lenses from a previous snapshot, including for a quarantined
    /// (unsaved or divergent) buffer whose lines no longer match the snapshot.
    /// Returns an empty Vec when no snapshot is available — absence of analysis
    /// is not absence of tests, and we must not fabricate a 0-count lens.
    async fn code_lens(&self, params: CodeLensParams) -> LspResult<Option<Vec<CodeLens>>> {
        self.trace_inbound(
            "request",
            "textDocument/codeLens",
            self.verbose_params_bytes(&params),
        )
        .await;
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        let uri = &params.text_document.uri;
        // A lens anchors at the finding's line in the analyzed saved file. A
        // buffer that diverges from that content (an unsaved edit, or an
        // external rewrite the client reloaded) has moved lines, so the
        // lens would sit on the wrong line while diagnostics and hover are
        // already paused. Withdraw it with them; the paused marker and hover
        // name the recovery.
        let result = if self.document_quarantine(uri).is_some() {
            Ok(Some(Vec::new()))
        } else {
            Ok(Some(code_lens_response(
                uri,
                snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
                &self.client_feature_profile(),
            )))
        };
        self.trace_response("textDocument/codeLens", &result).await;
        result
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> LspResult<Option<LSPAny>> {
        self.trace_inbound(
            "request",
            "workspace/executeCommand",
            self.verbose_params_bytes(&params),
        )
        .await;
        let result = self.execute_command_inner(params).await;
        self.trace_response("workspace/executeCommand", &result)
            .await;
        result
    }
}

/// Parse-layer lookup for a context command's first argument object.
///
/// `None` means the arguments are unreadably shaped (missing first element,
/// or first element is not an object). That miss is a **bad request**, not
/// "no evidence found". Callers must convert it through
/// [`context_command_target`], which returns JSON-RPC `InvalidParams`
/// (`-32602`). Do not `?` this `None` into `Ok(None)` / `result: null`.
fn context_arguments(arguments: &[LSPAny]) -> Option<&serde_json::Map<String, serde_json::Value>> {
    let first = arguments.first()?;
    first.as_object()
}

/// Accepted argument shapes for `ripr.collectContext`, quoted in its errors.
pub(crate) const COLLECT_CONTEXT_ARGUMENT_SHAPES: &str = "one object: \
{\"finding_id\": \"probe:...\"}, {\"seam_id\": \"...\", \"evidence_identity\": {...}}, \
or {\"gap_id\": \"...\", \"gap_ledger\": \"target/ripr/reports/gap-decision-ledger.json\"} \
(gap_ledger optional); copy the ids and evidence_identity from a ripr diagnostic's data";

/// Accepted argument shape for `ripr.collectEvidenceContext`.
pub(crate) const COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES: &str = "one object: \
{\"seam_id\": \"...\", \"evidence_identity\": {...}}; copy both from a ripr spot \
diagnostic's data";

/// Accepted argument shapes for `ripr.collectRepairPacket`, quoted in its errors.
pub(crate) const COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES: &str = "no arguments for the top \
packet, or one object {\"gap_id\": \"...\"} for a specific gap";

/// Longest client-supplied id echoed back in an error message.
const ECHOED_ID_MAX_CHARS: usize = 120;

/// Resolves which target key a context command will look up, in the
/// handler's own precedence order, or rejects the arguments with the
/// accepted shapes.
fn context_command_target(
    command: &str,
    arguments: &[LSPAny],
    keys: &[&'static str],
    shapes: &str,
) -> LspResult<(&'static str, String)> {
    let Some(args) = context_arguments(arguments) else {
        return Err(LspError::invalid_params(format!(
            "`{command}` expects {shapes}"
        )));
    };
    // Every present target key is validated before one is chosen, so a
    // mistyped higher-precedence id (`{"gap_id": 42, "seam_id": "..."}`) is
    // reported under its own name instead of being skipped for a later key.
    // A blank id counts as not given, so the next key is used.
    let mut target = None;
    for key in keys {
        if let Some(id) = optional_id_argument(command, args, key, shapes)?
            && target.is_none()
        {
            target = Some((*key, id.to_string()));
        }
    }
    target.ok_or_else(|| {
        let one_of = if keys.len() > 1 { "one of " } else { "" };
        LspError::invalid_params(format!(
            "`{command}` needs a non-empty string {one_of}`{}`; it expects {shapes}",
            keys.join("`, `")
        ))
    })
}

/// Reads one optional id argument of an agent command. An absent key, a
/// JSON `null`, or a string that is empty after trimming is `Ok(None)`: the
/// id was not given (RIPR-SPEC-0077: an absent or empty `gap_id` selects the
/// top gap). Any other non-string value is rejected with InvalidParams naming
/// the field. A mistyped id must never fall through to a different target
/// (such as the top repair packet): answering a request for one gap with
/// another gap's packet is a wrong actionable signal.
fn optional_id_argument<'a>(
    command: &str,
    args: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
    shapes: &str,
) -> LspResult<Option<&'a str>> {
    let found = match args.get(key) {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::String(id)) if id.trim().is_empty() => return Ok(None),
        Some(serde_json::Value::String(id)) => return Ok(Some(id)),
        Some(serde_json::Value::Bool(_)) => "a boolean",
        Some(serde_json::Value::Number(_)) => "a number",
        Some(serde_json::Value::Array(_)) => "an array",
        Some(serde_json::Value::Object(_)) => "an object",
    };
    Err(LspError::invalid_params(format!(
        "`{command}`: `{key}` must be a string when present, got {found}; \
it expects {shapes}"
    )))
}

fn context_target_not_found(command: &str, key: &str, id: &str) -> LspError {
    let mut echoed: String = id.chars().take(ECHOED_ID_MAX_CHARS).collect();
    if echoed.len() < id.len() {
        echoed.push_str("...");
    }
    if key == "gap_id" {
        // #16984: a refresh cannot add an id to a ledger the server never
        // writes, so the recovery names the id route that does resolve.
        return LspError::invalid_params(format!(
            "`{command}`: `gap_id` `{echoed}` is not in the gap ledger (`gap_ledger`, default \
target/ripr/reports/gap-decision-ledger.json) and is not the canonical gap id of exactly one \
finding in the current analysis snapshot (searched only when no `gap_ledger` is named); retry with the diagnostic data's `finding_id` as \
{{\"finding_id\": \"probe:...\"}}, or run `ripr.refresh` first if no analysis snapshot is \
available yet"
        ));
    }
    let source = "the current analysis snapshot";
    LspError::invalid_params(format!(
        "`{command}`: `{key}` `{echoed}` is not in {source}, or no analysis snapshot is \
available yet; run `ripr.refresh` and retry with an id from a current ripr diagnostic's data"
    ))
}

impl Backend {
    /// Inner `textDocument/diagnostic` handler, wrapped by the trait
    /// method so redacted protocol tracing (#2035, RIPR-SPEC-0137)
    /// covers every exit point.
    async fn document_diagnostic_inner(
        &self,
        params: DocumentDiagnosticParams,
    ) -> LspResult<DocumentDiagnosticReportResult> {
        let uri = params.text_document.uri;
        let Some((snapshot, result_ids, quarantine)) = self.with_pull_snapshot(|_| {
            let documents = self.quarantine.documents.lock().ok()?;
            let quarantine = documents
                .state_or_untracked(&uri)
                .and_then(|state| PullQuarantine::capture(&state));
            Some(quarantine)
        }) else {
            // Pre-analysis state (#7774): an empty report here would be
            // indistinguishable from "analysis ran and found nothing",
            // which is a completeness claim the server cannot support
            // before the first snapshot commit. Serve the typed pending
            // marker under a stable state identity instead, promising only
            // the recovery route the current blocking state honors.
            let recovery = self.analysis_pending_recovery();
            self.note_pending_pull_marker_served(&recovery);
            return Ok(
                analysis_pending_document_report(params.previous_result_id, recovery).into(),
            );
        };
        // A configuration failure latched after this snapshot committed
        // withdraws the retained evidence from service (#8731): the
        // snapshot stays committed and reachable via the retrieval routes,
        // but serving it as current would render pre-failure findings at
        // full weight with no in-editor signal that analysis is paused.
        // Serve the typed withdrawal marker under the FixConfiguration
        // recovery route instead — the same stable pending identity the
        // pre-analysis state uses, so the client re-renders instead of
        // holding the stale payload.
        if let Some(recovery) = self.retained_evidence_withdrawal() {
            self.note_pending_pull_marker_served(&recovery);
            return Ok(analysis_pending_document_report_withdrawn(
                params.previous_result_id,
                recovery,
            )
            .into());
        }
        #[cfg(test)]
        self.pause_after_pull_capture().await;
        self.forget_pending_pull_marker_served();
        // A quarantined (dirty-buffer) document is served one Information
        // marker under a distinct result id (#1970/#7771): saved-state
        // line-local diagnostics no longer match the client's buffer, and
        // the reason-folded id keeps the client from treating the withdrawn
        // state as the previously served one.
        let quarantine = project_pull_quarantine(&snapshot, quarantine);
        let mut result_id = result_ids.document_id(&snapshot, &uri);
        if let Some(marker) = &quarantine {
            result_id = quarantined_document_result_id(&result_id, marker.reason);
        }
        if params.previous_result_id.as_deref() == Some(result_id.as_str()) {
            return Ok(DocumentDiagnosticReport::Unchanged(
                RelatedUnchangedDocumentDiagnosticReport {
                    related_documents: None,
                    unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport {
                        result_id,
                    },
                },
            )
            .into());
        }
        if let Some(marker) = quarantine {
            self.disclose_pull_withdrawal(&snapshot, &uri, &marker)
                .await;
            return Ok(
                DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
                    related_documents: None,
                    full_document_diagnostic_report:
                        tower_lsp_server::ls_types::FullDocumentDiagnosticReport {
                            result_id: Some(result_id),
                            items: withdrawn_quarantine_diagnostics(marker.reason),
                        },
                })
                .into(),
            );
        }
        // Serve exactly the stored delivery selection's per-document set
        // (#1973): the same membership push publishes, never a re-evaluated
        // budget. A partial delivery state is disclosed, not hidden behind an
        // empty report.
        // #9604 finding 35: disclose once per committed selection identity,
        // like the workspace report dedups — a client that pulls every open
        // document otherwise logs the same warning once per file per cycle.
        // An identity-less snapshot (unit fixture) cannot dedup safely and
        // keeps the per-pull disclosure.
        let disclose = match snapshot.input_identity_id() {
            Some(identity) => self.mark_pull_delivery_disclosed(&identity),
            None => true,
        };
        if disclose {
            if let Some(disclosure) = pull_delivery_disclosure(&snapshot) {
                self.client
                    .log_message(MessageType::WARNING, disclosure)
                    .await;
            }
            if let Some(disclosure) = profile_withholding_pull_disclosure(&snapshot) {
                self.client
                    .log_message(MessageType::WARNING, disclosure)
                    .await;
            }
        }
        let diagnostics = result_ids.delivered_diagnostics_for_uri(&snapshot, &uri);
        Ok(
            DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
                related_documents: None,
                full_document_diagnostic_report:
                    tower_lsp_server::ls_types::FullDocumentDiagnosticReport {
                        result_id: Some(result_id),
                        items: diagnostics,
                    },
            })
            .into(),
        )
    }

    /// Inner `workspace/diagnostic` handler, wrapped by the trait
    /// method so redacted protocol tracing (#2035, RIPR-SPEC-0137)
    /// covers every exit point.
    async fn workspace_diagnostic_inner(
        &self,
        params: WorkspaceDiagnosticParams,
    ) -> LspResult<WorkspaceDiagnosticReportResult> {
        // Typed ingress bound (#2034): reject an oversized previousResultIds
        // set before the URI set clone and per-document scan, and before the
        // snapshot fast path so a missing snapshot cannot skip the bound.
        check_previous_result_ids(&params.previous_result_ids)?;
        let Some((snapshot, result_ids, documents)) = self.with_pull_snapshot(|snapshot| {
            let uris: BTreeSet<_> = snapshot
                .diagnostics_by_uri
                .keys()
                .chain(params.previous_result_ids.iter().map(|entry| &entry.uri))
                .collect();
            let store = self.quarantine.documents.lock().ok()?;
            let mut lookup = store.batch_state_lookup();
            let documents = uris
                .into_iter()
                .map(|uri| {
                    let (quarantine, version) = lookup(uri)
                        .map(|state| {
                            // Workspace reports bind the observed version independently of push negotiation.
                            let version = if state.buffer_authority_unknown {
                                None
                            } else {
                                state.version
                            };
                            (PullQuarantine::capture(&state), version)
                        })
                        .unwrap_or_default();
                    (uri.clone(), quarantine, version)
                })
                .collect::<Vec<_>>();
            Some(documents)
        }) else {
            // Pre-analysis state (#7774): serve the typed pending marker
            // for every document the client already tracks, under the same
            // stable state identity the document pull path uses, promising
            // only the recovery route the current blocking state honors.
            // A cold client with no previous result ids gets no items — a
            // workspace report item needs a document URI, and the document
            // pull path discloses the state for every open file.
            let recovery = self.analysis_pending_recovery();
            self.note_pending_pull_marker_served(&recovery);
            return Ok(analysis_pending_workspace_report(&params, recovery).into());
        };
        // A configuration failure latched after this snapshot committed
        // withdraws the retained evidence from service (#8731), same as the
        // document pull path: serve the typed withdrawal marker per tracked
        // URI under the FixConfiguration recovery route.
        if let Some(recovery) = self.retained_evidence_withdrawal() {
            self.note_pending_pull_marker_served(&recovery);
            return Ok(analysis_pending_workspace_report_withdrawn(&params, recovery).into());
        }
        #[cfg(test)]
        self.pause_after_pull_capture().await;
        self.forget_pending_pull_marker_served();
        // #5276 (PR #5452 review): a workspace whose served set is empty
        // because the profile withheld every finding has no documents to
        // report and may have no previous result ids, so the withholding
        // disclosure cannot ride on the per-document loop. Name it once per
        // workspace report instead.
        if let Some(disclosure) = profile_withholding_pull_disclosure(&snapshot) {
            self.client
                .log_message(MessageType::WARNING, disclosure)
                .await;
        }
        let mut items = Vec::with_capacity(documents.len());
        // Serve the stored delivery selection (#1973). Disclose a partial
        // delivery state once per workspace report rather than once per
        // document; the per-document membership still comes from the stored
        // selection so push and pull agree.
        let mut disclosed = false;
        for (uri, quarantine, raw_version) in documents {
            let quarantine = project_pull_quarantine(&snapshot, quarantine);
            // Quarantined (dirty-buffer) documents serve one Information
            // marker under a distinct result id, same as the document pull
            // handler (#1970/#7771); other documents are unaffected.
            let version = raw_version.map(i64::from);
            let mut result_id = result_ids.document_id(&snapshot, &uri);
            if let Some(marker) = &quarantine {
                result_id = quarantined_document_result_id(&result_id, marker.reason);
            }
            let previous = params
                .previous_result_ids
                .iter()
                .find(|entry| entry.uri == uri)
                .map(|entry| entry.value.as_str());
            if previous == Some(result_id.as_str()) {
                items.push(WorkspaceDocumentDiagnosticReport::Unchanged(
                    WorkspaceUnchangedDocumentDiagnosticReport {
                        uri,
                        version,
                        unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport {
                            result_id,
                        },
                    },
                ));
                continue;
            }
            if !disclosed {
                if let Some(disclosure) = pull_delivery_disclosure(&snapshot) {
                    self.client
                        .log_message(MessageType::WARNING, disclosure)
                        .await;
                }
                disclosed = true;
            }
            let diagnostics = if let Some(marker) = quarantine {
                self.disclose_pull_withdrawal(&snapshot, &uri, &marker)
                    .await;
                withdrawn_quarantine_diagnostics(marker.reason)
            } else {
                result_ids.delivered_diagnostics_for_uri(&snapshot, &uri)
            };
            items.push(WorkspaceDocumentDiagnosticReport::Full(
                WorkspaceFullDocumentDiagnosticReport {
                    uri,
                    version,
                    full_document_diagnostic_report:
                        tower_lsp_server::ls_types::FullDocumentDiagnosticReport {
                            result_id: Some(result_id),
                            items: diagnostics,
                        },
                },
            ));
        }
        Ok(WorkspaceDiagnosticReport { items }.into())
    }

    /// Inner `workspace/executeCommand` handler, wrapped by the trait
    /// method so redacted protocol tracing (#2035, RIPR-SPEC-0137)
    /// covers every exit point.
    async fn execute_command_inner(
        &self,
        params: ExecuteCommandParams,
    ) -> LspResult<Option<LSPAny>> {
        // Typed ingress bound (#2034): reject oversized argument payloads
        // before any command dispatch, refresh, or packet lookup.
        check_execute_command_arguments(&params.arguments)?;
        if params.command == REFRESH_COMMAND {
            if self.configuration_failure().is_some() {
                // A retry must re-read the repository configuration. The
                // normal refresh guard intentionally refuses to run while a
                // config error is latched, so relying on a later file-watch
                // event would make the advertised retry route dishonest.
                self.reload_repository_config().await;
                return Ok(None);
            }
            // #16548: a settings change the client announced just before
            // this command may still be awaiting its `workspace/configuration`
            // answer. Starting now would run the full inventory under the
            // previous settings, and the pull would then invalidate it and
            // replace it with a deferred-seam run, so the seam evidence this
            // command asks for would never be published. Wait for the pull,
            // bounded; an unanswered pull does not hold the command.
            self.config_pull
                .wait_until_settled(EXPLICIT_REFRESH_SETTINGS_WAIT)
                .await;
            // Explicit refresh: run the full seam inventory (RIPR-SPEC-0105).
            // This is the demand path that transitions a seams_deferred snapshot
            // to full/limited with complete seam evidence.
            self.refresh_diagnostics(RefreshScope::Full, RefreshReason::ExplicitRefresh)
                .await;
            return Ok(None);
        }
        // A context command that cannot answer returns a typed InvalidParams
        // error naming the accepted argument shapes, never a bare null: a
        // null gave editor and agent clients nothing to correct.
        if params.command == COLLECT_CONTEXT_COMMAND {
            let (key, id) = context_command_target(
                COLLECT_CONTEXT_COMMAND,
                &params.arguments,
                &["gap_id", "seam_id", "finding_id"],
                COLLECT_CONTEXT_ARGUMENT_SHAPES,
            )?;
            return match self.collect_context_packet(&params.arguments).await {
                Some(packet) => Ok(Some(packet)),
                None => Err(context_target_not_found(COLLECT_CONTEXT_COMMAND, key, &id)),
            };
        }
        if params.command == COLLECT_EVIDENCE_CONTEXT_COMMAND {
            let (key, id) = context_command_target(
                COLLECT_EVIDENCE_CONTEXT_COMMAND,
                &params.arguments,
                &["seam_id"],
                COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES,
            )?;
            return match self.collect_evidence_context_packet(&params.arguments) {
                Some(packet) => Ok(Some(packet)),
                None => Err(context_target_not_found(
                    COLLECT_EVIDENCE_CONTEXT_COMMAND,
                    key,
                    &id,
                )),
            };
        }
        if params.command == COLLECT_WORKSPACE_STATUS_COMMAND {
            return Ok(self.collect_workspace_status());
        }
        if params.command == COLLECT_REPAIR_PACKET_COMMAND {
            let gap_id = match params.arguments.first() {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::Object(args)) => optional_id_argument(
                    COLLECT_REPAIR_PACKET_COMMAND,
                    args,
                    "gap_id",
                    COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES,
                )?
                .map(str::trim),
                Some(_) => {
                    return Err(LspError::invalid_params(format!(
                        "`{COLLECT_REPAIR_PACKET_COMMAND}` expects \
{COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES}"
                    )));
                }
            };
            return Ok(self.collect_repair_packet(gap_id));
        }
        if params.command == COLLECT_TOP_LIMITATION_COMMAND {
            return Ok(self.collect_top_limitation());
        }
        if params.command == COLLECT_RECEIPT_STATUS_COMMAND {
            return Ok(self.collect_receipt_status());
        }
        if params.command == SHOW_RELATED_TEST_COMMAND {
            // Generic-client related-test navigation: answer with
            // `window/showDocument`, guarded by the negotiated capability
            // and the current snapshot. Navigation only.
            let snapshot = if self
                .analysis_health_for_currentness()
                .allows_current_repairs()
                && self.workspace_root_authority().allows_analysis()
            {
                self.latest_analysis
                    .lock()
                    .ok()
                    .and_then(|value| value.clone())
            } else {
                None
            };
            let client_features = self
                .client_features
                .lock()
                .map(|features| features.clone())
                .unwrap_or_else(|_| ClientFeatureProfile::unsupported());
            let show = super::actions::show_related_test_params(
                &params.arguments,
                snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
                &client_features,
            )
            .map_err(LspError::invalid_params)?;
            // Bounded by the shared client-request liveness bound (#5278): a
            // client that advertises showDocument but never answers must not
            // park the command handler. Any failure or timeout reports
            // `shown: false`.
            let shown = self
                .bounded_client_request(self.client.show_document(show))
                .await;
            return Ok(Some(
                serde_json::json!({ "shown": matches!(shown, Ok(true)) }),
            ));
        }
        // Stable unsupported-command response (#1628): a command the server
        // does not execute — including client-registered `ripr.copy*` and
        // `ripr.openRelatedTest` commands, which run client-side — is
        // rejected with a determinate protocol error instead of a silent
        // no-op, so a client that forwards an unadvertised command learns
        // about it.
        Err(LspError::invalid_params(format!(
            "unsupported command `{}`: not a server-executed ripr command",
            params.command
        )))
    }

    /// Inner `codeAction/resolve` handler, wrapped by the trait method so
    /// redacted protocol tracing (#2035, RIPR-SPEC-0137) covers every exit
    /// point. Applies the same health/root gate and negotiated
    /// client-command policy as `code_action` (#1751, RIPR-SPEC-0129).
    fn code_action_resolve_inner(&self, action: CodeAction) -> LspResult<CodeAction> {
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        let health = self.analysis_health_for_currentness();
        let root_allows_analysis = self.workspace_root_authority().allows_analysis();
        let action_snapshot = (health.allows_current_repairs() && root_allows_analysis)
            .then_some(snapshot)
            .flatten();
        // A poisoned profile store fails closed to the unsupported profile,
        // same as `code_action` (#1776).
        let client_features = self
            .client_features
            .lock()
            .map(|features| features.clone())
            .unwrap_or_else(|_| ClientFeatureProfile::unsupported());
        resolve_action(
            action,
            action_snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
            &client_features,
        )
        .map_err(LspError::invalid_params)
    }

    async fn collect_context_packet(&self, arguments: &[LSPAny]) -> Option<LSPAny> {
        let args = context_arguments(arguments)?;
        let snapshot = self.latest_analysis.lock().ok()?.clone();
        if let Some(gap_id) = args.get("gap_id").and_then(|v| v.as_str()) {
            let snapshot = snapshot.as_ref()?;
            let config = self.analysis_config()?;
            if let Some(packet) = collect_gap_record_context_packet(
                &snapshot.root,
                config.repo_config(),
                args,
                gap_id,
            ) {
                return Some(packet);
            }
            // #16984: a finding diagnostic publishes its canonical gap id as
            // `data.diagnostic_id`, and the LSP never writes a gap ledger, so
            // a client copying that id had no route but `finding_id`. Without
            // an explicitly named ledger, resolve the id through the current
            // snapshot's unique finding that carries it; an explicit
            // `gap_ledger` keeps the ledger as the only source.
            let explicit_ledger = args
                .get("gap_ledger")
                .and_then(|value| value.as_str())
                .is_some_and(|value| !value.trim().is_empty());
            if explicit_ledger {
                return None;
            }
            let finding = snapshot.finding_by_canonical_gap_id(gap_id.trim())?;
            return self.finding_context_packet(snapshot, finding);
        }
        if let Some(seam_id) = args.get("seam_id").and_then(|v| v.as_str()) {
            let Some(snapshot) = snapshot.as_ref() else {
                return Some(self.stale_seam_evidence_response(
                    args,
                    "the workspace input changed and no current analysis snapshot is available",
                ));
            };
            if let Some(reason) = self.seam_command_stale_reason(args, snapshot) {
                return Some(self.stale_seam_evidence_response(args, reason));
            }
            let seam = snapshot.classified_seam_by_id(seam_id)?;
            let (causal_projection, causal_projection_warning) =
                crate::app::causal_projection::CausalDeltaArtifact::load_optional(&snapshot.root);
            if let Some(warning) = causal_projection_warning {
                // Client-visible warning, not hidden stderr (#1997): the
                // bounded/redacted message goes to the standard log channel.
                self.client
                    .log_message(
                        MessageType::WARNING,
                        super::component_outcome::bounded_message(&warning),
                    )
                    .await;
            }
            let packet =
                crate::output::agent_seam_packets::render_agent_seam_packets_json_with_causal(
                    std::slice::from_ref(seam),
                    None,
                    causal_projection.as_ref(),
                );
            return serde_json::from_str(&packet).ok();
        }
        let snapshot = snapshot?;
        let finding_id = args.get("finding_id").and_then(|v| v.as_str())?;
        let finding = snapshot.finding_by_id(finding_id)?;
        self.finding_context_packet(&snapshot, finding)
    }

    /// The context packet for one snapshot finding, shared by the
    /// `finding_id` route and the canonical-gap-id route of
    /// `ripr.collectContext`.
    fn finding_context_packet(
        &self,
        snapshot: &AnalysisSnapshot,
        finding: &crate::domain::Finding,
    ) -> Option<LSPAny> {
        let max_related_tests = self
            .analysis_config()
            .map(|config| config.repo_config().reports().max_related_tests())
            .unwrap_or(crate::config::DEFAULT_CONTEXT_RELATED_TESTS);
        // #5994: this session's evidence came from the saved-worktree
        // analysis (staged and unstaged tracked edits), so the packet's
        // witness command must replay that diff source — the same override
        // the CLI context route applies (#4909). Without it the packet ships
        // a command that cannot see its own finding.
        let explain_command = self.analysis_config().map(|config| {
            let input = config.check_input(&snapshot.root);
            crate::app::finding_navigation_with_worktree(&input, None, false, true)
                .explain_command(&finding.id)
        });
        // #8743: severity resolves through this session's repo config so the
        // packet stays wire-identical to the CLI route; without a loaded
        // config the class profile default applies, as in the DTO.
        let session_config = self.analysis_config();
        let default_config;
        let config: &crate::config::RiprConfig = match session_config.as_ref() {
            Some(config) => config.repo_config(),
            None => {
                default_config = crate::config::RiprConfig::default();
                &default_config
            }
        };
        let rendered = crate::output::json::render_context_packet_with_explain_command(
            finding,
            max_related_tests,
            config,
            explain_command,
            &snapshot.root,
        );
        serde_json::from_str(&rendered).ok()
    }

    fn collect_evidence_context_packet(&self, arguments: &[LSPAny]) -> Option<LSPAny> {
        let args = context_arguments(arguments)?;
        let snapshot = self.latest_analysis.lock().ok()?.clone();
        let seam_id = args.get("seam_id").and_then(|v| v.as_str())?;
        let Some(snapshot) = snapshot.as_ref() else {
            return Some(self.stale_seam_evidence_response(
                args,
                "the workspace input changed and no current analysis snapshot is available",
            ));
        };
        if let Some(reason) = self.seam_command_stale_reason(args, snapshot) {
            return Some(self.stale_seam_evidence_response(args, reason));
        }
        let seam = snapshot.classified_seam_by_id(seam_id)?;
        Some(evidence_context_packet(snapshot, seam))
    }

    fn seam_command_stale_reason(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        snapshot: &AnalysisSnapshot,
    ) -> Option<&'static str> {
        let health = self.analysis_health_snapshot();
        let legacy_test_snapshot = health.snapshot_id.is_none()
            && health.attempt_id.is_none()
            && health.reason.is_none()
            && health.current_input_identity.is_none();
        // A same-input refresh that is merely queued or in flight does not
        // make the committed snapshot's evidence stale: the snapshot's
        // evidence describes exactly the input the running refresh is
        // re-deriving, so the copy serves current evidence instead of a
        // staleness disclosure (#7408 matrix — the save's debounced refresh
        // racing the context copy read the just-committed full-seam snapshot
        // as stale). Staleness stays for inputs that genuinely moved.
        let same_input_refresh_in_flight = matches!(
            health.state,
            AnalysisAttemptState::Queued | AnalysisAttemptState::Running
        ) && health.current_input_identity.is_some()
            && health.current_input_identity == snapshot.input_identity_id();
        if !same_input_refresh_in_flight
            && !legacy_test_snapshot
            && !health.allows_current_repairs()
        {
            return Some("analysis input is no longer current; refresh the workspace evidence");
        }
        if snapshot.seams_deferred {
            return Some(
                "the current deferred refresh does not retain the cited full spot evidence",
            );
        }
        let cited_identity = args
            .get("evidence_identity")
            .filter(|value| !value.is_null());
        if let Some(cited_identity) = cited_identity {
            if !AnalysisSnapshot::evidence_identities_match(
                Some(cited_identity),
                Some(&snapshot.evidence_identity()),
            ) {
                return Some("the cited spot evidence belongs to an older snapshot");
            }
        } else if !legacy_test_snapshot {
            return Some("the cited spot action has no evidence identity");
        }
        let seam_id = args.get("seam_id").and_then(|v| v.as_str());
        if seam_id.is_some_and(|id| snapshot.classified_seam_by_id(id).is_none()) {
            return Some("the cited spot is absent from the current full spot evidence");
        }
        None
    }

    fn stale_seam_evidence_response(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        reason: &str,
    ) -> LSPAny {
        let snapshot = self
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        let health = self.analysis_health_snapshot();
        let stale_evidence_identity = args
            .get("evidence_identity")
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| {
                serde_json::json!({
                    "seam_id": args.get("seam_id").and_then(|value| value.as_str()),
                })
            });
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "lsp_seam_evidence",
            "status": "stale",
            "seam_id": args.get("seam_id").and_then(|value| value.as_str()),
            "stale_evidence_identity": stale_evidence_identity,
            "current_snapshot_id": snapshot
                .as_ref()
                .and_then(|value| value.refresh.snapshot_id.clone())
                .or(health.snapshot_id),
            "current_input_identity": snapshot
                .as_ref()
                .and_then(|value| value.input_identity_id())
                .or(health.current_input_identity),
            "invalidation_reason": reason,
            "recovery_route": REFRESH_COMMAND,
            "recovery_command": REFRESH_COMMAND,
            "limits_note": "Static editor evidence only; refresh before using gap context or repair guidance.",
        })
    }

    /// Per-document dirty/quarantine projection for the workspace status
    /// payload (#1970). Names each open document's buffer state and the
    /// saved/analyzed content identities so the status surface shows the
    /// saved-workspace authority explicitly instead of presenting
    /// saved-state diagnostics as current for a dirty buffer. Identities
    /// are SHA-256 digests of saved content only; unsaved buffer text is
    /// never included.
    ///
    /// #5998: a document whose changed lines sit outside the committed
    /// snapshot's analyzed partition is reported `not_analyzed` — never
    /// `clean`/`served` — with the budget raise and sidecar restart as the
    /// recovery, so "no diagnostics" can never read as "analyzed and clean".
    ///
    /// #7205: a changed document whose language is configured but not
    /// enabled has the same honesty gap when no budget stop exists (the
    /// selector skips disabled languages, so `partial_scope` is never
    /// recorded). Those rows use a distinct `language_adapter_not_enabled`
    /// reason so they cannot be mistaken for the #5998 partition case.
    fn open_document_statuses_json(
        &self,
        snapshot: Option<&AnalysisSnapshot>,
    ) -> serde_json::Value {
        // Read the root before the document lock so the status projection
        // discloses the same out-of-root reason as hover and pull (#15462).
        let effective_root = self.effective_root();
        let Ok(documents) = self.quarantine.documents.lock() else {
            return serde_json::json!([]);
        };
        let statuses = documents
            .documents
            .values()
            .map(|state| {
                let quarantined = state.is_quarantined();
                let relative = snapshot.and_then(|snapshot| {
                    super::uri::file_uri_relative_to_root(&snapshot.root, &state.uri)
                });
                let outside_partition = relative.as_ref().is_some_and(|relative| {
                    snapshot
                        .and_then(|snapshot| snapshot.partial_scope.as_ref())
                        .is_some_and(|scope| scope.changed_outside_partition(relative))
                });
                // #5998 wins when both apply: a budget-bound partial run
                // already named the file `outside_analyzed_partition`.
                let adapter_language = (!outside_partition)
                    .then_some(relative.as_ref())
                    .flatten()
                    .and_then(|relative| {
                        snapshot.and_then(|snapshot| {
                            snapshot
                                .unavailable_adapter
                                .not_enabled_language(relative, snapshot.language_view.as_ref())
                        })
                    });
                let not_analyzed = outside_partition || adapter_language.is_some();
                serde_json::json!({
                    "uri": state.uri.as_str(),
                    "path": state.path.display().to_string(),
                    "version": state.version,
                    "state": if quarantined {
                        "quarantined"
                    } else if not_analyzed {
                        "not_analyzed"
                    } else {
                        "clean"
                    },
                    "diagnostics_authority": "saved_workspace",
                    "line_local_diagnostics": if quarantined {
                        "withdrawn"
                    } else if not_analyzed {
                        "not_analyzed"
                    } else {
                        "served"
                    },
                    // #5998 reason/recovery stay on a quarantined document:
                    // `state`/`line_local_diagnostics` already say
                    // quarantined/withdrawn. The new #7205 reason is gated
                    // off while dirty so it cannot overwrite that disclosure.
                    "not_analyzed_reason": if outside_partition {
                        serde_json::Value::String("outside_analyzed_partition".to_string())
                    } else if !quarantined && adapter_language.is_some() {
                        serde_json::Value::String("language_adapter_not_enabled".to_string())
                    } else {
                        serde_json::Value::Null
                    },
                    "not_analyzed_recovery": if outside_partition {
                        snapshot
                            .map(|snapshot| {
                                serde_json::Value::String(outside_partition_recovery(
                                    snapshot.partial_scope.as_ref(),
                                ))
                            })
                            .unwrap_or(serde_json::Value::Null)
                    } else if let (false, Some(language)) = (quarantined, adapter_language) {
                        let config = self.analysis_config();
                        serde_json::Value::String(language_adapter_not_enabled_recovery(
                            language,
                            config.as_ref(),
                            1,
                        ))
                    } else {
                        serde_json::Value::Null
                    },
                    "staleness_reason": state.quarantine.as_ref().map(|quarantine| {
                        disclosed_staleness_reason(
                            effective_root.as_deref(),
                            &state.path,
                            quarantine.reason,
                        )
                        .as_str()
                    }),
                    "last_saved_content_identity": state.saved_digest,
                    "analyzed_saved_content_identity": state.analyzed_saved_digest,
                    "analyzed_input_identity": state.analyzed_input_identity,
                })
            })
            .collect::<Vec<_>>();
        serde_json::Value::Array(statuses)
    }

    fn collect_workspace_status(&self) -> Option<LSPAny> {
        // Same currentness projection as hover, code actions and the repair
        // packet (#13680): a snapshot older than the saved revision, or one
        // inside the interactive debounce window, is not current, so status
        // must not report it as current or hand out its top packet (#13783).
        let health = self.analysis_health_for_currentness();
        let authority = self.workspace_root_authority();
        let latest_analysis = self.latest_analysis.lock().ok()?.clone();
        let open_documents = self.open_document_statuses_json(latest_analysis.as_deref());
        let snapshot = match latest_analysis {
            None => {
                let top_limitation = top_limitation_dto(&health, None, &authority).into_json();
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "workspace_status",
                    "run_status": health.run_status(),
                    "analysis_status": self.analysis_status_payload_for_health(&health),
                    "snapshot_age_ms": serde_json::Value::Null,
                    "snapshot_duration_ms": serde_json::Value::Null,
                    "diagnostics": serde_json::Value::Null,
                    "diagnostic_budget": serde_json::Value::Null,
                    "diagnostic_budget_state": {
                        "status": "unavailable",
                        "reason": "no_snapshot",
                    },
                    "top_actionable_packet": serde_json::Value::Null,
                    "gap_artifact_currentness": [],
                    "top_limitation": top_limitation,
                    "open_documents": open_documents,
                    "report_paths": workspace_status_report_paths(),
                    "refresh_command": REFRESH_COMMAND,
                    "limits_note": "Static evidence only; advisory, not a gate decision.",
                }));
            }
            Some(snapshot) => snapshot,
        };
        let health = self.effective_health_for_snapshot(health, &snapshot);
        let analysis_status = self.analysis_status_payload_for_health(&health);

        let age_ms = snapshot
            .refresh
            .age()
            .map(|d| serde_json::Value::from(d.as_millis() as u64))
            .unwrap_or(serde_json::Value::Null);
        let duration_ms = snapshot
            .refresh
            .duration
            .map(|d| serde_json::Value::from(d.as_millis() as u64))
            .unwrap_or(serde_json::Value::Null);

        let total_diagnostics = snapshot.diagnostic_count();
        let files = snapshot.diagnostic_uri_count();
        let raw_signals = snapshot.finding_count();
        let canonical_items = snapshot.canonical_finding_count();
        let actionable_diagnostics = snapshot.actionable_diagnostic_count();
        let seam_diagnostics = snapshot.seam_diagnostic_count();
        let gap_artifacts = snapshot.gap_artifacts.len();
        let actionable_gap_artifacts = snapshot
            .gap_artifacts
            .iter()
            .filter(|a| a.is_actionable_gap())
            .count();
        let gap_artifact_rejections = snapshot.gap_artifact_rejections.len();
        let gap_artifact_currentness = snapshot
            .gap_artifacts
            .iter()
            .filter_map(|artifact| artifact.corpus_currentness_json())
            .collect::<Vec<_>>();

        // Project the stored delivery selection (#1973): the same outcome
        // push publication and both pull handlers serve, not a re-evaluated
        // budget. A snapshot without a committed selection (unit-test
        // fixture) reports the selection state honestly as not committed.
        let (diagnostic_budget_json, diagnostic_budget_state) = match &snapshot.delivery_selection {
            Some(selection) => match &selection.outcome {
                DiagnosticDeliveryOutcome::Applied { result, .. } => (
                    diagnostic_budget_result_json(result),
                    serde_json::json!({
                        "status": "available",
                        "inline_detail_measurement": "not_available",
                    }),
                ),
                DiagnosticDeliveryOutcome::Unavailable { reason, detail } => (
                    serde_json::Value::Null,
                    diagnostic_budget_unavailable_state(reason.as_status_reason(), detail),
                ),
            },
            None => (
                serde_json::Value::Null,
                serde_json::json!({
                    "status": "unavailable",
                    "reason": "selection_not_committed",
                }),
            ),
        };

        let top_actionable_packet =
            if health.allows_current_repairs() && authority.allows_analysis() {
                workspace_status_top_actionable_packet(&snapshot)
            } else {
                serde_json::Value::Null
            };
        let top_limitation = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

        let run_status = health.run_status();

        // Compact receipt/outcome summary — reuses the same artifact readers
        // as collect_receipt_status so the cockpit's single status call
        // surfaces receipt state without a second round-trip.
        let root = match self.root.lock().ok() {
            Some(r) => r.clone(),
            None => {
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "workspace_status",
                    "run_status": run_status,
                    "analysis_status": analysis_status,
                    "snapshot_age_ms": age_ms,
                    "snapshot_duration_ms": duration_ms,
                    "diagnostics": {
                        "total": total_diagnostics,
                        "files": files,
                        "findings": raw_signals,
                        "raw_signals": raw_signals,
                        "canonical_items": canonical_items,
                        "actionable_diagnostics": actionable_diagnostics,
                        "seam_diagnostics": seam_diagnostics,
                        "gap_artifacts": gap_artifacts,
                        "actionable_gap_artifacts": actionable_gap_artifacts,
                        "gap_artifact_rejections": gap_artifact_rejections,
                        "out_of_scope_test_file_findings": snapshot.out_of_scope_test_file_findings,
                        "owner_opt_out_findings": snapshot.owner_opt_out_findings,
                        "owner_opt_out_reason": owner_opt_out_reason(snapshot.owner_opt_out_findings),
                    },
                    "diagnostic_budget": diagnostic_budget_json.clone(),
                    "diagnostic_budget_state": diagnostic_budget_state.clone(),
                    "top_actionable_packet": top_actionable_packet,
                    "gap_artifact_currentness": gap_artifact_currentness,
                    "top_limitation": top_limitation,
                    "receipt_status_summary": serde_json::Value::Null,
                    "open_documents": open_documents,
                    "report_paths": workspace_status_report_paths(),
                    "refresh_command": REFRESH_COMMAND,
                    "limits_note": SAVED_WORKTREE_LIMITS_NOTE,
                }));
            }
        };
        let receipt_status_summary = workspace_status_receipt_summary(&root, &snapshot);

        let mut status_json = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "workspace_status",
            "run_status": run_status,
            "analysis_status": analysis_status,
            "snapshot_age_ms": age_ms,
            "snapshot_duration_ms": duration_ms,
            "diagnostics": {
                "total": total_diagnostics,
                "files": files,
                "findings": raw_signals,
                "raw_signals": raw_signals,
                "canonical_items": canonical_items,
                "actionable_diagnostics": actionable_diagnostics,
                "seam_diagnostics": seam_diagnostics,
                "gap_artifacts": gap_artifacts,
                "actionable_gap_artifacts": actionable_gap_artifacts,
                "gap_artifact_rejections": gap_artifact_rejections,
                "out_of_scope_test_file_findings": snapshot.out_of_scope_test_file_findings,
                        "owner_opt_out_findings": snapshot.owner_opt_out_findings,
                        "owner_opt_out_reason": owner_opt_out_reason(snapshot.owner_opt_out_findings),
            },
            "diagnostic_budget": diagnostic_budget_json,
            "diagnostic_budget_state": diagnostic_budget_state,
            "top_actionable_packet": top_actionable_packet,
            "gap_artifact_currentness": gap_artifact_currentness,
            "top_limitation": top_limitation,
            "receipt_status_summary": receipt_status_summary,
            "harness_registry": workspace_status_harness_summary(&snapshot),
            "open_documents": open_documents,
            "report_paths": workspace_status_report_paths(),
            "refresh_command": REFRESH_COMMAND,
            "limits_note": SAVED_WORKTREE_LIMITS_NOTE,
        });
        // Repositories without registrations keep the documented absent-field
        // contract: the key is removed rather than serialized as null.
        if matches!(
            snapshot.harness_facts,
            crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered
        ) && let Some(object) = status_json.as_object_mut()
        {
            object.remove("harness_registry");
        }
        Some(status_json)
    }
}

fn diagnostic_budget_unavailable_state(
    reason: &'static str,
    error: impl std::fmt::Display,
) -> serde_json::Value {
    serde_json::json!({
        "status": "unavailable",
        "reason": reason,
        "detail": error.to_string(),
    })
}

fn diagnostic_budget_result_json(
    result: &crate::lsp::diagnostic_budget::DiagnosticBudgetResult,
) -> serde_json::Value {
    let selected = result
        .selected
        .iter()
        .map(|item| {
            serde_json::json!({
                "canonical_id": item.canonical_id,
                "document": item.document,
                "payload_bytes": item.payload_bytes,
                "inline_detail_omitted": item.inline_detail_omitted,
            })
        })
        .collect::<Vec<_>>();
    let omitted = result
        .omitted
        .iter()
        .map(|item| {
            serde_json::json!({
                "canonical_id": item.canonical_id,
                "reason": omitted_diagnostic_reason_name(item.reason),
            })
        })
        .collect::<Vec<_>>();
    let overflow_reasons = result
        .overflow_reasons
        .iter()
        .map(|reason| overflow_reason_name(*reason))
        .collect::<Vec<_>>();
    serde_json::json!({
        "schema_version": result.schema_version,
        "snapshot_profile_budget_identity": result.snapshot_profile_budget_identity,
        "complete_evidence_identity": result.complete_evidence_identity,
        "continuation_or_inspect_route": result.continuation_or_inspect_route,
        "selection_basis_version": result.selection_basis_version,
        "total_canonical_items": result.total_canonical_items,
        "eligible_items": result.eligible_items,
        "selected_count": result.selected.len(),
        "omitted_count": result.omitted.len(),
        "selected": selected,
        "omitted": omitted,
        "selected_bytes": result.selected_bytes,
        "complete_bytes": result.complete_bytes,
        "overflowed": result.overflowed,
        "overflow_reasons": overflow_reasons,
        "inline_detail_measurement": "not_available",
    })
}

/// Most omitted items `ripr/listActionableItems` lists; `omitted_count`
/// still reports the full number.
const LIST_ACTIONABLE_OMITTED_MAX: usize = 200;

/// Most profile-hidden gaps `ripr/listActionableItems` lists;
/// `hidden_gap_count` still reports the full number.
const LIST_ACTIONABLE_HIDDEN_MAX: usize = 50;

/// The `*_unknown`-class findings the actionable profile withholds from
/// every diagnostic and gap-listing surface (RIPR-SPEC-0069; the exclusion
/// is locked by #4418 — missing static evidence is neither a diagnostic nor
/// a gap). #5276: they are disclosed, never published, so an agent can tell
/// "analysis complete, nothing to do" apart from "a finding exists but the
/// profile withholds it".
fn finding_is_withheld_unknown(finding: &crate::domain::Finding) -> bool {
    super::diagnostics::finding_is_withheld_unknown(finding)
}

/// The `diagnostic_profile = "full"` recovery route named wherever profile
/// withholding is disclosed (#5276). One owner so every agent-facing surface
/// words the escape hatch identically.
fn diagnostic_profile_full_recovery_route() -> &'static str {
    "set the session initialization option {\"ripr\": {\"diagnosticProfile\": \"full\"}} to serve withheld findings on every channel"
}

/// Clone-free count/class summary of the `*_unknown` findings the
/// actionable profile withholds. A finding counts as withheld only when its
/// canonical group is not visible under the profile: an unknown member of a
/// published mixed-class group is represented by that published diagnostic,
/// not withheld (PR #5452 review). `None` when there is no snapshot; a
/// non-actionable profile withholds nothing, so it summarizes as a zero
/// count with no classes.
fn withheld_unknown_summary(snapshot: &AnalysisSnapshot) -> Option<(usize, Vec<&'static str>)> {
    if snapshot.diagnostic_profile != LspDiagnosticProfile::Actionable {
        return Some((0, Vec::new()));
    }
    let mut count = 0usize;
    let mut classes = std::collections::BTreeSet::new();
    for (primary, members) in super::diagnostics::canonical_group_members(&snapshot.findings) {
        if super::diagnostics::finding_is_visible_in_profile(
            LspDiagnosticProfile::Actionable,
            primary,
        ) {
            continue;
        }
        for finding in members {
            if finding_is_withheld_unknown(finding) {
                count += 1;
                classes.insert(finding.class.as_str());
            }
        }
    }
    Some((count, classes.into_iter().collect()))
}

/// Count/class summary of the preview-language gap-class findings the
/// actionable profile withholds (#11296). Counted per canonical group, like
/// `withheld_unknown_summary`. A non-actionable profile withholds nothing.
fn withheld_preview_summary(snapshot: &AnalysisSnapshot) -> (usize, Vec<&'static str>) {
    let withheld = super::diagnostics::withheld_preview_gap_findings(
        snapshot.diagnostic_profile,
        &snapshot.findings,
    );
    let classes = withheld
        .iter()
        .map(|finding| finding.class.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    (withheld.len(), classes.into_iter().collect())
}

/// Count/class summary of the non-preview candidate-actionable gap findings
/// (`no_static_path`, `weakly_exposed`, `reachable_unrevealed`) the
/// actionable profile withholds because they carry no fix route (#11798): the
/// headline "I changed a function nothing tests" case. Disjoint from the
/// `*_unknown` and preview sets.
fn withheld_static_gap_summary(snapshot: &AnalysisSnapshot) -> (usize, Vec<&'static str>) {
    let withheld =
        super::diagnostics::withheld_gap_findings(snapshot.diagnostic_profile, &snapshot.findings)
            .into_iter()
            .filter(|finding| {
                !super::diagnostics::finding_is_withheld_preview_profile_finding(finding)
            })
            .collect::<Vec<_>>();
    let classes = withheld
        .iter()
        .map(|finding| finding.class.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    (withheld.len(), classes.into_iter().collect())
}

/// Combined disclosure summary (#5276, #11296, #11798): every
/// candidate-actionable finding the active profile does not publish, split
/// into its disjoint `*_unknown`, preview-language and static-gap shares.
struct WithheldSummary {
    /// Total withheld findings; reconciles `finding_count` with the
    /// published diagnostics.
    count: usize,
    classes: Vec<&'static str>,
    /// Preview-language share of `count` (#11296).
    preview: usize,
    /// Non-preview gap-class share of `count` (#11798).
    gap: usize,
}

fn withheld_findings_summary(snapshot: &AnalysisSnapshot) -> Option<WithheldSummary> {
    let (unknown, mut classes) = withheld_unknown_summary(snapshot)?;
    let (preview, preview_classes) = withheld_preview_summary(snapshot);
    let (gap, gap_classes) = withheld_static_gap_summary(snapshot);
    classes.extend(preview_classes);
    classes.extend(gap_classes);
    classes.sort_unstable();
    classes.dedup();
    Some(WithheldSummary {
        count: unknown + preview + gap,
        classes,
        preview,
        gap,
    })
}

/// The status-surface payload for profile withholding (#5276): present with
/// a zero count when nothing is withheld, and `null` only when no snapshot
/// exists. `preview_count` (#11296) and `gap_count` (#11798) are the
/// preview-language and static-gap shares of `count`.
fn withheld_findings_status_payload(summary: Option<WithheldSummary>) -> LSPAny {
    match summary {
        None => serde_json::Value::Null,
        Some(WithheldSummary { count: 0, .. }) => {
            serde_json::json!({ "count": 0, "preview_count": 0, "gap_count": 0, "classes": [], "recovery_route": serde_json::Value::Null })
        }
        Some(summary) => serde_json::json!({
            "count": summary.count,
            "preview_count": summary.preview,
            "gap_count": summary.gap,
            "classes": summary.classes,
            "recovery_route": diagnostic_profile_full_recovery_route(),
        }),
    }
}

/// Pull-side disclosure naming the profile-withheld findings (#5276,
/// #11798). A pull that serves zero items must not read as "no findings":
/// the same one-line disclosure the status and listing surfaces carry names
/// the withholding and the `full` escape hatch here too.
fn profile_withholding_pull_disclosure(snapshot: &AnalysisSnapshot) -> Option<String> {
    let summary = withheld_findings_summary(snapshot)?;
    let count = summary.count;
    (count > 0).then(|| {
        // The `*_unknown` wording is unchanged when nothing else is
        // withheld; other shares are named only when they exist.
        let unknown = count - summary.preview - summary.gap;
        let subject = match (unknown, summary.preview, summary.gap) {
            (_, 0, 0) => format!("{count} finding(s) of the *_unknown classes"),
            (0, _, 0) => format!("{count} preview-language finding(s)"),
            (0, 0, _) => {
                format!("{count} finding(s) with no static test path found or weak static evidence")
            }
            (unknown, preview, gap) => {
                let mut parts = Vec::new();
                if unknown > 0 {
                    parts.push(format!("{unknown} of the *_unknown classes"));
                }
                if preview > 0 {
                    parts.push(format!("{preview} preview-language"));
                }
                if gap > 0 {
                    parts.push(format!(
                        "{gap} with no static test path found or weak static evidence"
                    ));
                }
                format!("{count} finding(s) ({})", parts.join(", "))
            }
        };
        format!(
            "ripr withheld {subject} from diagnostics (actionable profile, RIPR-SPEC-0069); {}",
            diagnostic_profile_full_recovery_route()
        )
    })
}

fn omitted_diagnostic_reason_name(
    reason: crate::lsp::diagnostic_budget::OmittedDiagnosticReason,
) -> &'static str {
    match reason {
        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::ProfileFiltered => {
            "profile_filtered"
        }
        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::DocumentItemLimit => {
            "document_item_limit"
        }
        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::WorkspaceItemLimit => {
            "workspace_item_limit"
        }
        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::SerializedByteLimit => {
            "serialized_byte_limit"
        }
    }
}

fn overflow_reason_name(
    reason: crate::lsp::diagnostic_budget::DiagnosticOverflowReason,
) -> &'static str {
    match reason {
        crate::lsp::diagnostic_budget::DiagnosticOverflowReason::DocumentItemLimit => {
            "document_item_limit"
        }
        crate::lsp::diagnostic_budget::DiagnosticOverflowReason::WorkspaceItemLimit => {
            "workspace_item_limit"
        }
        crate::lsp::diagnostic_budget::DiagnosticOverflowReason::SerializedByteLimit => {
            "serialized_byte_limit"
        }
        crate::lsp::diagnostic_budget::DiagnosticOverflowReason::InlineDetailLimit => {
            "inline_detail_limit"
        }
    }
}

/// Bound on omitted canonical identities embedded in the push-delivery
/// omission disclosure. The full omission list stays available through the
/// continuation route and the workspace-status budget projection.
const PUSH_BUDGET_DISCLOSURE_MAX_OMITTED_ITEMS: usize = 20;

/// Compute the one delivery selection for a snapshot (#1973). Called once at
/// refresh-transaction prepare time (before any publication); the result is
/// stored on the snapshot and read by push publication and both pull
/// handlers, so no transport re-evaluates the budget with a different
/// result.
pub(super) fn compute_delivery_selection(
    snapshot: &AnalysisSnapshot,
) -> Arc<crate::lsp::diagnostic_budget::DiagnosticDeliverySelection> {
    let complete_evidence_identity =
        super::diagnostics::complete_diagnostic_evidence_identity(snapshot);
    let snapshot_profile_identity = snapshot
        .input_identity_id()
        .unwrap_or_else(|| complete_evidence_identity.clone());
    Arc::new(
        crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
            &snapshot.diagnostics_by_uri,
            &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
            &snapshot_profile_identity,
            &complete_evidence_identity,
        ),
    )
}

/// Bounded pull-side disclosure for a partial delivery state (#1973).
/// Returns `None` when the stored selection is complete — profile filtering
/// alone does not make a delivery partial — mirroring the push omission
/// disclosure. When the pull transport serves a partial, collapsed, or
/// unfiltered-fallback delivery, the state is named and the retrieval route
/// for the complete evidence is given; an empty or unchanged report never
/// hides the overflow.
fn pull_delivery_disclosure(snapshot: &AnalysisSnapshot) -> Option<String> {
    let selection = snapshot.delivery_selection.as_ref()?;
    match &selection.outcome {
        DiagnosticDeliveryOutcome::Applied { result, .. } => {
            let route = result.continuation_or_inspect_route.as_str();
            if result.selected.is_empty() && result.total_canonical_items > 0 {
                return Some(format!(
                    "ripr pull diagnostic delivery served zero of {} items: every item was omitted by the delivery budget (profile filtering or delivery limits); retrieve the complete evidence via {route}",
                    result.total_canonical_items
                ));
            }
            if result.overflowed {
                let overflow_reasons = result
                    .overflow_reasons
                    .iter()
                    .map(|reason| overflow_reason_name(*reason))
                    .collect::<Vec<_>>()
                    .join(",");
                return Some(format!(
                    "ripr pull diagnostic delivery is partial: {} of {} items omitted by the delivery budget (overflow: {overflow_reasons}); retrieve the omitted evidence via {route}",
                    result.omitted.len(),
                    result.total_canonical_items
                ));
            }
            None
        }
        DiagnosticDeliveryOutcome::Unavailable { detail, .. } => Some(format!(
            "ripr pull diagnostic delivery budget unavailable ({detail}); served all diagnostics unfiltered: budget enforcement was not applied, delivery completeness is unknown"
        )),
    }
}

/// Bounded machine-readable omission disclosure for one push publication
/// round. Returns `None` when the budget did not overflow — profile filtering
/// alone does not make a publication partial — so non-overflowed publications
/// stay silent. Field names mirror `diagnostic_budget_result_json` so the log
/// payload and the workspace-status budget projection agree.
fn push_budget_omission_disclosure(
    result: &crate::lsp::diagnostic_budget::DiagnosticBudgetResult,
    budget: &crate::lsp::diagnostic_budget::DiagnosticBudget,
    document_by_canonical_id: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    if !result.overflowed {
        return None;
    }
    let mut omitted_by_document: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    for item in &result.omitted {
        if let Some(document) = document_by_canonical_id.get(&item.canonical_id) {
            *omitted_by_document.entry(document.clone()).or_insert(0) += 1;
        }
    }
    let omitted_items = result
        .omitted
        .iter()
        .take(PUSH_BUDGET_DISCLOSURE_MAX_OMITTED_ITEMS)
        .map(|item| {
            serde_json::json!({
                "canonical_id": item.canonical_id,
                "reason": omitted_diagnostic_reason_name(item.reason),
            })
        })
        .collect::<Vec<_>>();
    let overflow_reasons = result
        .overflow_reasons
        .iter()
        .map(|reason| overflow_reason_name(*reason))
        .collect::<Vec<_>>();
    let payload = serde_json::json!({
        "kind": "push_delivery_budget_omission",
        "schema_version": result.schema_version,
        "budget": {
            "max_items_per_document": budget.max_items_per_document,
            "max_items_per_workspace_response": budget.max_items_per_workspace_response,
            "max_serialized_bytes": budget.max_serialized_bytes,
            "max_inline_detail_bytes": budget.max_inline_detail_bytes,
        },
        "total_canonical_items": result.total_canonical_items,
        "eligible_items": result.eligible_items,
        "complete_bytes": result.complete_bytes,
        "selected_count": result.selected.len(),
        "selected_bytes": result.selected_bytes,
        "omitted_count": result.omitted.len(),
        "overflow_reasons": overflow_reasons,
        "omitted_by_document": omitted_by_document,
        "omitted_items": omitted_items,
        "omitted_items_total": result.omitted.len(),
        "omitted_items_truncated": result.omitted.len() > PUSH_BUDGET_DISCLOSURE_MAX_OMITTED_ITEMS,
        "continuation_or_inspect_route": result.continuation_or_inspect_route,
    });
    Some(format!(
        "ripr push diagnostic delivery budget overflowed; publication is partial: {payload}"
    ))
}

/// Restore the prior *served* publication during transaction rollback. The
/// stored baseline contains raw diagnostics; publishing it directly would
/// bypass the prior budget when a newer refresh is cancelled.
fn rollback_push_diagnostics(
    uri: &Uri,
    raw: &[Diagnostic],
    selection: Option<&crate::lsp::diagnostic_budget::DiagnosticDeliverySelection>,
    omission: Option<&crate::lsp::diagnostic_budget::DocumentDeliveryOmission>,
    quarantined: bool,
) -> Vec<Diagnostic> {
    if quarantined || raw.is_empty() {
        return Vec::new();
    }
    let mut served = selection.map_or_else(
        || raw.to_vec(),
        |selection| selection.diagnostics_for_document(uri.as_str(), raw),
    );
    if let Some(omission) = omission {
        served.push(delivery_omission_diagnostic(omission));
    }
    served
}

/// Disclosure for the budget-error fallback: every diagnostic is published
/// unfiltered, so no delivery limit was enforced — a partial state that must
/// be named rather than presented as a normal complete publication.
fn push_budget_zero_selection_log_message(
    result: &crate::lsp::diagnostic_budget::DiagnosticBudgetResult,
) -> String {
    format!(
        "ripr push diagnostic delivery budget selected zero of {} items; published nothing for this round: every item was omitted by the budget (profile filtering or delivery limits)",
        result.total_canonical_items
    )
}

fn push_budget_unavailable_log_message(detail: &str) -> String {
    format!(
        "ripr push diagnostic delivery budget unavailable ({detail}); published all diagnostics unfiltered: budget enforcement was not applied, delivery completeness is unknown"
    )
}

/// The pull result id for a quarantined document (#1970/#7771). Distinct
/// from the served-set id so a client cannot treat the withdrawn marker as
/// unchanged relative to the previously served diagnostics. The reason is
/// folded in so a later reason change cannot hide behind `unchanged`.
fn quarantined_document_result_id(base: &str, reason: DocumentStalenessReason) -> String {
    format!("{base}:{}:quarantined", reason.as_str())
}

/// The pull result identity for the pre-analysis state (#7774). A literal,
/// not a payload digest: there is no snapshot to derive from and the served
/// payload is the constant pending marker. The recovery id is folded in so
/// a blocking-state change (for example configuration getting fixed)
/// produces a fresh identity — the client re-renders the marker instead of
/// holding a stale route behind `unchanged`.
fn analysis_pending_result_id(recovery: &AnalysisPendingRecovery) -> String {
    format!("ripr:analysis-pending:{}", recovery.payload_identity())
}

/// The withdrawal variant identity (#8731 review): the pre-analysis marker
/// and the withdrawal marker share the recovery route but differ in payload,
/// so a client that already holds the pre-analysis payload must not answer
/// `unchanged` for the withdrawal marker — a second failure arriving while
/// the pre-analysis marker is still shown would otherwise leave the client
/// holding stale route text behind the unchanged contract.
fn analysis_pending_withdrawal_result_id(recovery: &AnalysisPendingRecovery) -> String {
    format!("{}:withdrawn", analysis_pending_result_id(recovery))
}

/// The recovery route the pre-analysis marker may promise (#7774 review):
/// `refresh_diagnostics` returns before analysis when configuration has
/// failed or the workspace root authority does not admit analysis, so a
/// blocked state must surface its own route rather than save/refresh.
fn analysis_pending_recovery_for(
    configuration_failure: Option<&AnalysisFailure>,
    authority: &WorkspaceRootAuthority,
) -> AnalysisPendingRecovery {
    if configuration_failure.is_some() {
        return AnalysisPendingRecovery::FixConfiguration;
    }
    if authority.effective_root.is_none() || !authority.allows_analysis() {
        return AnalysisPendingRecovery::RootBlocked(root_recovery_route(&authority.state));
    }
    AnalysisPendingRecovery::SaveOrRefresh
}

/// The pre-analysis document pull report (#7774): one Information marker
/// under the stable pending identity, or `unchanged` when the client
/// already holds exactly that report.
fn analysis_pending_document_report(
    previous_result_id: Option<String>,
    recovery: AnalysisPendingRecovery,
) -> DocumentDiagnosticReport {
    analysis_pending_document_report_for(previous_result_id, recovery, false)
}

/// The withdrawal variant for a blocking failure latched after a snapshot
/// committed (#8731): the same stable pending identity and `unchanged`
/// contract as the pre-analysis report, but the marker names the
/// withdrawal instead of the never-analyzed state.
fn analysis_pending_document_report_withdrawn(
    previous_result_id: Option<String>,
    recovery: AnalysisPendingRecovery,
) -> DocumentDiagnosticReport {
    analysis_pending_document_report_for(previous_result_id, recovery, true)
}

fn analysis_pending_document_report_for(
    previous_result_id: Option<String>,
    recovery: AnalysisPendingRecovery,
    withdrawn: bool,
) -> DocumentDiagnosticReport {
    let result_id = if withdrawn {
        analysis_pending_withdrawal_result_id(&recovery)
    } else {
        analysis_pending_result_id(&recovery)
    };
    if previous_result_id.as_deref() == Some(result_id.as_str()) {
        return DocumentDiagnosticReport::Unchanged(RelatedUnchangedDocumentDiagnosticReport {
            related_documents: None,
            unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport { result_id },
        });
    }
    let items = if withdrawn {
        analysis_pending_withdrawal_diagnostics(recovery)
    } else {
        analysis_pending_diagnostics(recovery)
    };
    DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
        related_documents: None,
        full_document_diagnostic_report: tower_lsp_server::ls_types::FullDocumentDiagnosticReport {
            result_id: Some(result_id),
            items,
        },
    })
}

/// The pre-analysis workspace pull report (#7774): the pending marker rides
/// one full report per document URI the client already tracks, under the
/// same stable identity as the document pull path; previously served
/// pending reports answer `unchanged`. A cold client with an empty
/// previous-result-id set gets an empty item list because a workspace
/// report item requires a document URI — the document pull path discloses
/// the state for every open file.
fn analysis_pending_workspace_report(
    params: &WorkspaceDiagnosticParams,
    recovery: AnalysisPendingRecovery,
) -> WorkspaceDiagnosticReport {
    analysis_pending_workspace_report_for(params, recovery, false)
}

/// The withdrawal variant of the workspace pending report (#8731): same
/// per-tracked-URI identity contract as the pre-analysis report, with the
/// withdrawal marker payload.
fn analysis_pending_workspace_report_withdrawn(
    params: &WorkspaceDiagnosticParams,
    recovery: AnalysisPendingRecovery,
) -> WorkspaceDiagnosticReport {
    analysis_pending_workspace_report_for(params, recovery, true)
}

fn analysis_pending_workspace_report_for(
    params: &WorkspaceDiagnosticParams,
    recovery: AnalysisPendingRecovery,
    withdrawn: bool,
) -> WorkspaceDiagnosticReport {
    let result_id = if withdrawn {
        analysis_pending_withdrawal_result_id(&recovery)
    } else {
        analysis_pending_result_id(&recovery)
    };
    let items = if withdrawn {
        analysis_pending_withdrawal_diagnostics(recovery)
    } else {
        analysis_pending_diagnostics(recovery)
    };
    let mut report_items = Vec::with_capacity(params.previous_result_ids.len());
    for entry in &params.previous_result_ids {
        if entry.value == result_id {
            report_items.push(WorkspaceDocumentDiagnosticReport::Unchanged(
                WorkspaceUnchangedDocumentDiagnosticReport {
                    uri: entry.uri.clone(),
                    version: None,
                    unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport {
                        result_id: result_id.clone(),
                    },
                },
            ));
            continue;
        }
        report_items.push(WorkspaceDocumentDiagnosticReport::Full(
            WorkspaceFullDocumentDiagnosticReport {
                uri: entry.uri.clone(),
                version: None,
                full_document_diagnostic_report:
                    tower_lsp_server::ls_types::FullDocumentDiagnosticReport {
                        result_id: Some(result_id.clone()),
                        items: items.clone(),
                    },
            },
        ));
    }
    WorkspaceDiagnosticReport {
        items: report_items,
    }
}

/// Disclosure emitted once per quarantine episode when a dirty document's
/// line-local diagnostics are withdrawn (#1970).
fn quarantine_withdrawal_log_message(path: &Path, reason: DocumentStalenessReason) -> String {
    let recovery = match reason {
        DocumentStalenessReason::InvalidIncrementalChange => {
            "revert the file or close and reopen it so ripr receives the full document again"
        }
        DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent => {
            "save the file to analyze the new saved state"
        }
        DocumentStalenessReason::DocumentStoreLimitReached => {
            "close other open files, then reopen this file so ripr can track it"
        }
        DocumentStalenessReason::NoAnalyzedSavedContent => {
            "save the file if it is new, then refresh (`ripr.refresh`)"
        }
        DocumentStalenessReason::SavedContentNotYetAnalyzed => {
            "they return when ripr analyzes the saved file; run `ripr.refresh` if they do not"
        }
        DocumentStalenessReason::OutsideAnalyzedRoot => {
            "open this file's repository in its own editor window or session; saving or refreshing analyzes only the selected workspace root"
        }
    };
    format!(
        "ripr: line-local diagnostics withdrawn for {}: {} ({}); {recovery}",
        path.display(),
        reason.description(),
        reason.as_str(),
    )
}

/// The response and its result ID must describe the root that produced the
/// captured snapshot, even if a folder change has since withdrawn that root.
/// Resolve path containment only after releasing the snapshot and document locks.
fn project_pull_quarantine(
    snapshot: &AnalysisSnapshot,
    quarantine: Option<PullQuarantine>,
) -> Option<PullQuarantine> {
    let mut marker = quarantine?;
    marker.reason = disclosed_staleness_reason(Some(&snapshot.root), &marker.path, marker.reason);
    Some(marker)
}

/// The quarantine reading for one pre-read document state (#1747): the
/// lock-free core behind [`Backend::document_quarantine`]. Publish sites
/// read the state once via `with_document_state` and derive both the
/// decision and the bound version from that one read, so a concurrent
/// edit cannot slip between them.
fn quarantine_from_state(state: &DocumentState) -> Option<(PathBuf, DocumentStalenessReason)> {
    let quarantine = state.quarantine.as_ref()?;
    Some((state.path.clone(), quarantine.reason))
}

/// The quarantine state of an open document against a refresh
/// transaction's pending analyzed identity (#1970): what the state will
/// be once this snapshot commits. Publication filters on this so a
/// document is withdrawn or re-served against the identity the
/// in-flight snapshot carries, while the committed state only advances
/// at commit time. Takes the pre-read state (#1747) so the decision and
/// the bound version derive from one read.
fn quarantine_for_pending_from_state(
    state: &DocumentState,
    pending_analyzed: &BTreeMap<Uri, Option<String>>,
) -> Option<(PathBuf, DocumentStalenessReason)> {
    let Some(analyzed) = pending_analyzed.get(&state.uri) else {
        return state
            .quarantine
            .as_ref()
            .map(|quarantine| (state.path.clone(), quarantine.reason));
    };
    state
        .staleness_for_analyzed(analyzed.as_ref())
        .map(|reason| (state.path.clone(), reason))
}

/// Disclosure emitted when a document's quarantine lifts and its line-local
/// diagnostics are served again (#1970).
fn quarantine_restored_log_message(path: &Path) -> String {
    format!(
        "ripr: line-local diagnostics restored for {}: the buffer matches the analyzed saved content again",
        path.display(),
    )
}

#[cfg(test)]
mod diagnostic_budget_projection_tests;

fn workspace_status_report_paths() -> serde_json::Value {
    serde_json::json!({
        "actionable_gaps": "target/ripr/reports/actionable-gaps.json",
        "first_useful_action": DEFAULT_FIRST_USEFUL_ACTION_OUT,
        "gap_decision_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
        "start_here": "target/ripr/reports/start-here.json",
    })
}

/// Reason token for the owner opt-out disclosure on workspace status (#14136):
/// the shared `owner_mutants_skip` token when findings were withheld, otherwise
/// `null`, so a status reader never sees a reason without a count. The token is
/// fixed because the LSP check input supplies no suppression policy, so the
/// withheld set is exactly the owner opt-outs; a policy file in the editor
/// would need its own reason (#14610).
fn owner_opt_out_reason(withheld: usize) -> serde_json::Value {
    if withheld == 0 {
        serde_json::Value::Null
    } else {
        serde_json::Value::String(
            crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip
                .as_str()
                .to_string(),
        )
    }
}

/// Bounded harness-registry disclosure for `collect_workspace_status`.
/// Preserves the three documented states: Null when the repository has no
/// registrations, `available: false` for a limited run that did not
/// compute harness facts, and the registration summaries when facts are
/// complete (#3605).
fn workspace_status_harness_summary(snapshot: &AnalysisSnapshot) -> serde_json::Value {
    match &snapshot.harness_facts {
        crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered => serde_json::Value::Null,
        crate::lsp::state::HarnessFactsOnSnapshot::Unknown => serde_json::json!({
            "available": false,
            "reason": "unknown_this_run",
        }),
        crate::lsp::state::HarnessFactsOnSnapshot::UnavailableLimitedRun => serde_json::json!({
            "available": false,
            "reason": "limited_run",
        }),
        crate::lsp::state::HarnessFactsOnSnapshot::Complete(projections) => {
            let registrations: Vec<serde_json::Value> = projections
                .iter()
                .map(|projection| {
                    serde_json::json!({
                        "registration_id": projection.registration_id,
                        "harness_kind": projection.harness_kind,
                        "adapter": projection.adapter,
                        "target": projection.target.to_string_lossy(),
                        "subject_count": projection.subjects.len(),
                        "limitation_count": projection.limitations.len(),
                    })
                })
                .collect();
            serde_json::json!({ "available": true, "registrations": registrations })
        }
    }
}

/// Compact receipt/outcome summary for `collect_workspace_status`.
/// Reuses the same artifact readers as `collect_receipt_status` so the
/// cockpit's single status call shows receipt state without a second
/// round-trip. Returns a JSON object or Null on any read/parse failure.
fn workspace_status_receipt_summary(
    root: &std::path::Path,
    snapshot: &AnalysisSnapshot,
) -> serde_json::Value {
    let top_gap = snapshot
        .gap_artifacts
        .iter()
        .find(|a| a.is_safe_projection_input() && a.is_actionable_gap());

    // receipt_status: movement from ledger.
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let receipt_movement = top_gap
        .map(|artifact| receipt_status_from_ledger(root, &ledger_path, artifact).0)
        .unwrap_or_else(|| serde_json::Value::String("not_available".to_string()));

    // latest_attempt_outcome from swarm-attempt-ledger.json.
    let attempt_ledger_path = root.join("target/ripr/reports/swarm-attempt-ledger.json");
    let latest_attempt_outcome = read_latest_attempt_outcome(&attempt_ledger_path, top_gap);

    // route_quality_summary from route-quality.json.
    let route_quality_path = root.join("target/ripr/reports/route-quality.json");
    let route_quality_summary = read_route_quality_summary(&route_quality_path);

    serde_json::json!({
        "receipt_movement": receipt_movement,
        "latest_attempt_outcome": latest_attempt_outcome,
        "route_quality_summary": route_quality_summary,
    })
}

/// #5998: the recovery route an opened document outside the analyzed
/// partition carries on the workspace status payload. Refreshing inside the
/// session re-runs the identical limited partition, so the route names the
/// budget override the selector computed plus the sidecar restart that makes
/// it effective — the same route the run-level disclosures name (#5999). The
/// selector minimum admits the next excluded file, not necessarily every
/// unselected document, so the route says to raise further when the document
/// is still reported not_analyzed (#6853 review).
fn outside_partition_recovery(partial_scope: Option<&crate::analysis::PartialDiffScope>) -> String {
    let raise = match partial_scope {
        Some(scope) => scope.budget_raise_instruction(),
        None => "raise RIPR_PARTIAL_DIFF_FILE_BUDGET or RIPR_PARTIAL_DIFF_LINE_BUDGET".to_string(),
    };
    format!(
        "{raise}, then restart the language server so the raised environment is read; \
         raise further if this document is still reported not_analyzed"
    )
}

/// #7205 / #2962: project one shared [`LanguageAvailabilityReport`] per
/// skipped language for LSP status and editor recovery.
fn unavailable_language_availability_input(
    language: crate::domain::LanguageId,
    file_count: usize,
    config: Option<&crate::lsp::config::LspAnalysisConfig>,
) -> (
    crate::domain::language_availability::LanguageAvailabilityInput,
    Option<bool>,
) {
    use crate::domain::language_availability::{
        AutoDetectionPolicy, ConfiguredIntent, LanguageAvailabilityInput,
    };
    let repo = config.map(|value| value.repo_config());
    // Detection also runs for a ripr.toml without a `languages.enabled` list.
    let auto_defaulted =
        repo.is_none_or(|value| !crate::config::languages_enabled_is_explicit(value));
    let enabled = repo.map(|value| {
        value
            .languages()
            .enabled()
            .contains(&unavailable_language_config_entry(language))
    });
    let auto_enabled = auto_defaulted
        && enabled == Some(true)
        && matches!(
            unavailable_language_config_entry(language),
            crate::domain::LanguageId::Python | crate::domain::LanguageId::TypeScript
        );
    let input = LanguageAvailabilityInput {
        project_detected: true,
        file_count,
        configured: match enabled {
            Some(true) if !auto_enabled => ConfiguredIntent::Enabled,
            Some(false) => ConfiguredIntent::Disabled,
            _ => ConfiguredIntent::Unspecified,
        },
        auto_policy: if auto_enabled {
            AutoDetectionPolicy::WhenDetected
        } else {
            AutoDetectionPolicy::Never
        },
        ..LanguageAvailabilityInput::for_language(language)
    };
    (input, enabled)
}

fn unavailable_language_config_entry(id: crate::domain::LanguageId) -> crate::domain::LanguageId {
    match id {
        crate::domain::LanguageId::JavaScript => crate::domain::LanguageId::TypeScript,
        other => other,
    }
}

fn resolve_unavailable_language_report(
    language: crate::domain::LanguageId,
    file_count: usize,
    config: Option<&crate::lsp::config::LspAnalysisConfig>,
) -> (
    crate::domain::language_availability::LanguageAvailabilityReport,
    Option<bool>,
) {
    use crate::domain::language_availability::resolve_language_availability;
    let (input, enabled) = unavailable_language_availability_input(language, file_count, config);
    (resolve_language_availability(&input), enabled)
}

fn lsp_recovery_from_availability_report(
    report: &crate::domain::language_availability::LanguageAvailabilityReport,
) -> String {
    use crate::domain::language_availability::unavailable_recovery;
    if let Some(recovery) = unavailable_recovery(report) {
        return recovery.to_string();
    }
    let language = report.language;
    // An adapter that is not compiled into this binary cannot be enabled by
    // configuration (config parsing rejects it), whatever the configured
    // intent resolved to; the only route is the build prerequisite.
    if !report.compiled_available {
        return language.unavailable_adapter_recovery();
    }
    let mut recovery = format!(
        "add \"{}\" to [languages] enabled in ripr.toml, then restart the language server \
         so the enabled adapter is read",
        language.as_str()
    );
    if let Some(prerequisite) = language.enable_prerequisite() {
        recovery.push_str("; ");
        recovery.push_str(&prerequisite);
    }
    recovery
}

fn unavailable_language_recovery(
    config: Option<&crate::lsp::config::LspAnalysisConfig>,
    language: &str,
    file_count: usize,
) -> String {
    match crate::domain::LanguageId::from_wire(language) {
        Some(id) => language_adapter_not_enabled_recovery(id, config, file_count),
        None => format!("enable the {language} adapter in [languages] enabled in ripr.toml"),
    }
}

impl Backend {
    fn unavailable_language_status_row(
        &self,
        language: String,
        file_count: usize,
    ) -> serde_json::Value {
        let config = self.analysis_config();
        let Some(id) = crate::domain::LanguageId::from_wire(&language) else {
            return serde_json::json!({
                "language": language,
                "file_count": file_count,
                "availability_state": serde_json::Value::Null,
                "remediation": [],
                "recovery": unavailable_language_recovery(config.as_ref(), &language, file_count),
            });
        };
        let (report, enabled) =
            resolve_unavailable_language_report(id, file_count, config.as_ref());
        serde_json::json!({
            "language": language,
            "file_count": file_count,
            "availability_state": enabled.map(|_| report.state.as_str()),
            "remediation": if enabled.is_some() {
                report.remediation.clone()
            } else {
                Vec::<String>::new()
            },
            "recovery": lsp_recovery_from_availability_report(&report),
        })
    }
}

/// #7205: recovery for a changed document whose adapter was not enabled.
/// Refreshing the session cannot enable a language the process did not
/// load. When the adapter is compiled in, the route names `[languages]
/// enabled` and the sidecar restart, then appends
/// [`crate::domain::LanguageId::enable_prerequisite`] so compiled-in Perl
/// does not claim enablement plus restart is sufficient. When it is not
/// compiled in (Perl on the default build), enablement is not enough —
/// the shared [`LanguageAvailabilityReport`] resolver names the build route
/// (#2962).
pub(super) fn language_adapter_not_enabled_recovery(
    language: crate::domain::LanguageId,
    config: Option<&crate::lsp::config::LspAnalysisConfig>,
    file_count: usize,
) -> String {
    let (report, _) = resolve_unavailable_language_report(language, file_count, config);
    lsp_recovery_from_availability_report(&report)
}

#[cfg(test)]
mod language_adapter_recovery_tests;

fn workspace_status_run_status(snapshot: &AnalysisSnapshot) -> &'static str {
    super::diagnostics::derive_run_status_with_outcome(
        &snapshot.findings,
        &snapshot.gap_artifact_rejections,
        &snapshot.gap_artifacts,
        snapshot.seams_deferred,
        snapshot.partial_scope.is_some(),
        &snapshot.component_outcomes,
        snapshot.analysis_outcome.as_ref(),
    )
}

fn workspace_status_top_actionable_packet(snapshot: &AnalysisSnapshot) -> serde_json::Value {
    let artifact = snapshot
        .gap_artifacts
        .iter()
        .find(|a| a.is_safe_projection_input() && a.is_actionable_gap());
    let Some(artifact) = artifact else {
        return serde_json::Value::Null;
    };
    let canonical_gap_id = artifact
        .identities()
        .first()
        .and_then(|id| id.canonical_gap_id.as_deref())
        .unwrap_or("");
    // #4001: the status packet names the selected workspace, like the
    // diagnostic, hover and action projections of the same artifact.
    let bind = |command: Option<&String>| {
        command
            .and_then(|command| {
                super::gap_artifacts::bind_portable_command(&snapshot.root, command)
            })
            .unwrap_or_default()
    };
    let verify_command = bind(artifact.verify_commands().first());
    let receipt_command = bind(artifact.receipt_commands().first());
    let file = artifact
        .related_paths()
        .first()
        .map(String::as_str)
        .unwrap_or("");
    let repair_kind = artifact
        .gap_state()
        .unwrap_or(crate::domain::EvidenceState::Actionable.as_str());
    serde_json::json!({
        "canonical_gap_id": canonical_gap_id,
        "file": file,
        "line": serde_json::Value::Null,
        "repair_kind": repair_kind,
        "verify_command": verify_command,
        "receipt_command": receipt_command,
    })
}

#[derive(Debug, PartialEq, Eq)]
struct TopLimitationDto {
    status: &'static str,
    limitation_category: &'static str,
    run_status: &'static str,
    snapshot_id: Option<String>,
    input_identity: Option<String>,
    scope: &'static str,
    completeness: &'static str,
    why_not_actionable: String,
    recovery_route: &'static str,
    sample_sources: Vec<String>,
    selected_count: usize,
    total_count: usize,
    non_claims: Vec<&'static str>,
    analysis_outcome: Option<crate::analysis_outcome::AnalysisOutcome>,
}

impl TopLimitationDto {
    fn into_json(self) -> serde_json::Value {
        let repair_route = self.recovery_route;
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "top_limitation",
            "status": self.status,
            "category": self.limitation_category,
            "limitation_category": self.limitation_category,
            "run_status": self.run_status,
            "snapshot_id": self.snapshot_id,
            "input_identity": self.input_identity,
            "scope": self.scope,
            "completeness": self.completeness,
            "repair_route": repair_route,
            "recovery_route": repair_route,
            "why_not_actionable": self.why_not_actionable,
            "sample_sources": self.sample_sources,
            "selected_count": self.selected_count,
            "total_count": self.total_count,
            "unlock_condition": repair_route,
            "non_claims": self.non_claims,
            "analysis_outcome": self.analysis_outcome,
            "limits_note": "Static evidence only; advisory, not a gate decision.",
        })
    }
}

fn top_limitation_dto(
    health: &AnalysisHealth,
    snapshot: Option<&AnalysisSnapshot>,
    authority: &WorkspaceRootAuthority,
) -> TopLimitationDto {
    let snapshot_id = health.snapshot_id.clone();
    let input_identity = authority.input_identity();
    let analysis_outcome = snapshot.and_then(|snapshot| snapshot.analysis_outcome.clone());
    let common = |status: &'static str,
                  category: &'static str,
                  completeness: &'static str,
                  why_not_actionable: String,
                  recovery_route: &'static str,
                  sample_sources: Vec<String>,
                  selected_count: usize,
                  total_count: usize,
                  non_claims: Vec<&'static str>| TopLimitationDto {
        status,
        limitation_category: category,
        run_status: health.run_status(),
        snapshot_id: snapshot_id.clone(),
        input_identity: input_identity.clone(),
        scope: "workspace",
        completeness,
        why_not_actionable,
        recovery_route,
        sample_sources,
        selected_count,
        total_count,
        non_claims,
        analysis_outcome: analysis_outcome.clone(),
    };

    if !authority.allows_analysis() {
        let (status, why_not_actionable, recovery_route) = match authority.state {
            WorkspaceRootState::WorkspaceAmbiguous => (
                "workspace_ambiguous",
                "workspace root authority is ambiguous; analysis input is not selected",
                SINGLE_ROOT_RESTART_ROUTE,
            ),
            WorkspaceRootState::RootUnavailable => (
                "input_invalid",
                "workspace root authority is unavailable; analysis input is not selected",
                SINGLE_ROOT_RESTART_ROUTE,
            ),
            WorkspaceRootState::RootRemoved => (
                "input_invalid",
                "the selected workspace root was removed; analysis input is invalid",
                SINGLE_ROOT_RESTART_ROUTE,
            ),
            WorkspaceRootState::RootChanged => (
                "snapshot_stale",
                "workspace root changed; the retained analysis input is stale",
                "refresh",
            ),
            WorkspaceRootState::SelectedSingleRoot => (
                "input_invalid",
                "workspace root authority is not available for analysis",
                "refresh",
            ),
        };
        return common(
            status,
            status,
            "incomplete",
            why_not_actionable.to_string(),
            recovery_route,
            Vec::new(),
            1,
            1,
            vec![
                "not a repository-clean signal",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    let Some(snapshot) = snapshot else {
        let (status, why_not_actionable, recovery_route, completeness) = match health.state {
            AnalysisAttemptState::Queued => (
                "analysis_queued",
                "RIPR has queued an analysis attempt but has not produced a snapshot",
                "wait_for_analysis",
                "pending",
            ),
            AnalysisAttemptState::Running => (
                "analysis_running",
                "RIPR is analyzing the workspace and has not produced a snapshot",
                "wait_for_analysis",
                "pending",
            ),
            AnalysisAttemptState::Failed => (
                "analysis_failed",
                "analysis failed before a snapshot was available",
                "refresh",
                "incomplete",
            ),
            _ => (
                "no_snapshot",
                "RIPR has not completed an analysis snapshot yet",
                "refresh",
                "none",
            ),
        };
        return common(
            status,
            status,
            completeness,
            health
                .failure
                .as_ref()
                .map(|failure| format!("{}: {}", failure.kind.as_str(), failure.message))
                .unwrap_or_else(|| why_not_actionable.to_string()),
            recovery_route,
            Vec::new(),
            1,
            1,
            vec![
                "not a repository-clean signal",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    };

    if health.state == AnalysisAttemptState::Failed {
        let why = health
            .failure
            .as_ref()
            .map(|failure| format!("the latest analysis failed: {}", failure.message))
            .unwrap_or_else(|| "the latest analysis failed; the retained snapshot is stale".into());
        return common(
            "analysis_failed_retained_snapshot",
            "analysis_failed_retained_snapshot",
            "stale",
            why,
            "refresh",
            snapshot_id.clone().into_iter().collect(),
            1,
            1,
            vec![
                "retained evidence is stale",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    if matches!(
        health.state,
        AnalysisAttemptState::Queued | AnalysisAttemptState::Running
    ) {
        let (status, why_not_actionable) = if health.state == AnalysisAttemptState::Queued {
            (
                "analysis_queued",
                "RIPR has queued a new analysis attempt; the retained snapshot is not current",
            )
        } else {
            (
                "analysis_running",
                "RIPR is analyzing the workspace; the retained snapshot is not current",
            )
        };
        return common(
            status,
            status,
            "pending",
            why_not_actionable.to_string(),
            "wait_for_analysis",
            snapshot_id.clone().into_iter().collect(),
            1,
            1,
            vec![
                "retained evidence is not current",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    let run_status = health.run_status();
    if run_status == "stale" {
        return common(
            "snapshot_stale",
            "snapshot_stale",
            "stale",
            "the retained analysis snapshot is not current for this workspace".to_string(),
            "refresh",
            snapshot_id.clone().into_iter().collect(),
            1,
            1,
            vec![
                "retained evidence is stale",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }
    if run_status == "seams_deferred" {
        return common(
            "seams_deferred",
            "seams_deferred",
            "deferred",
            "interactive analysis deferred the full gap list".to_string(),
            "refresh",
            Vec::new(),
            1,
            1,
            vec![
                "gap evidence is incomplete",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    if let Some(rejection) = top_gap_artifact_rejection(&snapshot.gap_artifact_rejections) {
        let category = rejection.as_str();
        let (repair_route, why_not_actionable) = workspace_status_rejection_repair(rejection);
        return common(
            "artifact_rejected",
            category,
            "limited",
            why_not_actionable.to_string(),
            repair_route,
            limitation_sample_sources(rejection),
            1,
            snapshot.gap_artifact_rejections.len(),
            limitation_non_claims(category),
        );
    }

    // RIPR-PROP-0019 (#1999): a `limited_partial_scope` run analyzed a
    // deterministic bounded partition of an over-budget diff. Surface the
    // exact selected/uninspected accounting and the only continuation route
    // (raising the explicit budget overrides) — the partial denominator is
    // never presented as complete scope. Ranked above per-finding static
    // limitations, matching `derive_run_status` precedence.
    if let Some(scope) = snapshot.partial_scope.as_ref() {
        return common(
            "limited_partial_scope",
            "limited_partial_scope",
            "limited",
            {
                let uninspected = if scope.has_known_uninspected_scope() {
                    format!(
                        "at least {} changed file(s) and {} changed line(s) were not inspected",
                        scope.uninspected_files_lower_bound,
                        scope.uninspected_changed_lines_lower_bound,
                    )
                } else {
                    "every changed file ripr's language adapters read was selected, but the budget was exceeded, so the \
                     result stays partial"
                        .to_string()
                };
                format!(
                    "analysis inspected {} changed file(s) ({} changed line(s)) of the diff; \
                     {uninspected} (stop reason: {}); to widen the analyzed partition, {}",
                    scope.selected_files.len(),
                    scope.selected_changed_lines,
                    scope.stop_reason.as_str(),
                    scope.widen_instruction(),
                )
            },
            "analysis/diff-scope-budget",
            scope.selected_files.iter().take(3).cloned().collect(),
            scope.selected_files.len(),
            scope
                .selected_files
                .len()
                .saturating_add(scope.uninspected_files_lower_bound),
            vec![
                "not a gate, baseline, badge, or RIPR Zero input",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    if let Some(outcome) = snapshot
        .analysis_outcome
        .as_ref()
        .filter(|outcome| !outcome.kind.is_complete())
    {
        let limitation = outcome.limitations.first();
        let recovery_route = limitation
            .map(|limitation| limitation.recovery.kind.as_str())
            .unwrap_or("inspect_failure");
        let sample_sources = limitation
            .and_then(|limitation| limitation.path.clone())
            .into_iter()
            .collect();
        let why_not_actionable = if outcome.counts.finding_count == 0 {
            format!(
                "the producer reported incomplete static analysis ({}) and zero findings are not a clean result",
                outcome.kind.as_str()
            )
        } else {
            format!(
                "the producer reported incomplete static analysis ({}); reported findings do not make the input complete",
                outcome.kind.as_str()
            )
        };
        let limitation_count = outcome.limitations.len().max(1);
        return common(
            "analysis_outcome_incomplete",
            outcome.kind.as_str(),
            "limited",
            why_not_actionable,
            recovery_route,
            sample_sources,
            1,
            limitation_count,
            vec![
                "not a gate, baseline, badge, or RIPR Zero input",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    let static_limit_count = snapshot
        .findings
        .iter()
        .filter(|finding| finding.static_limit_kind.is_some())
        .count()
        + snapshot
            .gap_artifacts
            .iter()
            .filter(|artifact| artifact.has_static_limit())
            .count();
    if static_limit_count > 0 {
        return common(
            "canonical_static_limitation",
            "canonical_static_limitation",
            "limited",
            "producer-owned static evidence is limited; inspect the named limitation".to_string(),
            "inspect_full_evidence",
            snapshot
                .findings
                .iter()
                .filter(|finding| finding.static_limit_kind.is_some())
                .min_by_key(|finding| finding.id.as_str())
                .map(|finding| vec![finding.id.clone()])
                .unwrap_or_default(),
            static_limit_count,
            static_limit_count,
            vec![
                "not a repair packet",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    if run_status == "limited" || run_status == "cache_limited" {
        return common(
            "run_limited",
            "run_limited",
            "limited",
            "the current analysis run is limited and does not represent complete scope".to_string(),
            "refresh",
            Vec::new(),
            1,
            1,
            vec![
                "not a repository-clean signal",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    if snapshot.diagnostic_profile == LspDiagnosticProfile::Actionable
        && snapshot.finding_count() > 0
        && snapshot.actionable_diagnostic_count() == 0
    {
        return common(
            "no_actionable_item",
            "no_actionable_item",
            "complete",
            "the current actionable profile filtered findings without a bounded next action; inspect full evidence for detail".to_string(),
            "inspect_full_evidence",
            Vec::new(),
            snapshot.finding_count(),
            snapshot.finding_count(),
            vec![
                "not a repository-clean signal",
                "not test adequacy",
                "not runtime evidence",
            ],
        );
    }

    common(
        "no_active_limitation_in_current_scope",
        "no_active_limitation_in_current_scope",
        "complete",
        "no active limitation was reported in the current RIPR analysis scope".to_string(),
        "inspect_full_evidence",
        Vec::new(),
        0,
        0,
        vec![
            "not a repository-clean signal",
            "not test adequacy",
            "not runtime evidence",
        ],
    )
}

fn top_gap_artifact_rejection(
    rejections: &[super::gap_artifacts::GapArtifactRejection],
) -> Option<&super::gap_artifacts::GapArtifactRejection> {
    rejections.iter().min_by_key(|rejection| {
        format!(
            "{}:{:?}",
            rejection.as_str(),
            limitation_sample_sources(rejection)
        )
    })
}

#[cfg(test)]
mod top_limitation_selection_tests;

fn workspace_status_rejection_repair(
    rejection: &super::gap_artifacts::GapArtifactRejection,
) -> (&'static str, &'static str) {
    use super::gap_artifacts::GapArtifactRejection;
    match rejection {
        GapArtifactRejection::StaleArtifact => (
            "regenerate_gap_artifacts",
            "gap artifacts are stale; rerun ripr check to refresh",
        ),
        GapArtifactRejection::StaleSubject(_) => (
            "regenerate_gap_artifacts",
            super::diagnostics::SOURCE_SUBJECT_RECOVERY,
        ),
        GapArtifactRejection::StaleCorpus => (
            "regenerate_gap_artifacts",
            super::diagnostics::SOURCE_SUBJECT_RECOVERY,
        ),
        GapArtifactRejection::UnverifiableSubject(_) => (
            "regenerate_gap_artifacts",
            super::diagnostics::SOURCE_SUBJECT_RECOVERY,
        ),
        GapArtifactRejection::WrongRoot(_) => (
            "verify_workspace_root",
            "gap artifact root does not match workspace root",
        ),
        GapArtifactRejection::UnsupportedSchema(_) => (
            "upgrade_ripr",
            "gap artifact schema version is not supported by this ripr version",
        ),
        GapArtifactRejection::MalformedArtifact(_) => (
            "regenerate_gap_artifacts",
            "gap artifact is malformed; rerun ripr check to regenerate",
        ),
        GapArtifactRejection::MissingIdentity => (
            "regenerate_gap_artifacts",
            "gap artifact is missing a canonical identity; rerun ripr check",
        ),
        GapArtifactRejection::MalformedCommandPayload(_) => (
            "regenerate_gap_artifacts",
            "gap artifact command payload is malformed; rerun ripr check",
        ),
        GapArtifactRejection::OutOfWorkspacePath(_) => (
            "verify_workspace_root",
            "gap artifact references a path outside the workspace",
        ),
        GapArtifactRejection::DisabledLanguage(_) => (
            "enable_language_in_config",
            "gap artifact language is not enabled in ripr config",
        ),
        GapArtifactRejection::UnavailableLanguage(_) => (
            "upgrade_ripr",
            "gap artifact language is not available in this ripr build",
        ),
        GapArtifactRejection::UnsupportedStaticLimitKind(_) => (
            "upgrade_ripr",
            "gap artifact static_limit_kind is not recognized by this ripr version",
        ),
        GapArtifactRejection::UnsupportedKind(_) => (
            "upgrade_ripr",
            "gap artifact kind is not supported by this ripr version",
        ),
    }
}

impl Backend {
    /// `gap_id` is already validated by `optional_id_argument`: `None` means
    /// the caller asked for the top packet, never that a malformed id was
    /// dropped.
    fn collect_repair_packet(&self, gap_id: Option<&str>) -> Option<LSPAny> {
        let health = self.analysis_health_for_currentness();
        if !health.allows_current_repairs() {
            // The reason stays `analysis_snapshot_stale` and the packet stays
            // withheld; the added fields only tell a client whether to retry
            // or recover (#4427).
            let (refresh_state, recovery) = health.repair_block_guidance(
                self.interactive_debounce_window_open
                    .load(Ordering::Acquire),
            );
            let mut sentinel = repair_packet_sentinel("analysis_snapshot_stale");
            sentinel["refresh_state"] = serde_json::json!(refresh_state);
            sentinel["attempt_state"] = serde_json::json!(health.state.as_str());
            sentinel["recovery"] = serde_json::json!(recovery);
            return Some(sentinel);
        }
        let authority = self.workspace_root_authority();
        if !authority.allows_analysis() {
            return Some(repair_packet_sentinel(root_authority_block_reason(
                &authority.state,
            )));
        }
        let root = self.root.lock().ok()?.clone();

        // Try actionable-gaps.json first (preferred: projection-validated).
        let config = self.analysis_config()?;
        let actionable_path = absolute_join(&root, Path::new(DEFAULT_ACTIONABLE_GAPS_OUT));
        if let Some(result) = collect_repair_packet_from_actionable_gaps(
            &root,
            config.repo_config(),
            &actionable_path,
            gap_id,
        ) {
            return Some(result);
        }

        // Fallback: gap-decision-ledger.json using the existing GapRecord machinery.
        let ledger_path = absolute_join(&root, Path::new(DEFAULT_GAP_DECISION_LEDGER_OUT));
        collect_repair_packet_from_ledger(&root, config.repo_config(), &ledger_path, gap_id)
            // Neither source holds a packet: say so and name the route,
            // instead of a null the client can only render as "no response".
            .or_else(|| Some(repair_packet_sentinel(&no_repair_packet_reason(gap_id))))
    }

    fn collect_top_limitation(&self) -> Option<LSPAny> {
        // Same save-currentness projection as workspace status (#13783).
        let health = self.analysis_health_for_currentness();
        let snapshot = self.latest_analysis.lock().ok()?.clone();
        let health = snapshot
            .as_ref()
            .map(|snapshot| self.effective_health_for_snapshot(health.clone(), snapshot))
            .unwrap_or(health);
        let authority = self.workspace_root_authority();
        Some(top_limitation_dto(&health, snapshot.as_deref(), &authority).into_json())
    }

    fn collect_receipt_status(&self) -> Option<LSPAny> {
        let authority = self.workspace_root_authority();
        if !authority.allows_analysis() {
            return Some(root_authority_receipt_status(
                &authority.state,
                self.client_features_projection(),
            ));
        }
        let root = self.root.lock().ok()?.clone();
        let snapshot = match self.latest_analysis.lock().ok()? {
            guard if guard.is_none() => {
                // No snapshot yet — all fields not_available.
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "receipt_status",
                    "status": "no_snapshot",
                    "receipt_status": "not_available",
                    "missing_receipt_reason": "not_available",
                    "copy_receipt_command": "not_available",
                    "open_attempt_ledger": "not_available",
                    "latest_attempt_outcome": "not_available",
                    "route_quality_summary": "not_available",
                    "client_features": self.client_features_projection(),
                    "limits_note": "Static evidence only; advisory, not a gate decision.",
                }));
            }
            guard => guard.clone()?,
        };

        // Derive receipt_status fields from the gap-decision-ledger via the
        // top actionable gap artifact in the snapshot. All counts and outcomes
        // come from real artifact reads — never fabricated.
        let top_gap = snapshot
            .gap_artifacts
            .iter()
            .find(|a| a.is_safe_projection_input() && a.is_actionable_gap());

        // receipt_status: real movement from the top gap's receipt object
        // (sourced from GapRecord.receipt). movement is the only field
        // populated in production v0.1; state is best-effort.
        let (receipt_status_val, missing_receipt_reason_val, copy_receipt_cmd_val) =
            collect_receipt_status_fields(&root, top_gap, &snapshot);

        // open_attempt_ledger: path to swarm-attempt-ledger.json if it exists.
        let attempt_ledger_path = root.join("target/ripr/reports/swarm-attempt-ledger.json");
        let open_attempt_ledger_val = if attempt_ledger_path.is_file() {
            serde_json::Value::String(display_path(&attempt_ledger_path))
        } else {
            serde_json::Value::String("not_available".to_string())
        };

        // latest_attempt_outcome: read swarm-attempt-ledger.json and surface
        // the latest attempt's outcome for the top actionable gap. When the
        // artifact is absent → not_available (absence != no outcome).
        let latest_attempt_outcome_val = read_latest_attempt_outcome(&attempt_ledger_path, top_gap);

        // route_quality_summary: read route-quality.json (RIPR-SPEC-0080
        // output), surface compact summary. not_available when absent or
        // when status = "blocked".
        let route_quality_path = root.join("target/ripr/reports/route-quality.json");
        let route_quality_summary_val = read_route_quality_summary(&route_quality_path);

        Some(serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt_status",
            "receipt_status": receipt_status_val,
            "missing_receipt_reason": missing_receipt_reason_val,
            "copy_receipt_command": copy_receipt_cmd_val,
            "open_attempt_ledger": open_attempt_ledger_val,
            "latest_attempt_outcome": latest_attempt_outcome_val,
            "route_quality_summary": route_quality_summary_val,
            "report_paths": workspace_receipt_status_report_paths(),
            "client_features": self.client_features_projection(),
            "limits_note": "Static evidence only; advisory, not a gate decision.",
        }))
    }
}

#[cfg(test)]
mod gap_record_context_tests;

#[cfg(test)]
mod push_budget_disclosure_tests;

#[cfg(test)]
mod delivery_selection_parity_tests;

#[cfg(test)]
mod work_done_progress_guard_tests;

#[cfg(test)]
mod empty_scope_retry_route_tests;

#[cfg(test)]
mod quarantine_message_tests;

#[cfg(test)]
mod non_rust_clean_open_tests;

#[cfg(test)]
mod list_actionable_items_tests;

#[cfg(test)]
mod analysis_error_cancellation_tests;

#[cfg(test)]
mod pull_disclosure_dedup_tests;

/// Stat identity for on-disk bytes used by [`disk_bytes_equal_text`]. When it
/// is unchanged, the bounded read and digest are reused.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DiskContentStatKey {
    len: u64,
    modified: Option<(u64, u32)>,
    ino: u64,
    /// Device of the file. A path that moves onto another mount (for example
    /// a local tree replaced by a network mount) gets a new key even when the
    /// inode number and timestamps happen to match (#12170).
    dev: u64,
    /// Inode change time. Unlike mtime, no writer can set or restore it
    /// (#12046): an in-place same-length rewrite that puts the old mtime back
    /// still moves ctime. `None` where std exposes no change time (Windows).
    changed: Option<(i64, i64)>,
}

fn disk_content_stat_key(meta: &fs::Metadata) -> DiskContentStatKey {
    let (ino, dev) = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            (meta.ino(), meta.dev())
        }
        #[cfg(not(unix))]
        {
            (0, 0)
        }
    };
    let modified = meta.modified().ok().map(|instant| {
        let duration = instant
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        (duration.as_secs(), duration.subsec_nanos())
    });
    let changed = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some((meta.ctime(), meta.ctime_nsec()))
        }
        #[cfg(not(unix))]
        {
            None
        }
    };
    DiskContentStatKey {
        len: meta.len(),
        modified,
        ino,
        dev,
        changed,
    }
}

/// A file modified within this window of the read can be rewritten again with
/// the same length inside one filesystem timestamp tick (coarse on Windows and
/// some Linux filesystems), which leaves its stat key unchanged. Git's "racy
/// timestamp" rule applies: such a digest is used once and never cached, so a
/// same-length rewrite in the same tick is reread (#12046). A future mtime is
/// treated the same way.
///
/// Off Unix the cache is bypassed entirely: std exposes no inode change time,
/// so a writer that rewrites a file in place with the same length and restores
/// its old mtime would still match the key. Unix keys include ctime, which
/// cannot be restored.
#[cfg(not(test))]
const DISK_EQUALITY_RACY_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
/// Tests use a short window so they can move past it with a brief sleep.
#[cfg(test)]
const DISK_EQUALITY_RACY_WINDOW: std::time::Duration = std::time::Duration::from_millis(150);

fn disk_instant_is_racy(instant: std::time::SystemTime) -> bool {
    std::time::SystemTime::now()
        .duration_since(instant)
        .map(|age| age < DISK_EQUALITY_RACY_WINDOW)
        .unwrap_or(true)
}

/// Whether either the data timestamp or, on Unix, the inode change timestamp
/// is within the racy window. The change time matters because the Unix stat
/// key relies on it, and it can be as coarse as mtime on older kernels.
fn disk_mtime_is_racy(meta: &fs::Metadata) -> bool {
    let Ok(modified) = meta.modified() else {
        return true;
    };
    disk_instant_is_racy(modified) || disk_change_time_is_racy(meta)
}

#[cfg(unix)]
fn disk_change_time_is_racy(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (
        u64::try_from(meta.ctime()),
        u32::try_from(meta.ctime_nsec()),
    ) {
        // `checked_add`: an out-of-range change time must not panic; treat it as racy.
        (Ok(secs), Ok(nanos)) => std::time::UNIX_EPOCH
            .checked_add(std::time::Duration::new(secs, nanos))
            .is_none_or(disk_instant_is_racy),
        _ => true,
    }
}

#[cfg(not(unix))]
fn disk_change_time_is_racy(_meta: &fs::Metadata) -> bool {
    false
}

/// Filesystem types whose timestamps come from a server clock that the local
/// racy-window check cannot compare against (#12170). A file on one of these
/// is never cached: a lagging server clock can stamp a just-written file as
/// older than the window and a same-length rewrite in the same server tick
/// would then match the cached key.
#[cfg(any(target_os = "linux", test))]
const REMOTE_FILESYSTEM_TYPES: &[&str] = &[
    "nfs",
    "nfs3",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "9p",
    "afs",
    "ceph",
    "glusterfs",
    "lustre",
    "ncpfs",
    "davfs",
    "fuse.sshfs",
    "fuse.rclone",
    "fuse.s3fs",
    "fuse.gcsfuse",
];

/// Decodes the `\040`-style octal escapes `/proc/self/mountinfo` uses.
#[cfg(any(target_os = "linux", test))]
fn unescape_mountinfo_field(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal = (bytes[index] == b'\\')
            .then(|| bytes.get(index + 1..index + 4))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match octal {
            Some(byte) => {
                out.push(byte);
                index += 4;
            }
            None => {
                out.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The filesystem type of the longest mount point containing `path`, read from
/// `mountinfo` text. `None` when no mount line matches.
#[cfg(any(target_os = "linux", test))]
fn mountinfo_fstype_for(mountinfo: &str, path: &Path) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in mountinfo.lines() {
        let Some((before, after)) = line.split_once(" - ") else {
            continue;
        };
        let (Some(raw_mount_point), Some(fstype)) = (
            before.split_whitespace().nth(4),
            after.split_whitespace().next(),
        ) else {
            continue;
        };
        let mount_point = unescape_mountinfo_field(raw_mount_point);
        let mount_path = Path::new(&mount_point);
        if path.starts_with(mount_path) {
            let depth = mount_path.components().count();
            if best
                .as_ref()
                .is_none_or(|(best_depth, _)| depth >= *best_depth)
            {
                best = Some((depth, fstype.to_string()));
            }
        }
    }
    best.map(|(_, fstype)| fstype)
}

#[cfg(any(target_os = "linux", test))]
fn fstype_is_remote(fstype: &str) -> bool {
    // Any FUSE subtype other than the block-device `fuseblk` (ntfs-3g, exfat)
    // may be network-backed (ftpfs, gvfsd-fuse, ...), so it is treated as
    // remote: an unneeded reread is only a cost.
    REMOTE_FILESYSTEM_TYPES.contains(&fstype)
        || (fstype != "fuseblk" && (fstype == "fuse" || fstype.starts_with("fuse.")))
}

/// Whether the digest of `path` must not be cached because its timestamps may
/// come from another machine's clock. Linux reads the mount table; a path or
/// table that cannot be resolved is treated as remote (a reread is only a
/// cost). Other platforms keep the local-clock racy window (documented limit).
fn disk_path_may_be_remote(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(canonical) = fs::canonicalize(path) else {
            return true;
        };
        let Ok(table) = fs::read_to_string("/proc/self/mountinfo") else {
            return true;
        };
        mountinfo_fstype_for(&table, &canonical).is_none_or(|fstype| fstype_is_remote(&fstype))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

/// Whether `path` has an extension the Python or TypeScript/JavaScript
/// adapters analyze. Other non-Rust files (Markdown, TOML, JSON) open
/// without a refresh, as before #18070.
fn path_is_analyzed_non_rust_source(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("py" | "pyi" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
    )
}

/// What a clean `didOpen` compares against the committed snapshot to decide
/// whether it still needs a refresh (#18070).
enum CommittedOpenCheck {
    RustConsumed(String),
    PersistedNonRust {
        path: PathBuf,
        analysis_started: std::time::SystemTime,
    },
}

/// The analyzed basis a clean `didOpen` may adopt from the committed snapshot
/// (#18070): a Rust path's producer-captured digest, or, for a non-Rust path,
/// its persisted saved bytes, the basis a refresh records for an open
/// non-Rust document, when those bytes predate the analysis start.
enum CommittedOpenBasis {
    RustConsumed(String),
    PersistedNonRust {
        analysis_started: std::time::SystemTime,
    },
}

type DiskEqualityDigestCache = Mutex<BTreeMap<PathBuf, (DiskContentStatKey, Option<String>)>>;

static DISK_EQUALITY_DIGEST_CACHE: LazyLock<DiskEqualityDigestCache> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

#[cfg(test)]
thread_local! {
    static DISK_EQUALITY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Resets this thread's read counter. The digest cache itself is process-wide
/// and the tests run in parallel, so clearing it here would evict another
/// test's entry between that test's two lookups and make it count a second
/// read. Each test digests its own per-thread temp path, so no clear is needed.
#[cfg(test)]
fn reset_disk_equality_read_cache_for_tests() {
    DISK_EQUALITY_READS.with(|reads| reads.set(0));
}

fn cached_disk_content_digest(
    path: &Path,
    stat_key: &DiskContentStatKey,
    bypass_cache: bool,
) -> Option<String> {
    cached_disk_content_digest_with(path, stat_key, bypass_cache, disk_path_may_be_remote)
}

fn cached_disk_content_digest_with(
    path: &Path,
    stat_key: &DiskContentStatKey,
    bypass_cache: bool,
    is_remote: impl FnOnce(&Path) -> bool,
) -> Option<String> {
    // A bypass lookup never consults the cache, so no earlier entry can answer it.
    if !bypass_cache
        && let Ok(cache) = DISK_EQUALITY_DIGEST_CACHE.lock()
        && let Some((cached_key, digest)) = cache.get(path)
        && cached_key == stat_key
    {
        return digest.clone();
    }

    #[cfg(test)]
    DISK_EQUALITY_READS.with(|reads| reads.set(reads.get() + 1));

    let digest = super::state::read_saved_bytes(path).map(|disk| content_digest(&disk));
    // Checked on the miss path only, so a cache hit never reads the mount
    // table; an entry can only exist for a path that was admitted as local.
    let bypass_cache = bypass_cache || is_remote(path);
    if let Ok(mut cache) = DISK_EQUALITY_DIGEST_CACHE.lock() {
        if bypass_cache {
            // Drop any older entry too, so an uncacheable read never leaves a
            // key that a later same-tick rewrite could match.
            cache.remove(path);
        } else {
            cache.insert(path.to_path_buf(), (stat_key.clone(), digest.clone()));
        }
    }
    digest
}

/// Whether the regular file at the client-named `path` holds exactly `text`.
/// A cheap length check precedes the read. The path may be a device or FIFO
/// (`/dev/zero` reports length 0), so the read goes through the bounded
/// regular-file reader, never an unbounded `fs::read`. Unchanged on-disk
/// content is digested once per `(len, mtime, ctime, ino)` stat key on Unix,
/// except that a file whose mtime or ctime is within
/// [`DISK_EQUALITY_RACY_WINDOW`] of the check is not cached; off Unix every
/// lookup rereads (#12046). A cached entry needs `now - mtime >= window`, and
/// any later rewrite happens at or after `now`, so its floored timestamp
/// differs from the cached one whenever the filesystem's timestamp granularity
/// is no larger than the window (2 s FAT is covered). That relies on the
/// filesystem stamping with a clock that agrees with the local clock, so on
/// Linux a file on a network mount (see [`REMOTE_FILESYSTEM_TYPES`]) is never
/// cached (#12170); other Unix platforms keep that limit. A clock stepping backwards reads as racy, which is safe
/// (#12115).
fn disk_bytes_equal_text(path: &Path, text: &str) -> bool {
    let Ok(text_len) = u64::try_from(text.len()) else {
        return false;
    };
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() != text_len {
        return false;
    }
    let stat_key = disk_content_stat_key(&meta);
    // Off Unix std exposes no inode change time, so (len, mtime, ino) cannot
    // prove the bytes are unchanged and the cache is bypassed there: a stale
    // digest is a correctness bug, a reread is only a cost (#12046).
    let bypass_cache = !cfg!(unix) || disk_mtime_is_racy(&meta);
    let Some(disk_digest) = cached_disk_content_digest(path, &stat_key, bypass_cache) else {
        return false;
    };
    disk_digest == content_digest(text.as_bytes())
}

#[cfg(test)]
mod disk_bytes_equal_text_tests;

/// The staleness reason a surface discloses (#15462): a never-saved document
/// outside the analyzed root can never gain analyzed saved content in this
/// session, so it reads `outside_analyzed_root` instead of the save-then-
/// refresh route. Fails closed to the stored reason without a root.
pub(super) fn disclosed_staleness_reason(
    root: Option<&Path>,
    path: &Path,
    reason: DocumentStalenessReason,
) -> DocumentStalenessReason {
    // Only an absolute (local file) path can be outside the root. A buffer
    // with no admitted file path (an `untitled:` document, for example) keeps
    // the stored reason: saving it into the root can still lift the pause.
    if reason == DocumentStalenessReason::NoAnalyzedSavedContent
        && path.is_absolute()
        && let Some(root) = root
        && !path_is_within_root(root, path)
    {
        return DocumentStalenessReason::OutsideAnalyzedRoot;
    }
    reason
}
