use super::capabilities::WorkspaceRootResolution;
use super::component_outcome::ComponentOutcome;
use super::gap_artifacts::{GapArtifactRejection, ValidatedGapArtifact};
use super::input_identity::LspAnalysisInputIdentity;
use super::uri::{
    RelativeKeyProjector, file_uri_is_lexically_non_rust, file_uri_relative_to_root,
    file_uris_match, path_from_file_uri, paths_equal_or_below_on,
};
use crate::analysis::language_outcome::{LanguageCompletenessView, LanguageDisclosure};
use crate::analysis::{ClassifiedSeam, PreviewLanguageAdvisory};
use crate::analysis_outcome::AnalysisOutcome;
use crate::app::Mode;
use crate::config::LspDiagnosticProfile;
use crate::domain::{Finding, LanguageId};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tower_lsp_server::ls_types::{
    Diagnostic, DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    Position, PositionEncodingKind, TextDocumentContentChangeEvent, Uri, WorkspaceFolder,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum WorkspaceRootState {
    SelectedSingleRoot,
    WorkspaceAmbiguous,
    RootUnavailable,
    RootRemoved,
    RootChanged,
}

impl WorkspaceRootState {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::SelectedSingleRoot => "selected_single_root",
            Self::WorkspaceAmbiguous => "workspace_ambiguous",
            Self::RootUnavailable => "root_unavailable",
            Self::RootRemoved => "root_removed",
            Self::RootChanged => "root_changed",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorkspaceRootAuthority {
    pub(super) state: WorkspaceRootState,
    pub(super) effective_root: Option<PathBuf>,
    pub(super) candidate_roots: Vec<PathBuf>,
    pub(super) detail: Option<String>,
}

impl WorkspaceRootAuthority {
    pub(super) fn selected(root: PathBuf) -> Self {
        Self {
            state: WorkspaceRootState::SelectedSingleRoot,
            effective_root: Some(root),
            candidate_roots: Vec::new(),
            detail: None,
        }
    }

    pub(super) fn unavailable(detail: impl Into<String>) -> Self {
        Self {
            state: WorkspaceRootState::RootUnavailable,
            effective_root: None,
            candidate_roots: Vec::new(),
            detail: Some(detail.into()),
        }
    }

    pub(super) fn ambiguous(candidate_roots: Vec<PathBuf>) -> Self {
        Self {
            state: WorkspaceRootState::WorkspaceAmbiguous,
            effective_root: None,
            candidate_roots,
            detail: Some("select one workspace folder, then restart or refresh the session".into()),
        }
    }

    pub(super) fn changed(previous: Option<PathBuf>, current: Option<PathBuf>) -> Self {
        Self {
            state: WorkspaceRootState::RootChanged,
            effective_root: current,
            candidate_roots: previous.into_iter().collect(),
            detail: Some("workspace root changed; refresh to obtain current evidence".into()),
        }
    }

    pub(super) fn removed(previous: Option<PathBuf>) -> Self {
        Self {
            state: WorkspaceRootState::RootRemoved,
            effective_root: None,
            candidate_roots: previous.into_iter().collect(),
            detail: Some(
                "the selected workspace root was removed; select a root and restart".into(),
            ),
        }
    }

    pub(super) fn from_resolution(resolution: WorkspaceRootResolution) -> Self {
        match resolution {
            WorkspaceRootResolution::Selected(root) => {
                if !root.is_absolute() {
                    Self::unavailable(format!(
                        "workspace root is not absolute: {}",
                        root.display()
                    ))
                } else if !root.is_dir() {
                    Self::unavailable(format!(
                        "workspace root is inaccessible or not a directory: {}",
                        root.display()
                    ))
                } else {
                    Self::selected(root)
                }
            }
            WorkspaceRootResolution::Ambiguous(candidates) => {
                if candidates
                    .iter()
                    .any(|root| !root.is_absolute() || !root.is_dir())
                {
                    Self::unavailable(
                        "one or more workspace folders are inaccessible or not directories",
                    )
                } else {
                    Self::ambiguous(candidates)
                }
            }
            WorkspaceRootResolution::Unavailable(detail) => Self::unavailable(detail),
        }
    }

    pub(super) fn input_identity(&self) -> Option<String> {
        self.effective_root
            .as_ref()
            .map(|root| format!("root:{}", root.display()))
    }

    pub(super) fn allows_analysis(&self) -> bool {
        matches!(self.state, WorkspaceRootState::SelectedSingleRoot)
            && self.effective_root.is_some()
    }
}

/// One canonical workspace-folder entry (#2036, RIPR-SPEC-0139): the
/// client-sent URI spelling beside its normalized lexical path identity.
/// Identity is lexical normalization only — never symlink canonicalization —
/// matching the root-identity invariant in `uri.rs`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorkspaceFolderEntry {
    pub(super) uri: String,
    pub(super) path: PathBuf,
}

/// Why the stored workspace-folder set resolves to its current authority
/// state (#2036, RIPR-SPEC-0139). More than one entry is always ambiguous:
/// the server never falls back to the first folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WorkspaceFolderSelection {
    NoFolders,
    SingleFolder,
    AmbiguousFolders,
}

/// Typed rejection kind for one `workspace/didChangeWorkspaceFolders` event
/// or full-list reconciliation (#2036, RIPR-SPEC-0139). A rejected update
/// leaves the stored set untouched; the handler surfaces a typed bounded
/// status instead of a silent fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WorkspaceFolderEventRejectionKind {
    InvalidFileUri,
    DuplicateAddition,
    UnknownRemoval,
    ContradictoryEvent,
    MembershipCapacityExceeded,
}

impl WorkspaceFolderEventRejectionKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::InvalidFileUri => "invalid_file_uri",
            Self::DuplicateAddition => "duplicate_addition",
            Self::UnknownRemoval => "unknown_removal",
            Self::ContradictoryEvent => "contradictory_event",
            Self::MembershipCapacityExceeded => "membership_capacity_exceeded",
        }
    }
}

fn membership_capacity_rejection() -> WorkspaceFolderEventRejection {
    WorkspaceFolderEventRejection {
        kind: WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded,
        detail: super::workspace_folder_bounds::membership_capacity_detail(),
    }
}

fn check_membership_capacity(
    entries: &[WorkspaceFolderEntry],
) -> Result<(), WorkspaceFolderEventRejection> {
    if super::workspace_folder_bounds::membership_within_capacity(
        entries
            .iter()
            .map(|entry| (entry.uri.as_str(), entry.path.as_path())),
    ) {
        Ok(())
    } else {
        Err(membership_capacity_rejection())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorkspaceFolderEventRejection {
    pub(super) kind: WorkspaceFolderEventRejectionKind,
    pub(super) detail: String,
}

/// Outcome of applying one accepted event delta to the stored set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct WorkspaceFolderEventOutcome {
    /// Sequence identity of the applied event (`last applied event
    /// identity` in the folder-set identity model).
    pub(super) event_id: u64,
    /// Whether the delta changed the stored entries.
    pub(super) changed: bool,
    /// The folder-set epoch after the event, captured under the same lock
    /// so a later reconciliation round-trip binds to this exact set state.
    pub(super) folder_set_epoch: u64,
}

/// The stored workspace-folder-set identity (#2036, RIPR-SPEC-0139):
/// ordered canonical entries (sorted by normalized path, deduplicated), a
/// folder-set epoch bumped on every content change, and the identity of the
/// last applied event. `didChangeWorkspaceFolders` deltas apply to this set;
/// a full client list is a separately versioned confirmation step bound to
/// the folder-set epoch. An equivalent set in a different order is
/// byte-identical and produces no epoch bump and no transition.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct WorkspaceFolderSet {
    entries: Vec<WorkspaceFolderEntry>,
    folder_set_epoch: u64,
    event_sequence: u64,
    last_applied_event: Option<u64>,
}

fn parse_folder_entries(
    folders: &[WorkspaceFolder],
) -> Result<Vec<WorkspaceFolderEntry>, WorkspaceFolderEventRejection> {
    folders
        .iter()
        .map(|folder| {
            let Some(path) = path_from_file_uri(&folder.uri) else {
                return Err(WorkspaceFolderEventRejection {
                    kind: WorkspaceFolderEventRejectionKind::InvalidFileUri,
                    detail: format!(
                        "workspace folder URI is not a valid file URI: {}",
                        folder.uri.as_str()
                    ),
                });
            };
            Ok(WorkspaceFolderEntry {
                uri: folder.uri.as_str().to_string(),
                path,
            })
        })
        .collect()
}

fn canonical_folder_entries(
    folders: &[WorkspaceFolder],
) -> Result<Vec<WorkspaceFolderEntry>, WorkspaceFolderEventRejection> {
    let mut entries: Vec<WorkspaceFolderEntry> = Vec::new();
    for entry in parse_folder_entries(folders)? {
        if entries
            .iter()
            .any(|stored: &WorkspaceFolderEntry| stored.path == entry.path)
        {
            continue;
        }
        entries.push(entry);
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    check_membership_capacity(&entries)?;
    Ok(entries)
}

impl WorkspaceFolderSet {
    /// Build a canonical set from a complete folder list (used at
    /// `initialize`): duplicates collapse and entries sort by normalized
    /// path so an equivalent list in any order yields the same set.
    pub(super) fn from_folder_list(
        folders: &[WorkspaceFolder],
    ) -> Result<Self, WorkspaceFolderEventRejection> {
        Ok(Self {
            entries: canonical_folder_entries(folders)?,
            ..Self::default()
        })
    }

    /// Replace the set from a complete folder list returned by the client
    /// reconciliation query. Returns whether the entries changed. Identity
    /// is the normalized path: an equivalent list (any order, duplicates,
    /// or a byte-different but path-equivalent URI spelling) is a no-op and
    /// the stored URI spelling is kept for display.
    pub(super) fn replace_from_folder_list(
        &mut self,
        folders: &[WorkspaceFolder],
    ) -> Result<bool, WorkspaceFolderEventRejection> {
        let entries = canonical_folder_entries(folders)?;
        if self.same_paths(&entries) {
            return Ok(false);
        }
        self.entries = entries;
        self.folder_set_epoch = self.folder_set_epoch.saturating_add(1);
        Ok(true)
    }

    /// Whether a complete folder list from the client reconciliation query
    /// is consistent with the stored set as a path set (order- and
    /// duplicate-insensitive, path identity only). An unparseable list is
    /// never consistent. Used to consistency-check a reconciliation answer
    /// against an accepted delta: a lagging contradictory answer must be
    /// dropped, never installed over the delta.
    pub(super) fn matches_folder_list_paths(&self, folders: &[WorkspaceFolder]) -> bool {
        let Ok(entries) = canonical_folder_entries(folders) else {
            return false;
        };
        self.same_paths(&entries)
    }

    /// Path-identity comparison against canonical (sorted, deduplicated)
    /// entries. The URI spelling is display-only and never compared.
    fn same_paths(&self, entries: &[WorkspaceFolderEntry]) -> bool {
        self.entries.len() == entries.len()
            && self
                .entries
                .iter()
                .zip(entries.iter())
                .all(|(stored, candidate)| stored.path == candidate.path)
    }

    /// Apply one `didChangeWorkspaceFolders` delta. Every entry is
    /// validated before any mutation, so a rejected event leaves the set
    /// untouched. The event sequence identity is recorded for every
    /// accepted event; the folder-set epoch advances only when the entries
    /// change.
    pub(super) fn apply_event(
        &mut self,
        added: &[WorkspaceFolder],
        removed: &[WorkspaceFolder],
    ) -> Result<WorkspaceFolderEventOutcome, WorkspaceFolderEventRejection> {
        self.event_sequence = self.event_sequence.saturating_add(1);
        let event_id = self.event_sequence;
        let added_entries = parse_folder_entries(added)?;
        let removed_entries = parse_folder_entries(removed)?;
        for (index, entry) in added_entries.iter().enumerate() {
            if added_entries[..index]
                .iter()
                .any(|earlier| earlier.path == entry.path)
            {
                return Err(WorkspaceFolderEventRejection {
                    kind: WorkspaceFolderEventRejectionKind::DuplicateAddition,
                    detail: format!("the same folder is added more than once: {}", entry.uri),
                });
            }
        }
        for entry in &added_entries {
            if removed_entries
                .iter()
                .any(|removed| removed.path == entry.path)
            {
                return Err(WorkspaceFolderEventRejection {
                    kind: WorkspaceFolderEventRejectionKind::ContradictoryEvent,
                    detail: format!(
                        "the same folder appears in both added and removed: {}",
                        entry.uri
                    ),
                });
            }
            if self.entries.iter().any(|stored| stored.path == entry.path) {
                return Err(WorkspaceFolderEventRejection {
                    kind: WorkspaceFolderEventRejectionKind::DuplicateAddition,
                    detail: format!(
                        "added folder is already in the workspace folder set: {}",
                        entry.uri
                    ),
                });
            }
        }
        for (index, entry) in removed_entries.iter().enumerate() {
            let known = self.entries.iter().any(|stored| stored.path == entry.path);
            let removed_twice = removed_entries[..index]
                .iter()
                .any(|earlier| earlier.path == entry.path);
            if !known || removed_twice {
                return Err(WorkspaceFolderEventRejection {
                    kind: WorkspaceFolderEventRejectionKind::UnknownRemoval,
                    detail: format!(
                        "removed folder is not in the workspace folder set: {}",
                        entry.uri
                    ),
                });
            }
        }
        let mut tentative = self.entries.clone();
        tentative.retain(|stored| {
            !removed_entries
                .iter()
                .any(|removed| removed.path == stored.path)
        });
        tentative.extend(added_entries.clone());
        tentative.sort_by(|left, right| left.path.cmp(&right.path));
        check_membership_capacity(&tentative)?;
        self.last_applied_event = Some(event_id);
        let changed = !added_entries.is_empty() || !removed_entries.is_empty();
        if changed {
            self.entries = tentative;
            self.folder_set_epoch = self.folder_set_epoch.saturating_add(1);
        }
        Ok(WorkspaceFolderEventOutcome {
            event_id,
            changed,
            folder_set_epoch: self.folder_set_epoch,
        })
    }

    pub(super) fn entries(&self) -> &[WorkspaceFolderEntry] {
        &self.entries
    }

    pub(super) fn selection(&self) -> WorkspaceFolderSelection {
        match self.entries.len() {
            0 => WorkspaceFolderSelection::NoFolders,
            1 => WorkspaceFolderSelection::SingleFolder,
            _ => WorkspaceFolderSelection::AmbiguousFolders,
        }
    }

    pub(super) fn folder_set_epoch(&self) -> u64 {
        self.folder_set_epoch
    }

    pub(super) fn last_applied_event(&self) -> Option<u64> {
        self.last_applied_event
    }
}

#[derive(Clone, Debug)]
pub(super) struct RefreshMetadata {
    pub(super) generated_at: SystemTime,
    pub(super) duration: Option<Duration>,
    /// Stable identity assigned by the refresh transaction. Unit-test
    /// snapshots may leave this unset until they enter that transaction.
    pub(super) snapshot_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AnalysisAttemptState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Superseded,
    Stopped,
}

impl AnalysisAttemptState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Superseded => "superseded",
            Self::Stopped => "stopped",
        }
    }

    pub(super) fn allows_current_repairs(self) -> bool {
        matches!(self, Self::Succeeded)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AnalysisFailureKind {
    AnalysisError,
    /// The configured or default base ref does not resolve to a commit
    /// (`CheckFailureKind::BaseUnresolvable`). The client branches on this
    /// wire name to offer the `ripr.baseRef` next step (#6740) instead of
    /// matching message wording.
    BaseUnresolvable,
    TaskFailure,
    RootProjection,
    SnapshotCommitFailure,
    ConfigInvalid,
    ConfigPullFailed,
    ConfigPullInvalid,
    SessionStateInconsistent,
    DeadlineExceeded,
}

impl AnalysisFailureKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::AnalysisError => "analysis_error",
            Self::BaseUnresolvable => "base_unresolvable",
            Self::TaskFailure => "task_failure",
            Self::RootProjection => "root_projection",
            Self::SnapshotCommitFailure => "snapshot_commit_failure",
            Self::ConfigInvalid => "config_invalid",
            Self::ConfigPullFailed => "config_pull_failed",
            Self::ConfigPullInvalid => "config_pull_invalid",
            Self::SessionStateInconsistent => "session_state_inconsistent",
            Self::DeadlineExceeded => "deadline_exceeded",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct AnalysisFailure {
    pub(super) kind: AnalysisFailureKind,
    pub(super) message: String,
    /// One bounded step that can work in this repository, from its Git facts
    /// (#21109); `None` when they name none.
    pub(super) next_step: Option<String>,
}

/// Startup-window and lifecycle state of the server-originated
/// `workspace/configuration` pull (#2031, RIPR-SPEC-0136). Disclosed in the
/// analysis status payload so defaults never masquerade as accepted requested
/// settings: until the first pull resolves the state is `pending`, and a
/// failed or malformed pull is a typed state with a recovery route while the
/// last-known-good pulled layer is retained as stale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ConfigPullState {
    /// The negotiated configuration mode is not pull; no pull is attempted.
    NotApplicable,
    /// Pull mode is active but no single workspace root is selected, so the
    /// pull is deferred (analysis is already blocked in that state).
    Deferred,
    /// A pull has been requested and has not resolved yet.
    Pending,
    /// The last pull resolved and its validated settings were applied.
    Applied,
    /// The last pull failed at the transport level (`config_pull_failed`) or
    /// failed validation (`config_pull_invalid`); the retained pulled layer
    /// is last-known-good and stale.
    Failed(AnalysisFailure),
}

/// Single owner of the config-pull session state (#2942): the epoch guarding
/// pull responses, the disclosed pull lifecycle state, the in-flight/queued
/// coalescing flags and the root the retained pulled layer was scoped to.
/// Each field keeps its own lock exactly as `Backend` held them.
pub(super) struct ConfigPullCoordinator {
    epoch: AtomicU64,
    state: Mutex<ConfigPullState>,
    coalescer: Mutex<ConfigPullCoalescer>,
    scope_root: Mutex<Option<PathBuf>>,
    /// Wakes `wait_until_settled` whenever the disclosed state changes.
    state_changed: tokio::sync::Notify,
}

/// Coalesces pull scheduling to one in-flight request plus at most one
/// queued re-pull for the latest epoch.
#[derive(Default)]
struct ConfigPullCoalescer {
    in_flight: bool,
    queued: bool,
}

impl Default for ConfigPullCoordinator {
    fn default() -> Self {
        Self {
            epoch: AtomicU64::new(0),
            state: Mutex::new(ConfigPullState::NotApplicable),
            coalescer: Mutex::new(ConfigPullCoalescer::default()),
            scope_root: Mutex::new(None),
            state_changed: tokio::sync::Notify::new(),
        }
    }
}

impl ConfigPullCoordinator {
    pub(super) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    pub(super) fn bump_epoch(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn state(&self) -> ConfigPullState {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or(ConfigPullState::NotApplicable)
    }

    pub(super) fn set_state(&self, state: ConfigPullState) {
        if let Ok(mut current) = self.state.lock() {
            *current = state;
        }
        self.state_changed.notify_waiters();
    }

    /// Whether the client has announced settings this session has not
    /// resolved yet: the pull in flight is awaiting its answer, or a re-pull
    /// is queued behind it. A `Pending` state with no pull in flight (a pull
    /// dropped by the epoch guard with nothing queued) is not waited on: no
    /// answer is coming for it.
    pub(super) fn unsettled(&self) -> bool {
        let Ok(coalescer) = self.coalescer.lock() else {
            return false;
        };
        coalescer.in_flight
            && (coalescer.queued || matches!(self.state(), ConfigPullState::Pending))
    }

    /// Wait until no announced settings change is unresolved, or `bound`
    /// passes. Returns whether the pull settled.
    pub(super) async fn wait_until_settled(&self, bound: Duration) -> bool {
        tokio::time::timeout(bound, async {
            loop {
                // Register before the check so a state change between the
                // check and the await is not missed.
                let changed = self.state_changed.notified();
                if !self.unsettled() {
                    return;
                }
                changed.await;
            }
        })
        .await
        .is_ok()
    }

    /// Claim the single in-flight slot. `false` means a pull is already in
    /// flight (a re-pull is queued) or the lock is poisoned.
    pub(super) fn begin_or_queue(&self) -> bool {
        let Ok(mut coalescer) = self.coalescer.lock() else {
            return false;
        };
        if coalescer.in_flight {
            coalescer.queued = true;
            return false;
        }
        coalescer.in_flight = true;
        true
    }

    /// Finish one pull cycle. `true` means a queued re-pull must run now;
    /// `false` releases the in-flight slot (also on a poisoned lock).
    pub(super) fn finish_cycle(&self) -> bool {
        let Ok(mut coalescer) = self.coalescer.lock() else {
            return false;
        };
        if coalescer.queued {
            coalescer.queued = false;
            true
        } else {
            coalescer.in_flight = false;
            // Releasing the slot settles the pull whatever state it left
            // behind, so a refresh waiting on it must not sit out the bound.
            self.state_changed.notify_waiters();
            false
        }
    }

    pub(super) fn in_flight(&self) -> bool {
        self.coalescer
            .lock()
            .map(|coalescer| coalescer.in_flight)
            .unwrap_or(false)
    }

    pub(super) fn scope_root(&self) -> Option<PathBuf> {
        self.scope_root.lock().ok().and_then(|root| root.clone())
    }

    pub(super) fn set_scope_root(&self, root: PathBuf) {
        if let Ok(mut scope_root) = self.scope_root.lock() {
            *scope_root = Some(root);
        }
    }
}

impl ConfigPullState {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::NotApplicable => "not_applicable",
            Self::Deferred => "deferred",
            Self::Pending => "pending",
            Self::Applied => "applied",
            Self::Failed(_) => "failed",
        }
    }

    pub(super) fn failure(&self) -> Option<&AnalysisFailure> {
        match self {
            Self::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    /// Recovery route disclosed next to a failed pull, mirroring the
    /// `root_recovery_route` style.
    pub(super) fn recovery_route(&self) -> Option<&'static str> {
        match self {
            Self::Failed(_) => Some("retry_via_did_change_configuration"),
            Self::Deferred => Some("select_single_workspace_root"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct AnalysisHealth {
    pub(super) attempt_id: Option<u64>,
    pub(super) state: AnalysisAttemptState,
    pub(super) reason: Option<String>,
    pub(super) requested_scope: Option<String>,
    pub(super) snapshot_id: Option<String>,
    pub(super) last_success_snapshot_id: Option<String>,
    pub(super) last_success_at: Option<SystemTime>,
    pub(super) snapshot_run_status: Option<String>,
    pub(super) current_input_identity: Option<String>,
    pub(super) last_success_input_identity: Option<String>,
    pub(super) failure: Option<AnalysisFailure>,
    pub(super) pending_attempt_id: Option<u64>,
    pub(super) pending_reason: Option<String>,
    pub(super) pending_scope: Option<String>,
}

impl Default for AnalysisHealth {
    fn default() -> Self {
        Self {
            attempt_id: None,
            state: AnalysisAttemptState::Stopped,
            reason: None,
            requested_scope: None,
            snapshot_id: None,
            last_success_snapshot_id: None,
            last_success_at: None,
            snapshot_run_status: None,
            current_input_identity: None,
            last_success_input_identity: None,
            failure: None,
            pending_attempt_id: None,
            pending_reason: None,
            pending_scope: None,
        }
    }
}

impl AnalysisHealth {
    pub(super) fn run_status(&self) -> &'static str {
        if self.snapshot_id.is_none() {
            return "no_snapshot";
        }
        if !matches!(self.state, AnalysisAttemptState::Succeeded) {
            return "stale";
        }
        match self.snapshot_run_status.as_deref() {
            Some("seams_deferred") => "seams_deferred",
            Some("cache_limited") => "cache_limited",
            Some("limited") => "limited",
            Some("limited_incomplete_input") => "limited_incomplete_input",
            // RIPR-PROP-0019 (#1999): a partial partition is a limited run
            // state, never "full" — falling through here would present a
            // partial denominator as complete (#2142 review).
            Some(crate::analysis::PartialDiffScope::RUN_STATUS) => {
                crate::analysis::PartialDiffScope::RUN_STATUS
            }
            Some("stale") => "stale",
            _ => "full",
        }
    }

    pub(super) fn allows_current_repairs(&self) -> bool {
        self.snapshot_id.is_some()
            && self.state.allows_current_repairs()
            && self.run_status() != "stale"
    }

    pub(super) fn pending(&self) -> bool {
        self.pending_attempt_id.is_some()
    }

    /// Why `allows_current_repairs` is false, as `(refresh_state, recovery)`
    /// (#4427). `in_flight`: a refresh is queued, running, pending or inside
    /// the interactive debounce window (`refresh_debounced`), so a retry
    /// shortly should succeed. `no_snapshot`: nothing has been analyzed yet
    /// (or the input was invalidated) and nothing failed. `terminal`: the
    /// latest attempt failed, was cancelled or was superseded without a
    /// result. `stale_snapshot`: a snapshot is retained but is not current.
    /// Every case still fails closed.
    pub(super) fn repair_block_guidance(
        &self,
        refresh_debounced: bool,
    ) -> (&'static str, &'static str) {
        if refresh_debounced
            || self.pending()
            || matches!(
                self.state,
                AnalysisAttemptState::Queued | AnalysisAttemptState::Running
            )
        {
            return (
                "in_flight",
                "A refresh is in progress; retry the repair packet shortly.",
            );
        }
        if matches!(
            self.state,
            AnalysisAttemptState::Failed
                | AnalysisAttemptState::Cancelled
                | AnalysisAttemptState::Superseded
        ) {
            return (
                "terminal",
                "The latest refresh did not produce a result; check ripr status and run a refresh to recover.",
            );
        }
        if self.snapshot_id.is_none() {
            return (
                "no_snapshot",
                "No analysis snapshot exists yet; open or save a Rust file or run a refresh, then retry the repair packet.",
            );
        }
        (
            "stale_snapshot",
            "The retained snapshot is not current; run a refresh, then retry the repair packet.",
        )
    }
}

impl RefreshMetadata {
    pub(super) fn generated_now() -> Self {
        Self {
            generated_at: SystemTime::now(),
            duration: None,
            snapshot_id: None,
        }
    }

    pub(super) fn record_duration(&mut self, duration: Duration) {
        self.duration = Some(duration);
    }

    pub(super) fn age(&self) -> Option<Duration> {
        SystemTime::now().duration_since(self.generated_at).ok()
    }
}

impl Default for RefreshMetadata {
    fn default() -> Self {
        Self::generated_now()
    }
}

/// Harness registry facts carried on one analysis snapshot (#3605).
#[derive(Clone, Debug)]
pub(super) enum HarnessFactsOnSnapshot {
    /// The repository has no `[analysis.test_harnesses]` registrations.
    NotRegistered,
    /// Registrations exist but this run established no facts (Rust
    /// disabled, or a partial-scope run that indexed none of the
    /// registered targets). Availability is unknown, not absent.
    Unknown,
    /// A limited run (git timeout, oversized diff) did not compute harness
    /// facts; the registration state is unknown for this snapshot.
    UnavailableLimitedRun,
    /// The registered facts established by this run's index.
    Complete(Vec<crate::analysis::harness_projection::TestHarnessProjection>),
}

#[derive(Clone, Debug)]
pub(super) struct DiagnosticUriIndex {
    root: PathBuf,
    uris: Vec<Uri>,
    by_relative: BTreeMap<PathBuf, Option<usize>>,
}

impl DiagnosticUriIndex {
    fn matches(&self, root: &Path, diagnostics: &BTreeMap<Uri, Vec<Diagnostic>>) -> bool {
        self.root == root && self.uris.iter().eq(diagnostics.keys())
    }
}

/// Immutable diagnostic payload for one refresh generation (#4998).
///
/// Clone copies the `Arc`, not the map or the diagnostic values. Construction
/// and identity binding may copy-on-write through [`Self::to_mut`]; after a
/// generation is shared, quarantine and last-known-good mutation go through
/// [`CommittedDiagnostics`]'s sparse overlay instead of cloning the map.
///
/// Retained generations:
/// 1. **steady state:** one current generation, shared by the committed
///    snapshot and the committed view;
/// 2. **refresh in flight:** that previous generation plus the candidate next;
/// 3. **successful commit:** next becomes current; previous is released when
///    no in-flight delivery still holds it;
/// 4. **failure / cancellation / supersession:** the candidate is dropped and
///    previous remains authoritative;
/// 5. **shutdown / workspace reset:** [`CommittedDiagnostics::clear`] releases
///    the retained generation.
#[derive(Clone, Debug)]
pub(super) struct DiagnosticsGeneration {
    by_uri: Arc<BTreeMap<Uri, Vec<Diagnostic>>>,
    #[cfg(test)]
    id: u64,
}

#[cfg(test)]
thread_local! {
    static DIAGNOSTIC_MAP_CONSTRUCTIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static DIAGNOSTIC_MAP_DEEP_CLONES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
static NEXT_DIAGNOSTIC_GENERATION_ID: AtomicU64 = AtomicU64::new(1);

impl DiagnosticsGeneration {
    pub(super) fn empty() -> Self {
        Self::from_map(BTreeMap::new())
    }

    pub(super) fn from_map(by_uri: BTreeMap<Uri, Vec<Diagnostic>>) -> Self {
        #[cfg(test)]
        DIAGNOSTIC_MAP_CONSTRUCTIONS.with(|count| count.set(count.get().saturating_add(1)));
        Self {
            by_uri: Arc::new(by_uri),
            #[cfg(test)]
            id: NEXT_DIAGNOSTIC_GENERATION_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(super) fn as_map(&self) -> &BTreeMap<Uri, Vec<Diagnostic>> {
        self.by_uri.as_ref()
    }

    #[cfg(test)]
    pub(super) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.by_uri, &other.by_uri)
    }

    /// Construction-time mutation. Copy-on-write clones the map only when
    /// another handle already shares this generation.
    pub(super) fn to_mut(&mut self) -> &mut BTreeMap<Uri, Vec<Diagnostic>> {
        let shared = Arc::strong_count(&self.by_uri) > 1;
        let map = Arc::make_mut(&mut self.by_uri);
        if shared {
            #[cfg(test)]
            {
                DIAGNOSTIC_MAP_DEEP_CLONES.with(|count| count.set(count.get().saturating_add(1)));
                self.id = NEXT_DIAGNOSTIC_GENERATION_ID.fetch_add(1, Ordering::Relaxed);
            }
        }
        map
    }

    #[cfg(test)]
    pub(super) fn generation_id(&self) -> u64 {
        self.id
    }

    #[cfg(test)]
    pub(super) fn map_construction_count() -> u64 {
        DIAGNOSTIC_MAP_CONSTRUCTIONS.with(std::cell::Cell::get)
    }

    #[cfg(test)]
    pub(super) fn deep_clone_count() -> u64 {
        DIAGNOSTIC_MAP_DEEP_CLONES.with(std::cell::Cell::get)
    }

    /// Discriminating negative: an owned map clone is a full-map construction
    /// the refresh path must not take.
    #[cfg(test)]
    pub(super) fn deep_clone_map(&self) -> BTreeMap<Uri, Vec<Diagnostic>> {
        DIAGNOSTIC_MAP_DEEP_CLONES.with(|count| count.set(count.get().saturating_add(1)));
        (*self.by_uri).clone()
    }
}

impl Default for DiagnosticsGeneration {
    fn default() -> Self {
        Self::empty()
    }
}

impl From<BTreeMap<Uri, Vec<Diagnostic>>> for DiagnosticsGeneration {
    fn from(by_uri: BTreeMap<Uri, Vec<Diagnostic>>) -> Self {
        Self::from_map(by_uri)
    }
}

impl Deref for DiagnosticsGeneration {
    type Target = BTreeMap<Uri, Vec<Diagnostic>>;

    fn deref(&self) -> &Self::Target {
        self.as_map()
    }
}

impl DerefMut for DiagnosticsGeneration {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.to_mut()
    }
}

impl<'a> IntoIterator for &'a DiagnosticsGeneration {
    type Item = (&'a Uri, &'a Vec<Diagnostic>);
    type IntoIter = std::collections::btree_map::Iter<'a, Uri, Vec<Diagnostic>>;

    fn into_iter(self) -> Self::IntoIter {
        self.as_map().iter()
    }
}

impl PartialEq for DiagnosticsGeneration {
    fn eq(&self, other: &Self) -> bool {
        self.as_map() == other.as_map()
    }
}

impl Eq for DiagnosticsGeneration {}

impl PartialEq<BTreeMap<Uri, Vec<Diagnostic>>> for DiagnosticsGeneration {
    fn eq(&self, other: &BTreeMap<Uri, Vec<Diagnostic>>) -> bool {
        self.as_map() == other
    }
}

impl serde::Serialize for DiagnosticsGeneration {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.by_uri.serialize(serializer)
    }
}

/// Committed diagnostic baseline: one shared generation plus a sparse overlay
/// for quarantine/suppression (#4998). Overlay entries replace the generation
/// for that URI (empty list = cleared baseline) without cloning the map.
#[derive(Clone, Debug, Default)]
pub(super) struct CommittedDiagnostics {
    generation: DiagnosticsGeneration,
    overlay: BTreeMap<Uri, Arc<[Diagnostic]>>,
}

impl CommittedDiagnostics {
    #[cfg(test)]
    pub(super) fn from_generation(generation: DiagnosticsGeneration) -> Self {
        Self {
            generation,
            overlay: BTreeMap::new(),
        }
    }

    pub(super) fn from_generation_with_cleared(
        generation: DiagnosticsGeneration,
        cleared: impl IntoIterator<Item = Uri>,
    ) -> Self {
        let overlay = cleared
            .into_iter()
            .map(|uri| (uri, Arc::<[Diagnostic]>::from(Vec::new())))
            .collect();
        Self {
            generation,
            overlay,
        }
    }

    #[cfg(test)]
    pub(super) fn generation(&self) -> &DiagnosticsGeneration {
        &self.generation
    }

    pub(super) fn get(&self, uri: &Uri) -> Option<&[Diagnostic]> {
        if let Some(overlaid) = self.overlay.get(uri) {
            Some(overlaid.as_ref())
        } else {
            self.generation.get(uri).map(Vec::as_slice)
        }
    }

    pub(super) fn insert(&mut self, uri: Uri, diagnostics: Vec<Diagnostic>) {
        self.overlay.insert(uri, Arc::from(diagnostics));
    }

    pub(super) fn uris(&self) -> BTreeSet<Uri> {
        let mut uris = self.generation.keys().cloned().collect::<BTreeSet<_>>();
        uris.extend(self.overlay.keys().cloned());
        uris
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(super) fn overlay_uris(&self) -> Vec<Uri> {
        self.overlay.keys().cloned().collect()
    }

    #[cfg(test)]
    pub(super) fn overlay_contains_empty(&self, uri: &Uri) -> bool {
        self.overlay
            .get(uri)
            .is_some_and(|diagnostics| diagnostics.is_empty())
    }
}

#[derive(Clone, Debug)]
pub(super) struct AnalysisSnapshot {
    pub(super) root: PathBuf,
    /// Private per-path raw input commitments, never a complete dependency ID.
    pub(super) rust_consumed_sources: crate::analysis::consumed_source::ConsumedRustSources,
    /// The exact input identity that produced this completed snapshot. This
    /// is producer-owned provenance, not a renderer-derived summary.
    pub(super) input_identity: Option<LspAnalysisInputIdentity>,
    /// The commit `HEAD` named when the analysis run that produced this
    /// snapshot started (#4668, RIPR-SPEC-0198). `None` when it could not be
    /// resolved, and on limited snapshots that carry no evidence. Consumers
    /// that name a head beside this evidence must match it, never adopt a
    /// newer live head.
    pub(super) analyzed_head: Option<String>,
    pub(super) base: Option<String>,
    pub(super) mode: Mode,
    pub(super) refresh: RefreshMetadata,
    pub(super) findings: Vec<Finding>,
    /// Producer-owned diff completeness and limitation facts. LSP status and
    /// diagnostic projections must retain this typed outcome instead of
    /// inferring completeness from an empty finding set.
    pub(super) analysis_outcome: Option<AnalysisOutcome>,
    /// Profile used to derive the published finding diagnostics. Keeping this
    /// on the snapshot lets consistency validate the same bounded projection
    /// that the refresh actually published.
    pub(super) diagnostic_profile: LspDiagnosticProfile,
    /// Classified seam evidence. Empty when `seamDiagnostics` is off
    /// (the default), or when the seam inventory was deferred on an
    /// interactive open/save refresh (see RIPR-SPEC-0105). Use
    /// `seams_deferred` to distinguish "deferred" from "disabled".
    pub(super) classified_seams: Vec<ClassifiedSeam>,
    /// The complete raw seam candidate list for the repair-card sibling join
    /// (#7179), independent of the `classified_seams` diagnostic projection:
    /// the projection drops non-surfaced grip classes, and a hidden nested
    /// inner seam must still out-rank an enclosing surfaced outer seam, so
    /// matching against the projection alone can credit an outer seam with an
    /// inner seam's finding. `Some` only when the seam inventory actually ran
    /// AND was not truncated by the repo seam limit — a truncated inventory
    /// can omit a nested sibling entirely. `None` (deferred, disabled, or
    /// truncated) fails the card projection closed instead of binding against
    /// an incomplete candidate set.
    pub(super) repair_card_candidate_seams: Option<Vec<ClassifiedSeam>>,
    pub(super) gap_artifacts: Vec<ValidatedGapArtifact>,
    pub(super) gap_artifact_rejections: Vec<GapArtifactRejection>,
    /// Harness registry facts (#3532, #3605): what each exact
    /// `[analysis.test_harnesses]` registration established for this run.
    /// `NotRegistered` keeps repositories without registrations
    /// byte-identical; `UnavailableLimitedRun` preserves the
    /// absent-versus-limited distinction instead of collapsing both into an
    /// empty list; `Complete` carries the registered facts the editor
    /// surface reads. Never a claim that harness subjects were executed.
    pub(super) harness_facts: HarnessFactsOnSnapshot,
    pub(super) diagnostics_by_uri: DiagnosticsGeneration,
    /// Admitted root-relative keys prepared once for this immutable snapshot.
    /// `None` is unprepared; duplicate stored keys retain `None` values so an
    /// alias lookup refuses ambiguity instead of choosing an arbitrary URI.
    pub(super) diagnostic_uri_index: Option<DiagnosticUriIndex>,
    /// The one immutable delivery selection shared by push publication and
    /// both pull handlers (#1973). Computed once at refresh-transaction
    /// prepare time (before any publication) and retained with the committed
    /// snapshot. `None` only for snapshots constructed outside the refresh
    /// transaction (unit-test fixtures); `commit_refresh_snapshot` fills it
    /// before the snapshot becomes the committed authority, so pull handlers
    /// always read a stored selection rather than re-evaluating the budget.
    pub(super) delivery_selection:
        Option<std::sync::Arc<super::diagnostic_budget::DiagnosticDeliverySelection>>,
    /// True when the seam inventory pass was intentionally skipped on an
    /// interactive open/save refresh to avoid the 336s cold-start cost.
    /// The snapshot carries complete diff-scoped findings but no seam
    /// evidence. `run_status` will be `"seams_deferred"` in this case.
    /// Invoking `ripr.refreshDiagnostics` produces a new snapshot with
    /// `seams_deferred = false` and the full seam inventory.
    pub(super) seams_deferred: bool,
    /// Whether a full refresh under this snapshot's configuration builds the
    /// spot inventory (full diagnostic profile, spot diagnostics enabled,
    /// Rust enabled; #13636). A deferred snapshot only promises that
    /// "ripr: Refresh Full Analysis" brings repair spots back when this is
    /// true; otherwise the refresh would leave them out as well.
    pub(super) seam_inventory_on_full_refresh: bool,
    /// Partial diff-scope run state (RIPR-PROP-0019, #1999). `Some` only when
    /// the diff exceeded the partial-selection budget and the run analyzed a
    /// deterministic bounded partition (`limited_partial_scope`). The run
    /// status surfaces in workspace status and downgrades/suppresses
    /// diagnostics like the other limited-family states; the result is never
    /// a gate, baseline, badge, or RIPR Zero input.
    pub(super) partial_scope: Option<crate::analysis::PartialDiffScope>,
    /// Typed bounded per-component outcomes for this snapshot (#1997,
    /// RIPR-SPEC-0141): the single typed authority for optional-component
    /// degradation (seam inventory, gap ledger, causal projection, cache).
    /// The shared run status, `ripr/analysisStatus`, workspace status,
    /// progress ends, and the deduplicated `window/logMessage` degradation
    /// warning all derive from these records — no degradation is reported
    /// only through process stderr.
    pub(super) component_outcomes: Vec<ComponentOutcome>,
    /// Count of diff-analysis findings the projection dropped because their
    /// anchor is a Rust path outside the production scope (the producer-owned
    /// source-role model: `tests/`, cargo-discoverable `benches/` and
    /// `examples/` shapes, `tests.rs`, and other evidence-role paths).
    /// The LSP scope must match the CLI review surface, which scopes to
    /// changed production files; an editor that pins line-local gap
    /// diagnostics in a test-only file inverts that signal. The findings are
    /// removed before snapshot construction so diagnostics, hover, actions,
    /// and status counts agree; this count is the disclosure that the
    /// suppression happened — it is never silent.
    pub(super) out_of_scope_test_file_findings: usize,
    /// Count of findings the projection dropped because their changed owner
    /// opted out with `#[mutants::skip]` (#14136). The ids come from
    /// `CheckOutput::withheld_finding_ids`, the one set the CLI renderers
    /// filter on, and are removed before snapshot construction so
    /// diagnostics, hover, code actions and lenses agree with `ripr check`.
    /// Recomputed on every refresh, so removing the attribute brings the
    /// findings back. This count is the disclosure; it is never silent.
    pub(super) owner_opt_out_findings: usize,
    /// #7205: changed files whose language adapter was not enabled or
    /// available. The per-document workspace-status row uses this so those
    /// opened documents cannot read as `clean`/`served` while the same
    /// payload's `language_adapter_unavailable` limitation names them.
    /// Distinct from [`Self::partial_scope`] / #5998: disabled-language
    /// files are skipped before the selector can record a budget stop.
    pub(super) unavailable_adapter: UnavailableAdapterCoverage,
    /// Untracked routed files the saved-worktree diff cannot contain,
    /// root-relative (#20388). The refresh reads them only for an empty
    /// analysis scope, so the list is empty on every snapshot that analyzed
    /// something; empty never means "no untracked file exists".
    pub(super) untracked_routed_paths: Vec<String>,
    /// The documents open in the editor that Git reports as untracked,
    /// root-relative and `/`-separated (#20388). Read for open documents
    /// only, so a scope with changed lines can name them without listing the
    /// whole tree. A path absent here is tracked, ignored, not open or not
    /// read; absence never claims a file is tracked.
    pub(super) open_untracked_paths: BTreeSet<String>,
    /// Mixed-language completeness view of the run's sealed aggregate
    /// (#6475). The per-language disposition (a language the run did not
    /// select) is read from here, not re-derived from limitation text.
    /// `None` when the producer returned no view (no analysis ran).
    pub(super) language_view: Option<LanguageCompletenessView>,
    /// Numeric editor-row origins captured by the same Rust analysis pass that
    /// produced `findings` (#10609). Code-lens placement, the lens-view
    /// identity and unpublished line-hover lookup select their row from this
    /// map, never from a later disk read or from diagnostic visibility. A
    /// finding without a record (non-Rust, or a producer without origins)
    /// takes the conservative analyzer-row fallback.
    pub(super) rust_diagnostic_origins: crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    /// The finding `ripr check` would lead with (#21212), chosen once per
    /// snapshot; the status names its place so a developer knows which change
    /// to look at first.
    pub(super) start_here: Option<super::start_here::StartHere>,
}

/// Changed-file coverage for languages the run did not analyze because the
/// adapter was not enabled or not compiled in (#7205).
///
/// `named_paths` are the exact repo-relative paths the producer listed
/// (preview-advisory `sample_paths`). `incomplete_languages` is set when
/// that listing is shorter than `file_count`, so the projection fail-closes
/// for every opened document routed to those languages rather than leaving
/// unnamed changed files as `clean`/`served`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct UnavailableAdapterCoverage {
    pub(super) named_paths: Vec<String>,
    pub(super) incomplete_languages: Vec<String>,
    /// Typed per-language rows (#8585): the wire language name and how many
    /// changed files were skipped, in producer order. The status payload and
    /// the generic-client notice read this instead of parsing the
    /// limitation's detail text.
    pub(super) languages: Vec<UnavailableLanguage>,
    /// Nested Python package roots from a not-enabled Python advisory (#13761).
    pub(super) nested_python_packages: Vec<String>,
    /// Every changed path of that advisory, for package selection.
    pub(super) nested_python_changed_paths: Vec<String>,
}

/// One language whose changed files were skipped because its adapter was
/// not enabled or not compiled in (#8585).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UnavailableLanguage {
    pub(super) language: String,
    pub(super) file_count: usize,
}

impl UnavailableAdapterCoverage {
    /// Project the disabled preview advisories the pipeline already produced.
    /// Enabled advisories are analyzed preview runs, not this gap.
    pub(super) fn from_preview_advisories(advisories: &[PreviewLanguageAdvisory]) -> Self {
        let mut named_paths = Vec::new();
        let mut incomplete_languages = Vec::new();
        let mut languages = Vec::new();
        let mut nested_python_packages = Vec::new();
        let mut nested_python_changed_paths = Vec::new();
        for advisory in advisories {
            if advisory.enabled {
                continue;
            }
            languages.push(UnavailableLanguage {
                language: advisory.language.clone(),
                file_count: advisory.file_count,
            });
            if advisory.language == "python" && nested_python_packages.is_empty() {
                nested_python_packages = advisory.nested_packages.clone();
                nested_python_changed_paths = advisory.nested_python_disclosure_paths().to_vec();
            }
            named_paths.extend(advisory.sample_paths.iter().cloned());
            if advisory.sample_paths.len() < advisory.file_count {
                incomplete_languages.push(advisory.language.clone());
            }
        }
        Self {
            named_paths,
            incomplete_languages,
            languages,
            nested_python_packages,
            nested_python_changed_paths,
        }
    }

    pub(super) fn nested_python_disclosure(
        &self,
        root: &std::path::Path,
    ) -> Option<crate::output::nested_python_preview::NestedPythonDisclosure> {
        if self.nested_python_packages.is_empty() {
            return None;
        }
        let file_count = self
            .languages
            .iter()
            .find(|language| language.language == "python")
            .map(|language| language.file_count)
            .unwrap_or(self.nested_python_changed_paths.len());
        Some(crate::output::nested_python_preview::disclosure_from_parts(
            root,
            &self.nested_python_packages,
            &self.nested_python_changed_paths,
            file_count,
        ))
    }

    /// The routed language of an opened changed document that this coverage
    /// plus a matching `language_adapter_unavailable` limitation bind to.
    /// `None` unless both the limitation and the changed-file membership
    /// hold, so a dangling path list cannot invent `not_analyzed`.
    pub(super) fn not_enabled_language(
        &self,
        relative: &Path,
        view: Option<&LanguageCompletenessView>,
    ) -> Option<LanguageId> {
        let language = route_unavailable_adapter_document(relative)?;
        if !view_not_selected(view, language) {
            return None;
        }
        let normalized = normalize_unavailable_adapter_path(relative);
        // Preview advisories store `sample_paths` as lossy `/`-separated
        // producer text (`to_string_lossy`), so a literal `%` stays `%`.
        // Document relatives go through `stable_path_text`, which reserves
        // `%XX` and therefore encodes that `%` as `%25`. Encode both sides
        // with the same helper so a complete listing still names the file.
        let named = self.named_paths.iter().any(|path| {
            unavailable_adapter_paths_eq(
                &normalize_unavailable_adapter_path(Path::new(path)),
                &normalized,
            )
        });
        let incomplete = self
            .incomplete_languages
            .iter()
            .any(|name| name == language.as_str());
        (named || incomplete).then_some(language)
    }
}

/// Whether the run's aggregate records `language` as not selected (adapter
/// disabled or not compiled in). The aggregate owns this disposition; the
/// `language_adapter_unavailable` limitation is its typed public echo.
fn view_not_selected(view: Option<&LanguageCompletenessView>, language: LanguageId) -> bool {
    // The shared router sends JavaScript documents to the TypeScript adapter
    // family, while the aggregate keeps `javascript` as its own label.
    view.is_some_and(|view| {
        view.rows.iter().any(|row| {
            row.disclosure == LanguageDisclosure::AdvisoryOnly
                && match language {
                    LanguageId::TypeScript | LanguageId::JavaScript => {
                        matches!(row.label.as_str(), "typescript" | "javascript")
                    }
                    other => row.label == other.as_str(),
                }
        })
    })
}

fn normalize_unavailable_adapter_path(path: &Path) -> String {
    // `\` is a separator only on Windows; a Unix `a\b.rs` must not alias `a/b.rs`.
    let text = crate::analysis::stable_path_text(path);
    let text = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    };
    text.trim_start_matches("./").to_string()
}

/// Named-path membership for #7205. Windows and macOS file identity is
/// case-insensitive at the URI layer (`file_uris_match`, root
/// containment); Git/producer samples keep the on-disk casing while the
/// editor URI may differ. Linux stays case-sensitive.
fn unavailable_adapter_paths_eq(left: &str, right: &str) -> bool {
    unavailable_adapter_paths_eq_impl(
        left,
        right,
        crate::output::path::host_paths_case_insensitive(),
    )
}

fn unavailable_adapter_paths_eq_impl(left: &str, right: &str, ignore_ascii_case: bool) -> bool {
    use crate::output::path::path_identity_key_on;
    path_identity_key_on(Path::new(left), false, ignore_ascii_case)
        == path_identity_key_on(Path::new(right), false, ignore_ascii_case)
}

/// `analysis::route` matches extensions exactly (`py`, not `PY`). Windows
/// URI identity still admits `ZPY/Pricing.PY` for Git's `zpy/pricing.py`,
/// so named-path equality would otherwise never run. Fold only here; do
/// not change the shared router.
fn route_unavailable_adapter_document(relative: &Path) -> Option<LanguageId> {
    route_unavailable_adapter_document_impl(
        relative,
        crate::output::path::host_paths_case_insensitive(),
    )
}

fn route_unavailable_adapter_document_impl(
    relative: &Path,
    ignore_ascii_case: bool,
) -> Option<LanguageId> {
    if let Some(language) = crate::analysis::route(relative) {
        return Some(language);
    }
    if !ignore_ascii_case {
        return None;
    }
    let ext = relative.extension()?.to_str()?;
    let folded = ext.to_ascii_lowercase();
    if folded == ext {
        return None;
    }
    crate::analysis::route(&relative.with_extension(folded))
}

impl AnalysisSnapshot {
    pub(super) fn input_identity_id(&self) -> Option<String> {
        self.input_identity
            .as_ref()
            .map(LspAnalysisInputIdentity::stable_id)
    }

    pub(super) fn evidence_identity(&self) -> serde_json::Value {
        serde_json::json!({
            "snapshot_id": self.refresh.snapshot_id,
        })
    }

    pub(super) fn evidence_identities_match(
        left: Option<&serde_json::Value>,
        right: Option<&serde_json::Value>,
    ) -> bool {
        left.filter(|value| !value.is_null()) == right.filter(|value| !value.is_null())
    }

    pub(super) fn is_consistent(&self) -> bool {
        let diagnostic_count = self
            .diagnostics_by_uri
            .values()
            .map(Vec::len)
            .sum::<usize>();
        let surfacable_seams = self
            .classified_seams
            .iter()
            .filter(|entry| {
                super::diagnostics::diagnostic_severity_for_grip_class(entry.class).is_some()
            })
            .count();
        let gap_diagnostics = self
            .diagnostics_by_uri
            .values()
            .flatten()
            .filter(|diagnostic| diagnostic_has_string_data(diagnostic, "gap_id"))
            .count();
        // Limited-run scope-guard disclosures (#2299, #4325): the oversized
        // diff warning is a governed, code-marked publication that is not a
        // finding, seam, or gap-record projection. Accounting it here keeps
        // the reject-unknown-extras property for every other plain diagnostic.
        let scope_guard_disclosures = self
            .diagnostics_by_uri
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic_has_code(
                    diagnostic,
                    super::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE,
                )
            })
            .count();
        // Not-analyzed markers (#10715) are governed, code-marked disclosures
        // for a changed file whose language adapter is not enabled; they are
        // not findings, seams, or gap records.
        let language_not_analyzed_disclosures = self
            .diagnostics_by_uri
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic_has_code(
                    diagnostic,
                    super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE,
                )
            })
            .count();
        // Preview-withheld markers (#11296) are governed, code-marked
        // disclosures for a file whose preview findings the actionable
        // profile withheld; they are not findings, seams, or gap records.
        let preview_withheld_disclosures = self
            .diagnostics_by_uri
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic_has_code(
                    diagnostic,
                    super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE,
                )
            })
            .count();
        let published_finding_count = super::diagnostics::canonical_finding_groups(&self.findings)
            .into_iter()
            .filter(|(primary, _)| {
                super::diagnostics::finding_is_visible_in_profile(self.diagnostic_profile, primary)
                    && !super::diagnostics::file_has_parse_failure(
                        &self.root,
                        &primary.probe.location.file,
                        self.analysis_outcome.as_ref(),
                    )
            })
            .count();
        !self.root.as_os_str().is_empty()
            && self
                .base
                .as_ref()
                .is_none_or(|base| !base.trim().is_empty())
            && !self.mode.as_str().is_empty()
            && published_finding_count
                + surfacable_seams
                + gap_diagnostics
                + scope_guard_disclosures
                + language_not_analyzed_disclosures
                + preview_withheld_disclosures
                == diagnostic_count
            && self
                .gap_artifacts
                .iter()
                .all(ValidatedGapArtifact::is_safe_projection_input)
    }

    pub(super) fn diagnostics_for_uri(&self, uri: &Uri) -> Option<&[Diagnostic]> {
        self.diagnostics_entry_for_uri(uri)
            .map(|(_, diagnostics)| diagnostics)
    }

    /// Build the immutable alias lookup from the same admitted projection used
    /// by indexing and currentness. Call before publication, after the final
    /// diagnostic keys are known; fixtures that mutate keys must rebuild it.
    pub(super) fn prepare_diagnostic_uri_index(&mut self) {
        let uris = self.diagnostics_by_uri.keys().cloned().collect::<Vec<_>>();
        let mut by_relative = BTreeMap::new();
        let root = self.root.clone();
        let mut projector = super::uri::RelativeKeyProjector::new(&root);
        for (position, uri) in uris.iter().enumerate() {
            if let Some(relative) = projector.relative(uri) {
                by_relative
                    .entry(relative)
                    .and_modify(|stored| *stored = None)
                    .or_insert(Some(position));
            }
        }
        self.diagnostic_uri_index = Some(DiagnosticUriIndex {
            root: self.root.clone(),
            uris,
            by_relative,
        });
    }

    pub(super) fn diagnostic_uri_index_is_current(&self) -> bool {
        self.diagnostic_uri_index
            .as_ref()
            .is_some_and(|index| index.matches(&self.root, &self.diagnostics_by_uri))
    }

    /// The stored document key and complete diagnostics for one URI. The
    /// stored key is the document identity the delivery selection was
    /// computed against, so transports must look the selection up by this
    /// key rather than the request URI's spelling.
    pub(super) fn diagnostics_entry_for_uri(&self, uri: &Uri) -> Option<(&Uri, &[Diagnostic])> {
        self.diagnostics_by_uri
            .get_key_value(uri)
            .map(|(stored_uri, diagnostics)| (stored_uri, diagnostics.as_slice()))
            .or_else(|| {
                self.diagnostics_by_uri
                    .iter()
                    .find(|(stored_uri, _)| file_uris_match(stored_uri, uri))
                    .map(|(stored_uri, diagnostics)| (stored_uri, diagnostics.as_slice()))
            })
            .or_else(|| {
                // Stored keys are admitted once at preparation/commit, rather
                // than canonicalizing every diagnostic path on each miss.
                let index = self.diagnostic_uri_index.as_ref()?;
                if index.by_relative.is_empty()
                    || !index.matches(&self.root, &self.diagnostics_by_uri)
                {
                    return None;
                }
                let relative = file_uri_relative_to_root(&self.root, uri)?;
                let stored_position = index.by_relative.get(&relative)?.as_ref()?;
                let stored_uri = index.uris.get(*stored_position)?;
                self.diagnostics_by_uri
                    .get_key_value(stored_uri)
                    .map(|(stored_uri, diagnostics)| (stored_uri, diagnostics.as_slice()))
            })
    }

    /// The diagnostics one URI serves under the stored delivery selection
    /// (#1973). A committed snapshot always carries a selection, so this is
    /// the canonical membership push and pull agree on. Transports append the
    /// shared delivery limitation separately; it is not canonical evidence.
    /// A snapshot without
    /// a committed selection (unit-test fixture) serves its complete
    /// diagnostics, matching the pre-selection-authority behavior.
    pub(super) fn served_diagnostics_for_uri(&self, uri: &Uri) -> Vec<Diagnostic> {
        let Some((stored_uri, diagnostics)) = self.diagnostics_entry_for_uri(uri) else {
            return Vec::new();
        };
        match &self.delivery_selection {
            Some(selection) => selection.diagnostics_for_document(stored_uri.as_str(), diagnostics),
            None => diagnostics.to_vec(),
        }
    }

    pub(super) fn diagnostic_count(&self) -> usize {
        self.diagnostics_by_uri
            .values()
            .map(Vec::len)
            .sum::<usize>()
    }

    pub(super) fn diagnostic_uri_count(&self) -> usize {
        self.diagnostics_by_uri.len()
    }

    pub(super) fn finding_count(&self) -> usize {
        self.findings.len()
    }

    pub(super) fn canonical_finding_count(&self) -> usize {
        super::diagnostics::canonical_finding_groups(&self.findings).len()
    }

    /// Count published diagnostics that carry a bounded next action: a
    /// canonical gap diagnostic, or an ordinary finding diagnostic whose
    /// finding passes the actionable-profile authority
    /// (`finding_is_visible_in_profile`). Rust producers do not set
    /// `canonical_gap`, so counting only `canonical_gap_id` reported zero
    /// actionable items while a fix-site-ready diagnostic was live.
    pub(super) fn actionable_diagnostic_count(&self) -> usize {
        self.diagnostics_by_uri
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic_has_string_data(diagnostic, "canonical_gap_id")
                    || self
                        .finding_for_diagnostic(diagnostic)
                        .is_some_and(|finding| {
                            super::diagnostics::finding_is_visible_in_profile(
                                LspDiagnosticProfile::Actionable,
                                finding,
                            )
                        })
            })
            .count()
    }

    pub(super) fn seam_diagnostic_count(&self) -> usize {
        self.classified_seams.len()
    }

    pub(super) fn finding_by_id(&self, finding_id: &str) -> Option<&Finding> {
        self.findings
            .iter()
            .find(|finding| finding.id == finding_id)
    }

    /// The finding whose published canonical gap id is `gap_id`: the id a
    /// finding diagnostic carries as `data.diagnostic_id` and
    /// `data.canonical_gap_id` (#16984). Only an unambiguous match resolves;
    /// two findings sharing the id resolve to neither, so the caller must
    /// name one by `finding_id`.
    pub(super) fn finding_by_canonical_gap_id(&self, gap_id: &str) -> Option<&Finding> {
        let mut matches = self.findings.iter().filter(|finding| {
            finding
                .canonical_gap
                .as_ref()
                .is_some_and(|gap| gap.id == gap_id)
        });
        let finding = matches.next()?;
        matches.next().is_none().then_some(finding)
    }

    pub(super) fn finding_for_diagnostic(&self, diagnostic: &Diagnostic) -> Option<&Finding> {
        let finding_id = diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("finding_id"))
            .and_then(|value| value.as_str())?;
        self.finding_by_id(finding_id)
    }

    /// Look up the classified seam matching a diagnostic's
    /// `data.seam_id` field, if present. Mirrors
    /// `finding_for_diagnostic` for the seam evidence diagnostics
    /// introduced by `lsp/repo-seam-diagnostics-v1`. Returns `None`
    /// when the diagnostic carries a `finding_id` instead, or when
    /// the snapshot was built without seam diagnostics enabled.
    pub(super) fn classified_seam_for_diagnostic(
        &self,
        diagnostic: &Diagnostic,
    ) -> Option<&ClassifiedSeam> {
        let seam_id = diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("seam_id"))
            .and_then(|value| value.as_str())?;
        self.classified_seams
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
    }

    pub(super) fn classified_seam_by_id(&self, seam_id: &str) -> Option<&ClassifiedSeam> {
        self.classified_seams
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
    }
}

fn diagnostic_has_string_data(diagnostic: &Diagnostic, key: &str) -> bool {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get(key))
        .and_then(|value| value.as_str())
        .is_some()
}

fn diagnostic_has_code(diagnostic: &Diagnostic, code: &str) -> bool {
    matches!(
        diagnostic.code.as_ref(),
        Some(tower_lsp_server::ls_types::NumberOrString::String(value)) if value == code
    )
}

/// Stable content identity for saved workspace bytes. Only a digest is
/// retained: unsaved buffer text is hashed on demand for comparison and is
/// never stored outside the in-memory document store, so it cannot leak into
/// caches, artifacts, receipts, or producer evidence.
pub(super) fn content_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// Why a document's line-local diagnostics are currently withdrawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DocumentStalenessReason {
    /// The open buffer diverges from the saved content the committed
    /// snapshot analyzed, so saved-state line identity no longer matches
    /// the client's buffer.
    BufferDivergesFromAnalyzedSavedContent,
    /// An incremental change could not be applied to the retained buffer
    /// under the negotiated position encoding. The retained text is no
    /// longer authoritative for line identity, so diagnostics stay
    /// quarantined until a later full replacement/open re-establishes it.
    InvalidIncrementalChange,
    /// A `didOpen` (or first full replacement) was refused because the
    /// store-wide open-document or retained-text limit was reached, so ripr
    /// never tracked this editor buffer. The URI is held as an
    /// unknown-authority placeholder; closing other documents and reopening
    /// this one re-establishes tracking. Not an incremental-change failure
    /// (#11666).
    DocumentStoreLimitReached,
    /// No analyzed baseline records this document's saved content, so there
    /// is nothing to serve against. The cause (no attempt, in progress,
    /// failed, or not recorded by a committed snapshot) is not part of the
    /// reason; renderers that name one must observe it (#11452).
    NoAnalyzedSavedContent,
    /// The buffer equals the recorded saved content, but that saved content
    /// is not what the committed snapshot analyzed (#15316): the file was
    /// saved, or rewritten on disk and reloaded, after the last analysis.
    /// Saving again cannot help; the next analysis of the saved file can.
    SavedContentNotYetAnalyzed,
    /// A watched-file event reported the document's file deleted (or renamed
    /// away) and it was gone from disk, while the editor still holds it open.
    /// Analysis reads persisted bytes, so nothing about the buffer is current
    /// until the file exists again.
    DeletedOnDisk,
    /// The document lies outside the selected workspace root, so no
    /// analysis of that root can ever record it; saving or refreshing cannot
    /// lift the pause. Never stored by the ledger: the backend discloses a
    /// stored `NoAnalyzedSavedContent` under this reason when the document's
    /// path is outside the effective root (`Backend::disclosed_quarantine`).
    OutsideAnalyzedRoot,
}

impl DocumentStalenessReason {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::BufferDivergesFromAnalyzedSavedContent => {
                "buffer_diverges_from_analyzed_saved_content"
            }
            Self::InvalidIncrementalChange => "invalid_incremental_change",
            Self::DocumentStoreLimitReached => "document_store_limit_reached",
            Self::NoAnalyzedSavedContent => "no_analyzed_saved_content",
            Self::SavedContentNotYetAnalyzed => "saved_content_not_yet_analyzed",
            Self::DeletedOnDisk => "file_deleted_on_disk",
            Self::OutsideAnalyzedRoot => "outside_analyzed_root",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::BufferDivergesFromAnalyzedSavedContent => {
                "the open buffer diverges from the last analyzed saved content"
            }
            Self::InvalidIncrementalChange => {
                "an incremental document change could not be applied under the negotiated position encoding"
            }
            Self::DocumentStoreLimitReached => {
                "this editor buffer was not tracked because the open-document limit was reached"
            }
            Self::NoAnalyzedSavedContent => "the document's saved content has no analyzed baseline",
            Self::SavedContentNotYetAnalyzed => {
                "the saved file changed since ripr last analyzed it"
            }
            Self::DeletedOnDisk => "the file no longer exists on disk",
            Self::OutsideAnalyzedRoot => "this file is outside the analyzed workspace root",
        }
    }

    /// Whether the retained buffer is not a synchronization authority, so
    /// only a range-less full replacement (or client save text) may end the
    /// quarantine. Both variants are pinned fail-closed by
    /// [`DocumentState::refresh_quarantine`].
    pub(super) fn is_buffer_authority_loss(self) -> bool {
        matches!(
            self,
            Self::InvalidIncrementalChange | Self::DocumentStoreLimitReached
        )
    }
}

/// Quarantine marker for one open document. While present, line-local
/// diagnostics for the document are withdrawn because only the saved
/// workspace state is a valid diagnostics authority and the buffer no
/// longer matches the analyzed saved state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DocumentQuarantine {
    pub(super) reason: DocumentStalenessReason,
    /// True once the withdrawal has been disclosed to the client, so one
    /// quarantine episode emits at most one disclosure.
    pub(super) withdrawal_disclosed: bool,
    // Retained across reason changes and replaced on exit/re-entry or reopen.
    // A paused pull holds a clone, so allocation identity cannot be reused.
    episode: Arc<()>,
}

impl DocumentQuarantine {
    fn new(reason: DocumentStalenessReason) -> Self {
        Self {
            reason,
            withdrawal_disclosed: false,
            episode: Arc::new(()),
        }
    }
}

/// The stored URI may differ from the request's spelling. Keep it with the
/// episode so disclosure can check one exact entry after rendering resumes.
pub(super) struct PullQuarantine {
    stored_uri: Uri,
    pub(super) path: PathBuf,
    pub(super) reason: DocumentStalenessReason,
    episode: Arc<()>,
}

impl PullQuarantine {
    pub(super) fn capture(state: &DocumentState) -> Option<Self> {
        let quarantine = state.quarantine.as_ref()?;
        Some(Self {
            stored_uri: state.uri.clone(),
            path: state.path.clone(),
            reason: quarantine.reason,
            episode: quarantine.episode.clone(),
        })
    }
}

/// Owner of the open-document store, per-document save digests and the last
/// published diagnostics (#2941). Each field keeps its own lock exactly as the
/// `Backend` held them, so lock ordering and behavior are unchanged; the
/// digest and quarantine-marker transitions live here instead of in `Backend`.
#[derive(Default)]
pub(super) struct QuarantineLedger {
    pub(super) documents: Mutex<DocumentStore>,
    /// Per-document save digest plus the workspace revision that save
    /// produced; the revision lets a failed refresh drop only the digests no
    /// successful snapshot has covered yet.
    saved_content_digests: Mutex<BTreeMap<Uri, (String, u64)>>,
    pub(super) last_diagnostics: Mutex<CommittedDiagnostics>,
}

impl QuarantineLedger {
    pub(super) fn saved_content_digest_matches(&self, uri: &Uri, digest: &str) -> bool {
        self.saved_content_digests
            .lock()
            .ok()
            .and_then(|digests| digests.get(uri).map(|(recorded, _)| recorded.clone()))
            .is_some_and(|recorded| recorded == digest)
    }

    pub(super) fn record_saved_content_digest(&self, uri: &Uri, digest: String, revision: u64) {
        if let Ok(mut digests) = self.saved_content_digests.lock() {
            digests.insert(uri.clone(), (digest, revision));
        }
    }

    /// Drop digests stamped with a revision no published snapshot covered.
    pub(super) fn retain_covered_digests(&self, covered_revision: u64) {
        if let Ok(mut digests) = self.saved_content_digests.lock() {
            digests.retain(|_, (_, revision)| *revision <= covered_revision);
        }
    }

    pub(super) fn forget_saved_content_digest(&self, uri: &Uri) {
        if let Ok(mut digests) = self.saved_content_digests.lock() {
            digests.remove(uri);
        }
    }

    #[cfg(test)]
    pub(super) fn saved_content_digest_uris(&self) -> Vec<Uri> {
        self.saved_content_digests
            .lock()
            .map(|digests| digests.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// `(path, reason)` for a quarantined open document; `None` when the
    /// document is unknown or clean.
    pub(super) fn document_quarantine(
        &self,
        uri: &Uri,
    ) -> Option<(PathBuf, DocumentStalenessReason)> {
        let documents = self.documents.lock().ok()?;
        let state = documents.state_or_untracked(uri)?;
        let quarantine = state.quarantine.as_ref()?;
        Some((state.path.clone(), quarantine.reason))
    }

    pub(super) fn document_path_for_uri(&self, uri: &Uri) -> Option<PathBuf> {
        self.documents
            .lock()
            .ok()?
            .state_or_untracked(uri)
            .map(|state| state.path.clone())
    }

    /// A superseded pull must leave its successor's one-shot disclosure available.
    pub(super) fn claim_pull_disclosure(&self, captured: &PullQuarantine) -> bool {
        let Ok(mut store) = self.documents.lock() else {
            return false;
        };
        let Some(mut state) = store.documents.get_mut(&captured.stored_uri) else {
            return false;
        };
        let Some(live) = state.quarantine.as_mut() else {
            return false;
        };
        Arc::ptr_eq(&live.episode, &captured.episode)
            && !std::mem::replace(&mut live.withdrawal_disclosed, true)
    }

    /// Mark the withdrawal disclosed, returning `(path, reason)` only on the
    /// first disclosure of the quarantine episode.
    pub(super) fn mark_withdrawal_disclosed(
        &self,
        uri: &Uri,
    ) -> Option<(PathBuf, DocumentStalenessReason)> {
        let mut documents = self.documents.lock().ok()?;
        let mut state = documents.state_for_uri_mut(uri)?;
        let state = &mut *state;
        let quarantine = state.quarantine.as_mut()?;
        if quarantine.withdrawal_disclosed {
            return None;
        }
        quarantine.withdrawal_disclosed = true;
        Some((state.path.clone(), quarantine.reason))
    }
}

/// Quarantine edges produced by applying a committed snapshot's analyzed
/// identities (#1970): documents that entered quarantine, and documents
/// that exited it with each exit carrying its disclosed marker.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct QuarantineEdges {
    pub(super) entered: Vec<Uri>,
    pub(super) exited: Vec<(Uri, bool)>,
}

/// Quarantine edge produced by recomputing a document's dirty state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QuarantineTransition {
    Entered,
    Exited {
        /// Whether the ended episode had disclosed its withdrawal; the
        /// caller restores only what it disclosed.
        was_disclosed: bool,
    },
    /// Still quarantined, under a different reason than before (for example a
    /// divergent buffer that then loses authority to the store limit). The
    /// episode and its disclosure continue; only the marker text changes.
    ReasonChanged,
    Unchanged,
}

impl QuarantineTransition {
    /// The net edge of two edges applied back to back to one document before
    /// any publish (#15316): an external rewrite registers its buffer change
    /// and the implied save as one lifecycle step, so the client receives
    /// one marker for that version instead of one per edge.
    pub(super) fn then(self, later: Self) -> Self {
        match (self, later) {
            // Entered and left again before anything was published: the
            // client never saw the episode. Unreachable from `did_change`:
            // its fold runs only for a divergent buffer, and a save never
            // moves the analyzed identity, so the save cannot exit.
            (Self::Entered, Self::Exited { .. }) => Self::Unchanged,
            (_, Self::Exited { was_disclosed }) => Self::Exited { was_disclosed },
            (Self::Entered, _) | (_, Self::Entered) => Self::Entered,
            (Self::Exited { was_disclosed }, Self::Unchanged) => Self::Exited { was_disclosed },
            (Self::Exited { .. }, Self::ReasonChanged) => Self::Entered,
            (Self::ReasonChanged, _) | (_, Self::ReasonChanged) => Self::ReasonChanged,
            (Self::Unchanged, Self::Unchanged) => Self::Unchanged,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DocumentState {
    pub(super) uri: Uri,
    pub(super) path: PathBuf,
    pub(super) version: Option<i32>,
    pub(super) text: String,
    /// SHA-256 of the last known saved content: seeded from persisted bytes
    /// at open (never from the didOpen text, which may carry unsaved or
    /// recovered buffer content) and updated from the didSave digest (#2129).
    /// `None` when the saved bytes could not be established.
    pub(super) saved_digest: Option<String>,
    /// SHA-256 of the saved content the committed snapshot analyzed for
    /// this document, recorded only when that snapshot commits (#1970).
    pub(super) analyzed_saved_digest: Option<String>,
    /// Input identity of the snapshot that last analyzed this document.
    pub(super) analyzed_input_identity: Option<String>,
    /// True while the retained buffer is not a synchronization authority:
    /// a rejected incremental change left the retained text out of step with
    /// the client's document (#1746). While set, the fail-closed quarantine
    /// cannot be lifted by the ordinary staleness recomputation and the
    /// buffer never supplies a save identity; only a range-less full
    /// replacement or client-provided save text re-establishes authority.
    pub(super) buffer_authority_unknown: bool,
    /// True when `buffer_authority_unknown` is because the store-wide
    /// document or retained-text limit refused this buffer, not because an
    /// incremental change failed (#11666). Only meaningful while
    /// `buffer_authority_unknown` is set; it selects the disclosed reason and
    /// never relaxes the fail-closed quarantine.
    pub(super) store_limit_refused: bool,
    /// True from a save that adopted a saved digest until the next committed
    /// analysis records an identity for this document (#15316). Only then
    /// does a buffer equal to `saved_digest` mean "saved after the last
    /// analysis": a digest seeded at open, or one an external rewrite made
    /// stale, says nothing about which side is newer, so it keeps the
    /// fail-closed divergent-buffer reason and its save route.
    pub(super) saved_after_analysis: bool,
    /// True from a watched-file deletion confirmed against the disk until the
    /// file is seen on disk again or the client saves the buffer.
    pub(super) missing_on_disk: bool,
    pub(super) quarantine: Option<DocumentQuarantine>,
}

impl DocumentState {
    fn new(uri: Uri, version: Option<i32>, text: String) -> Self {
        let path = document_path(&uri);
        // Saved-workspace authority: the saved-content identity comes from
        // the persisted bytes, not the client-sent text (#2129 rationale).
        // Only an admitted local path is readable. The display fallback is
        // not a filesystem path (#4145).
        let saved_digest = read_saved_digest(&uri);
        Self {
            uri,
            path,
            version,
            text,
            saved_digest,
            analyzed_saved_digest: None,
            analyzed_input_identity: None,
            buffer_authority_unknown: false,
            store_limit_refused: false,
            saved_after_analysis: false,
            missing_on_disk: false,
            quarantine: None,
        }
    }

    /// The reason disclosed while the buffer is not a synchronization
    /// authority.
    fn authority_loss_reason(&self) -> DocumentStalenessReason {
        if self.store_limit_refused {
            DocumentStalenessReason::DocumentStoreLimitReached
        } else {
            DocumentStalenessReason::InvalidIncrementalChange
        }
    }

    fn buffer_digest(&self) -> String {
        content_digest(self.text.as_bytes())
    }

    pub(super) fn is_quarantined(&self) -> bool {
        self.quarantine.is_some()
    }

    /// The staleness of the current buffer against one candidate analyzed
    /// saved-content identity: `None` when the buffer matches it (clean),
    /// otherwise the reason the document must be quarantined. Used both for
    /// the committed identity and for a refresh transaction's pending
    /// identity before that transaction commits (#1970).
    pub(super) fn staleness_for_analyzed(
        &self,
        analyzed: Option<&String>,
    ) -> Option<DocumentStalenessReason> {
        if self.missing_on_disk {
            return Some(DocumentStalenessReason::DeletedOnDisk);
        }
        match analyzed {
            None => Some(DocumentStalenessReason::NoAnalyzedSavedContent),
            Some(analyzed) if *analyzed != self.buffer_digest() => {
                // Hashing twice on the divergent branch only; a clean
                // buffer still costs one digest.
                if self.saved_after_analysis
                    && self.saved_digest.as_deref() == Some(self.buffer_digest().as_str())
                {
                    Some(DocumentStalenessReason::SavedContentNotYetAnalyzed)
                } else {
                    Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
                }
            }
            Some(_) => None,
        }
    }

    fn set_quarantine_reason(&mut self, reason: DocumentStalenessReason) {
        if let Some(episode) = &mut self.quarantine {
            episode.reason = reason;
        } else {
            self.quarantine = Some(DocumentQuarantine::new(reason));
        }
    }

    /// Recompute the quarantine state from the current buffer and the
    /// analyzed/saved content identities. A document is quarantined while
    /// its buffer digest differs from the analyzed saved digest. While the
    /// buffer is not a synchronization authority (`buffer_authority_unknown`,
    /// #1746), the authority-loss quarantine is pinned under whichever
    /// reason caused it (`InvalidIncrementalChange`, or
    /// `DocumentStoreLimitReached` when the store caps refused the buffer,
    /// #11666): the ordinary recomputation must not silently lift the
    /// fail-closed state that only a full replacement or client-provided
    /// save text may end.
    pub(super) fn refresh_quarantine(&mut self) -> QuarantineTransition {
        let prior_reason = self.quarantine.as_ref().map(|q| q.reason);
        let was_disclosed = self
            .quarantine
            .as_ref()
            .is_some_and(|q| q.withdrawal_disclosed);
        if self.buffer_authority_unknown {
            self.set_quarantine_reason(self.authority_loss_reason());
            return if prior_reason.is_some() {
                QuarantineTransition::Unchanged
            } else {
                QuarantineTransition::Entered
            };
        }
        let reason = self.staleness_for_analyzed(self.analyzed_saved_digest.as_ref());
        if let Some(reason) = reason {
            self.set_quarantine_reason(reason);
        } else {
            self.quarantine = None;
        }
        match (prior_reason, reason) {
            (None, Some(_)) => QuarantineTransition::Entered,
            (Some(_), None) => QuarantineTransition::Exited { was_disclosed },
            // A held quarantine whose reason moved (for example a divergent
            // buffer that is then saved, #15316) must replace the marker the
            // client holds, versioned client or not.
            (Some(prior), Some(current)) if prior != current => QuarantineTransition::ReasonChanged,
            _ => QuarantineTransition::Unchanged,
        }
    }
}

/// One open document whose file appeared on or vanished from disk.
pub(super) struct DiskStateChange {
    pub(super) uri: Uri,
    pub(super) missing: bool,
    pub(super) transition: QuarantineTransition,
    /// The document version the decision was made on, absent when the
    /// retained buffer is not a synchronization authority.
    pub(super) version: Option<i32>,
}

/// Whether `uri` names the watched-file event's path or something below it.
/// Equivalent spellings of one file (`file://localhost/...`, percent escapes,
/// case on a case-insensitive host) differ as raw strings, so the decoded
/// paths are compared too.
fn uri_at_or_below(uri: &Uri, event: &Uri, event_path: Option<&Path>) -> bool {
    let prefix = event.as_str().trim_end_matches('/');
    let raw_below = uri
        .as_str()
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    raw_below
        || match (event_path, path_from_file_uri(uri)) {
            (Some(event_path), Some(path)) => paths_equal_or_below_on(
                event_path,
                &path,
                crate::output::path::host_paths_case_insensitive(),
            ),
            _ => false,
        }
}

/// Whether a local document's entry is absent. `None` when the URI names no
/// local path or the filesystem cannot answer.
fn file_is_missing(uri: &Uri) -> Option<bool> {
    let path = path_from_file_uri(uri)?;
    match std::fs::symlink_metadata(path) {
        Ok(_) => Some(false),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Some(true)
        }
        Err(_) => None,
    }
}

/// Byte extent of one line, excluding its terminator.
///
/// The protocol ends a line at `\n`, `\r\n` or a bare `\r`; the client
/// counts lines the same way, so a buffer using bare CR terminators (or
/// ending in one) must be addressable. A line past the last terminator is
/// the empty or partial final line.
fn document_line_extent(text: &str, target_line: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut line = 0usize;
    let mut line_start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let terminator_len = match bytes[index] {
            b'\n' => 1,
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => 0,
        };
        if terminator_len == 0 {
            index += 1;
            continue;
        }
        if line == target_line {
            return Some((line_start, index));
        }
        line += 1;
        index += terminator_len;
        line_start = index;
    }
    (line == target_line).then_some((line_start, bytes.len()))
}

/// Convert one LSP position to a UTF-8 byte offset in the retained buffer.
///
/// LSP incremental ranges are expressed in the session's negotiated position
/// encoding, while Rust string edits require UTF-8 byte boundaries. Lines end
/// at `\n`, `\r\n` or a bare `\r`, and the terminator is excluded from the
/// line's character span, matching the protocol's line semantics.
///
/// A line past the document's last line defaults back to the end of the
/// document, as an overlong character defaults back to the line end: the
/// reference `TextDocument.offsetAt` resolves it to the content length, and
/// clients append at such positions. Only the line is clamped this way; a
/// character inside a multi-unit character stays refused.
fn document_position_byte_offset(
    text: &str,
    position: Position,
    encoding: &PositionEncodingKind,
) -> Option<usize> {
    let target_line = usize::try_from(position.line).ok()?;
    let target_units = usize::try_from(position.character).ok()?;

    let Some((line_start, line_end)) = document_line_extent(text, target_line) else {
        // `document_line_extent` refuses only a line past the final line.
        return Some(text.len());
    };
    let line = text.get(line_start..line_end)?;

    let relative = if *encoding == PositionEncodingKind::UTF8 {
        let clamped = target_units.min(line.len());
        if !line.is_char_boundary(clamped) {
            return None;
        }
        clamped
    } else if *encoding == PositionEncodingKind::UTF32 {
        encoded_units_to_byte_offset(line, target_units, |character| {
            let _ = character;
            1
        })?
    } else {
        // UTF-16 is both the protocol default and the preferred negotiated
        // encoding. Unknown future encodings fail through the UTF-16 path
        // rather than silently treating code units as UTF-8 bytes.
        encoded_units_to_byte_offset(line, target_units, |character| character.len_utf16())?
    };
    line_start.checked_add(relative)
}

fn encoded_units_to_byte_offset(
    line: &str,
    target_units: usize,
    units_for: impl Fn(char) -> usize,
) -> Option<usize> {
    let mut units = 0usize;
    for (byte_index, character) in line.char_indices() {
        if units == target_units {
            return Some(byte_index);
        }
        units = units.checked_add(units_for(character))?;
        if units > target_units {
            // The requested position lands inside a multi-unit character
            // (for example, between the UTF-16 surrogates of an emoji).
            return None;
        }
    }
    // LSP 3.17: a character offset past the line end is treated as the line end.
    (target_units >= units).then_some(line.len())
}

/// Bounds on one `didChange` notification (#11508).
///
/// Locating a position scans the retained buffer from byte 0, so a ranged
/// change costs up to two buffer-length scans. Without bounds one maximum-size
/// message of tiny ranged edits against a newline-free buffer is billions of
/// byte steps on the handler. A notification that exceeds a bound is refused
/// through the same fail-closed path as a malformed range: the retained buffer
/// is left untouched and the document is quarantined until a range-less
/// replacement re-establishes it.
#[derive(Clone, Copy)]
struct ContentChangeLimits {
    /// Most content changes accepted in one notification.
    max_changes: usize,
    /// Most retained buffer bytes after any change.
    max_document_bytes: usize,
    /// Upper bound on the bytes position lookup may scan across the whole
    /// notification: each ranged change is charged the buffer length twice.
    max_scan_bytes: usize,
}

const CONTENT_CHANGE_LIMITS: ContentChangeLimits = ContentChangeLimits {
    max_changes: 1_024,
    max_document_bytes: crate::lsp::transport_bounds::MAX_MESSAGE_BYTES,
    max_scan_bytes: 256 * 1024 * 1024,
};

/// Store-wide bounds on simultaneously open documents (#11666).
///
/// One document is already bounded by [`CONTENT_CHANGE_LIMITS`] (16 MiB).
/// Without a store-wide cap a client can still pin unbounded memory by
/// opening many such documents. 4,096 URIs and 512 MiB of retained text are
/// generous for a real editor workspace and far below 4,096 × 16 MiB.
#[derive(Clone, Copy)]
pub(super) struct DocumentStoreLimits {
    /// Most simultaneously retained URIs.
    pub(super) max_open_documents: usize,
    /// Most retained buffer bytes across all open documents.
    pub(super) max_retained_document_bytes: usize,
    /// Most overflow placeholders (refused URIs held as metadata-only
    /// unknown-authority entries). Past it a refused URI is not tracked at
    /// all and the store withdraws instead (#11666).
    pub(super) max_overflow_placeholders: usize,
}

pub(super) const DOCUMENT_STORE_LIMITS: DocumentStoreLimits = DocumentStoreLimits {
    max_open_documents: 4_096,
    max_retained_document_bytes: 512 * 1024 * 1024,
    max_overflow_placeholders: 4_096,
};

fn apply_document_content_change(
    text: &mut String,
    change: TextDocumentContentChangeEvent,
    encoding: &PositionEncodingKind,
    limits: ContentChangeLimits,
    scan_budget: &mut usize,
) -> Result<(), ()> {
    let Some(range) = change.range else {
        if change.text.len() > limits.max_document_bytes {
            return Err(());
        }
        *text = change.text;
        return Ok(());
    };
    // Charge the worst-case scan before doing it: both endpoints may walk the
    // whole buffer.
    let cost = text.len().saturating_mul(2);
    if cost > *scan_budget {
        return Err(());
    }
    *scan_budget -= cost;
    let Some(start) = document_position_byte_offset(text, range.start, encoding) else {
        return Err(());
    };
    let Some(end) = document_position_byte_offset(text, range.end, encoding) else {
        return Err(());
    };
    if start > end {
        return Err(());
    }
    let resulting_len = text
        .len()
        .saturating_sub(end - start)
        .saturating_add(change.text.len());
    if resulting_len > limits.max_document_bytes {
        return Err(());
    }
    text.replace_range(start..end, &change.text);
    Ok(())
}

/// Apply an LSP change list in wire order. A range-less change is a full
/// replacement; later range changes are evaluated against that replacement,
/// as required by the incremental synchronization contract.
///
/// The common zero/one-change path edits the retained buffer without copying
/// the whole document. Multi-change notifications use a candidate buffer so a
/// malformed later range cannot partially commit earlier changes from the
/// same notification. Notification size, retained size and scan work are
/// bounded by [`CONTENT_CHANGE_LIMITS`].
#[cfg(test)]
fn apply_document_content_changes(
    text: &mut String,
    changes: Vec<TextDocumentContentChangeEvent>,
    encoding: &PositionEncodingKind,
) -> Result<(), ()> {
    apply_document_content_changes_within(text, changes, encoding, CONTENT_CHANGE_LIMITS)
}

fn apply_document_content_changes_within(
    text: &mut String,
    changes: Vec<TextDocumentContentChangeEvent>,
    encoding: &PositionEncodingKind,
    limits: ContentChangeLimits,
) -> Result<(), ()> {
    if changes.len() > limits.max_changes {
        return Err(());
    }
    let mut scan_budget = limits.max_scan_bytes;
    let mut changes = changes.into_iter();
    let Some(first) = changes.next() else {
        return Ok(());
    };
    let Some(second) = changes.next() else {
        return apply_document_content_change(text, first, encoding, limits, &mut scan_budget);
    };

    let mut candidate = text.clone();
    apply_document_content_change(&mut candidate, first, encoding, limits, &mut scan_budget)?;
    apply_document_content_change(&mut candidate, second, encoding, limits, &mut scan_budget)?;
    for change in changes {
        apply_document_content_change(&mut candidate, change, encoding, limits, &mut scan_budget)?;
    }
    *text = candidate;
    Ok(())
}

fn invalidate_incremental_document_state(state: &mut DocumentState) -> QuarantineTransition {
    let was_quarantined = state.quarantine.is_some();
    let prior_reason = state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason);
    // The retained buffer is no longer a synchronization authority (#1746):
    // later saves and refresh commits must not silently lift this quarantine
    // through the ordinary staleness recomputation.
    state.buffer_authority_unknown = true;
    state.set_quarantine_reason(state.authority_loss_reason());
    if !was_quarantined {
        QuarantineTransition::Entered
    } else if prior_reason != Some(state.authority_loss_reason()) {
        QuarantineTransition::ReasonChanged
    } else {
        QuarantineTransition::Unchanged
    }
}

/// Aggregate admission costs, updated with each stored document mutation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct DocumentUsage {
    retained_bytes: usize,
    accepted_documents: usize,
}

impl DocumentUsage {
    fn of(state: &DocumentState) -> Self {
        Self {
            retained_bytes: state.text.len(),
            accepted_documents: usize::from(!DocumentStore::is_store_overflow_placeholder(state)),
        }
    }

    fn replace(&mut self, before: Self, after: Self) {
        self.retained_bytes = self.retained_bytes - before.retained_bytes + after.retained_bytes;
        self.accepted_documents =
            self.accepted_documents - before.accepted_documents + after.accepted_documents;
    }
}

/// Keep budget totals beside the map. Immutable map operations are available
/// through Deref; all writes update usage, including early returns after a
/// partially applied edit. There is deliberately no DerefMut to the map.
#[derive(Default)]
pub(super) struct BudgetedDocuments {
    entries: BTreeMap<Uri, DocumentState>,
    usage: DocumentUsage,
}

impl Deref for BudgetedDocuments {
    type Target = BTreeMap<Uri, DocumentState>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl<'a> IntoIterator for &'a BudgetedDocuments {
    type Item = (&'a Uri, &'a DocumentState);
    type IntoIter = std::collections::btree_map::Iter<'a, Uri, DocumentState>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl BudgetedDocuments {
    fn insert(&mut self, uri: Uri, state: DocumentState) {
        let after = DocumentUsage::of(&state);
        let before = self
            .entries
            .insert(uri, state)
            .as_ref()
            .map(DocumentUsage::of)
            .unwrap_or_default();
        self.usage.replace(before, after);
    }

    fn remove(&mut self, uri: &Uri) {
        if let Some(state) = self.entries.remove(uri) {
            self.usage
                .replace(DocumentUsage::of(&state), DocumentUsage::default());
        }
    }

    fn for_each_mut(&mut self, mut visit: impl FnMut(&Uri, &mut DocumentState)) {
        for (uri, state) in &mut self.entries {
            let before = DocumentUsage::of(state);
            let mut document = BudgetedDocumentMut {
                state,
                usage: &mut self.usage,
                before,
            };
            visit(uri, &mut document);
        }
    }

    fn get_mut(&mut self, uri: &Uri) -> Option<BudgetedDocumentMut<'_>> {
        let state = self.entries.get_mut(uri)?;
        let before = DocumentUsage::of(state);
        Some(BudgetedDocumentMut {
            state,
            usage: &mut self.usage,
            before,
        })
    }
}

/// A document's text and authority bit jointly determine its admission cost.
/// Reconcile both when the mutable borrow ends, on every return path.
pub(super) struct BudgetedDocumentMut<'a> {
    state: &'a mut DocumentState,
    usage: &'a mut DocumentUsage,
    before: DocumentUsage,
}

impl Deref for BudgetedDocumentMut<'_> {
    type Target = DocumentState;

    fn deref(&self) -> &Self::Target {
        self.state
    }
}

impl DerefMut for BudgetedDocumentMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.state
    }
}

impl Drop for BudgetedDocumentMut<'_> {
    fn drop(&mut self) {
        self.usage
            .replace(self.before, DocumentUsage::of(self.state));
    }
}

/// In-session open-document store.
///
/// Store-wide bounds ([`DOCUMENT_STORE_LIMITS`]): at most 4,096 open
/// documents and 512 MiB of retained buffer text. A new URI that would
/// exceed either bound is still recorded so later `didChange`/`didClose`
/// find it, but with empty retained text and `buffer_authority_unknown`
/// so [`DocumentState::refresh_quarantine`] pins the existing
/// fail-closed path (no diagnostics), disclosed as
/// [`DocumentStalenessReason::DocumentStoreLimitReached`]. Reopening
/// an existing URI replaces its bytes (the delta is counted, not doubled).
/// Closing a document frees its share of both budgets.
pub(super) struct DocumentStore {
    pub(super) documents: BudgetedDocuments,
    /// Workspace-relative keys already resolved for open `.rs` candidates,
    /// keyed by URI; each entry is valid only for the root recorded with it (#11763). Each
    /// resolution canonicalizes the root and the candidate, so recomputing
    /// every document on every refresh made N `didOpen`s cost O(N^2)
    /// filesystem calls. An entry is dropped on reopen, close, a save of that
    /// document and watched-file events at or above its path, and ignored when
    /// the root differs.
    rust_index_keys: BTreeMap<Uri, (PathBuf, Option<PathBuf>)>,
    limits: DocumentStoreLimits,
    /// Set once a refused URI could not even be held as a placeholder
    /// because [`DocumentStoreLimits::max_overflow_placeholders`] was
    /// reached. While set, every URI without a stored state reads as
    /// withdrawn under `DocumentStoreLimitReached`, so an untracked buffer is
    /// never served diagnostics. Cleared only by shutdown, because the
    /// untracked URIs are deliberately not remembered (#11666).
    untracked_overflow: bool,
}

impl Default for DocumentStore {
    fn default() -> Self {
        Self {
            documents: BudgetedDocuments::default(),
            rust_index_keys: BTreeMap::new(),
            limits: DOCUMENT_STORE_LIMITS,
            untracked_overflow: false,
        }
    }
}

impl DocumentStore {
    #[cfg(test)]
    pub(super) fn with_limits(limits: DocumentStoreLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    fn retained_bytes_except(&self, uri: &Uri) -> usize {
        self.documents.usage.retained_bytes
            - self.documents.get(uri).map_or(0, |state| state.text.len())
    }

    fn is_store_overflow_placeholder(state: &DocumentState) -> bool {
        state.buffer_authority_unknown && state.text.is_empty()
    }

    /// Occupancy that counts against [`DocumentStoreLimits::max_open_documents`].
    /// Overflow placeholders stay in the map so later `didChange`/`didClose`
    /// find them, but they do not consume an accepted slot.
    fn accepted_document_count_except(&self, uri: &Uri) -> usize {
        self.documents.usage.accepted_documents
            - usize::from(
                self.documents
                    .get(uri)
                    .is_some_and(|state| !Self::is_store_overflow_placeholder(state)),
            )
    }

    fn accepted_slots_are_full(&self, uri: &Uri) -> bool {
        self.accepted_document_count_except(uri) >= self.limits.max_open_documents
    }

    /// Per-notification change limits tightened to the store-wide retained-byte
    /// headroom so a full replacement cannot bypass [`DOCUMENT_STORE_LIMITS`].
    fn change_limits_for(&self, uri: &Uri) -> ContentChangeLimits {
        let headroom = self
            .limits
            .max_retained_document_bytes
            .saturating_sub(self.retained_bytes_except(uri));
        ContentChangeLimits {
            max_document_bytes: CONTENT_CHANGE_LIMITS.max_document_bytes.min(headroom),
            ..CONTENT_CHANGE_LIMITS
        }
    }

    fn insert_unknown_authority_document(
        &mut self,
        uri: Uri,
        version: Option<i32>,
    ) -> QuarantineTransition {
        let existing_placeholder = self
            .documents
            .get(&uri)
            .is_some_and(Self::is_store_overflow_placeholder);
        let placeholders = self
            .documents
            .len()
            .saturating_sub(self.documents.usage.accepted_documents);
        if !existing_placeholder && placeholders >= self.limits.max_overflow_placeholders {
            // Metadata-only growth is bounded too: do not track this URI.
            // Fail closed through the store-wide latch instead of serving
            // diagnostics for a buffer the store does not hold.
            self.documents.remove(&uri);
            self.rust_index_keys.remove(&uri);
            self.untracked_overflow = true;
            return QuarantineTransition::Entered;
        }
        let mut state = DocumentState::new(uri.clone(), version, String::new());
        state.buffer_authority_unknown = true;
        state.store_limit_refused = true;
        let transition = state.refresh_quarantine();
        self.rust_index_keys.remove(&uri);
        self.documents.insert(uri, state);
        transition
    }

    pub(super) fn open(&mut self, params: DidOpenTextDocumentParams) -> QuarantineTransition {
        let uri = params.text_document.uri;
        let version = Some(params.text_document.version);
        let incoming = params.text_document.text;
        let replacing_accepted = self
            .documents
            .get(&uri)
            .is_some_and(|state| !Self::is_store_overflow_placeholder(state));
        let would_exceed_count = !replacing_accepted && self.accepted_slots_are_full(&uri);
        let would_exceed_bytes = self
            .retained_bytes_except(&uri)
            .saturating_add(incoming.len())
            > self.limits.max_retained_document_bytes;
        if would_exceed_count || would_exceed_bytes {
            return self.insert_unknown_authority_document(uri, version);
        }
        let mut state = DocumentState::new(uri.clone(), version, incoming);
        let transition = state.refresh_quarantine();
        self.rust_index_keys.remove(&uri);
        self.documents.insert(uri, state);
        transition
    }

    /// Workspace-relative paths of the open `.rs` documents under `root`.
    /// Equivalent to resolving every document with `file_uri_relative_to_root`
    /// and keeping `.rs` keys, without repeating the filesystem resolution for
    /// documents whose key is already known or lexically cannot be `.rs`.
    ///
    /// Staleness boundary: a cached key is served until the document is
    /// reopened, closed or saved, a watched-file event at or above its path
    /// arrives, or the root changes. A symlink retargeted outside the editor
    /// with no watcher covering it is therefore seen late. That is acceptable
    /// because this index is not the containment authority: workspace
    /// diagnostics still resolve their own projector on every refresh.
    pub(super) fn open_rust_index_paths(&mut self, root: &Path) -> BTreeSet<PathBuf> {
        let Self {
            documents,
            rust_index_keys,
            limits: _,
            untracked_overflow: _,
        } = self;
        // One projector per pass, built on the first cache miss: the root and
        // each directory are resolved once for all misses, not once per
        // document, and a fully warm pass resolves nothing.
        let mut projector: Option<RelativeKeyProjector<'_>> = None;
        documents
            .keys()
            .filter_map(|uri| {
                if let Some((cached_root, key)) = rust_index_keys.get(uri)
                    && cached_root == root
                {
                    return key.clone();
                }
                if file_uri_is_lexically_non_rust(root, uri) {
                    return None;
                }
                let key = projector
                    .get_or_insert_with(|| RelativeKeyProjector::new(root))
                    .relative(uri);
                rust_index_keys.insert(uri.clone(), (root.to_path_buf(), key.clone()));
                key
            })
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .collect()
    }

    /// The URIs of every document open in the editor.
    pub(super) fn open_uris(&self) -> Vec<Uri> {
        self.documents.keys().cloned().collect()
    }

    #[cfg(all(test, unix))]
    pub(super) fn rust_index_key_is_cached(&self, uri: &Uri) -> bool {
        self.rust_index_keys.contains_key(uri)
    }

    /// Forget the resolved index key of one document so its next refresh
    /// re-resolves it against the current filesystem (a save can replace a
    /// symlink with a regular file). Other documents keep their keys.
    pub(super) fn invalidate_rust_index_key(&mut self, uri: &Uri) {
        self.rust_index_keys.remove(uri);
    }

    /// Forget resolved index keys a filesystem event at `event` can affect:
    /// the document at that path and any document below it (a directory
    /// event can retarget or replace a symlinked ancestor). Entries elsewhere
    /// stay warm, so unrelated watched events (build output, logs) cost no
    /// re-resolution.
    pub(super) fn invalidate_rust_index_keys_under(&mut self, event: &Uri) {
        let event_path = path_from_file_uri(event);
        self.rust_index_keys
            .retain(|uri, _| !uri_at_or_below(uri, event, event_path.as_deref()));
    }

    /// Record what one watched-file event says about the open documents at or
    /// below its path (a folder deleted or restored arrives as one entry).
    /// A deletion marks each document whose file is confirmed gone; any other
    /// event clears the mark from each document whose file is back. A file
    /// that is deleted and rewritten before the event is handled (an atomic
    /// save) is never marked. Returns only the documents whose mark changed.
    pub(super) fn observe_watched_disk_state(
        &mut self,
        event: &Uri,
        deleted: bool,
    ) -> Vec<DiskStateChange> {
        let event_path = path_from_file_uri(event);
        let changed = self
            .documents
            .into_iter()
            .filter(|(uri, state)| {
                state.missing_on_disk != deleted
                    && uri_at_or_below(uri, event, event_path.as_deref())
                    && file_is_missing(uri) == Some(deleted)
            })
            .map(|(uri, _)| uri.clone())
            .collect::<Vec<_>>();
        changed
            .into_iter()
            .filter_map(|uri| {
                let mut state = self.documents.get_mut(&uri)?;
                state.missing_on_disk = deleted;
                let transition = state.refresh_quarantine();
                let version = (!state.buffer_authority_unknown)
                    .then_some(state.version)
                    .flatten();
                Some(DiskStateChange {
                    uri: uri.clone(),
                    missing: deleted,
                    transition,
                    version,
                })
            })
            .collect()
    }

    /// Whether the open document's file is recorded as gone from disk, under
    /// any spelling of its URI.
    pub(super) fn is_missing_on_disk(&self, uri: &Uri) -> bool {
        self.state_for_uri(uri)
            .is_some_and(|state| state.missing_on_disk)
    }

    /// Whether the just-opened buffer already matches the persisted saved
    /// bytes the store recorded for it at open. Such an open carries no new
    /// saved-workspace input: the analysis reads persisted bytes, so the
    /// open can neither change the analysis input nor advance the saved
    /// workspace revision. `false` when the saved bytes could not be
    /// established (virtual or unreadable URI) or the buffer diverges from
    /// them (a recovered dirty buffer) — those keep today's interactive
    /// refresh so a genuinely new input still schedules analysis.
    pub(super) fn open_matches_persisted_saved_content(&self, uri: &Uri) -> bool {
        self.state_for_uri(uri)
            .map(|state| {
                state
                    .staleness_for_analyzed(state.saved_digest.as_ref())
                    .is_none()
            })
            .unwrap_or(false)
    }

    /// Adopt the committed snapshot's analyzed identity for a just-opened
    /// document whose saved bytes the snapshot already analyzed (a close and
    /// reopen of an unchanged file, or a second changed file the refresh
    /// covered before it was opened). Without it the fresh state carries no
    /// analyzed identity and is quarantined as `NoAnalyzedSavedContent` even
    /// though nothing changed since the analysis. Returns `false`, leaving
    /// the state untouched, unless the buffer matches the saved bytes and
    /// those bytes carry exactly the committed digest.
    pub(super) fn adopt_committed_identity(
        &mut self,
        uri: &Uri,
        committed_digest: &str,
        input_identity: Option<String>,
    ) -> bool {
        let Some(mut state) = self.documents.get_mut(uri) else {
            return false;
        };
        // Only `.rs` paths carry producer-captured consumed-input digests (see
        // `pending_analyzed_digests`); other extensions keep their own basis.
        if state
            .path
            .extension()
            .is_none_or(|extension| extension != "rs")
            || state.buffer_authority_unknown
            || state.saved_digest.as_deref() != Some(committed_digest)
            || state.buffer_digest() != committed_digest
        {
            return false;
        }
        state.analyzed_saved_digest = Some(committed_digest.to_string());
        state.saved_after_analysis = false;
        state.analyzed_input_identity = input_identity;
        state.refresh_quarantine();
        state.quarantine.is_none()
    }

    /// Adopt the persisted saved digest as the analyzed identity of a
    /// just-opened non-Rust document whose buffer equals those saved bytes
    /// (#18070). This is the basis `pending_analyzed_digests` records for an
    /// open non-Rust document at refresh time; the caller has already checked
    /// that a committed snapshot exists and no refresh is in flight. Returns
    /// `false`, leaving the state untouched, for a Rust path, an unreadable
    /// saved identity, an unknown buffer authority, a buffer that differs
    /// from the saved bytes, or a file whose persisted bytes may postdate
    /// `analysis_started` (created or rewritten on disk after the committed
    /// analysis began, which that analysis may not have read).
    pub(super) fn adopt_persisted_non_rust_identity(
        &mut self,
        uri: &Uri,
        input_identity: Option<String>,
        analysis_started: SystemTime,
    ) -> bool {
        let Some(mut state) = self.documents.get_mut(uri) else {
            return false;
        };
        let Some(saved) = state.saved_digest.clone() else {
            return false;
        };
        if state
            .path
            .extension()
            .is_some_and(|extension| extension == "rs")
            || state.buffer_authority_unknown
            || state.buffer_digest() != saved
            || !persisted_file_predates(&state.path, analysis_started)
        {
            return false;
        }
        state.analyzed_saved_digest = Some(saved);
        state.saved_after_analysis = false;
        state.analyzed_input_identity = input_identity;
        state.refresh_quarantine();
        state.quarantine.is_none()
    }

    pub(super) fn change(
        &mut self,
        params: DidChangeTextDocumentParams,
        position_encoding: &PositionEncodingKind,
    ) -> QuarantineTransition {
        let uri = params.text_document.uri;
        let version = Some(params.text_document.version);
        let changes = params.content_changes;
        let change_limits = self.change_limits_for(&uri);
        let accepted_slots_full = self.accepted_slots_are_full(&uri);
        let new_uri_over_count = !self.documents.contains_key(&uri) && accepted_slots_full;

        if let Some(mut state) = self.documents.get_mut(&uri) {
            state.version = version;

            // Once one incremental range was rejected, the retained buffer is
            // no longer an authority for later range-relative edits: the
            // client may have applied the rejected notification. Stay
            // quarantined until a range-less replacement re-establishes the
            // complete current buffer, then apply only changes after that
            // replacement.
            if state
                .quarantine
                .as_ref()
                .is_some_and(|quarantine| quarantine.reason.is_buffer_authority_loss())
            {
                let Some(last_full_replacement) =
                    changes.iter().rposition(|change| change.range.is_none())
                else {
                    return QuarantineTransition::Unchanged;
                };
                let mut recovered = changes[last_full_replacement].text.clone();
                // The replacement is the recovered buffer, not a later change,
                // so an empty follow-up list would not consult max_document_bytes.
                if recovered.len() > change_limits.max_document_bytes
                    || accepted_slots_full
                    || apply_document_content_changes_within(
                        &mut recovered,
                        changes
                            .into_iter()
                            .skip(last_full_replacement + 1)
                            .collect(),
                        position_encoding,
                        change_limits,
                    )
                    .is_err()
                {
                    // Store-wide bytes are part of `change_limits`: a
                    // replacement that would exceed the retained-byte budget
                    // must not clear `buffer_authority_unknown`.
                    return QuarantineTransition::Unchanged;
                }
                state.text = recovered;
                // The range-less replacement re-established the complete
                // buffer, so the retained text is a synchronization
                // authority again and the ordinary staleness recomputation
                // applies (#1746).
                state.buffer_authority_unknown = false;
                state.store_limit_refused = false;
                return state.refresh_quarantine();
            }

            // When the store-wide byte headroom is tighter than the
            // per-notification limit, keep the changes so a refusal can be
            // attributed: if they would have applied under the ordinary
            // limits, the retained-text cap was the cause (#11666).
            let retry_changes = (change_limits.max_document_bytes
                < CONTENT_CHANGE_LIMITS.max_document_bytes)
                .then(|| changes.clone());
            if apply_document_content_changes_within(
                &mut state.text,
                changes,
                position_encoding,
                change_limits,
            )
            .is_err()
            {
                let refused_by_store_cap = retry_changes.is_some_and(|retry| {
                    let mut candidate = state.text.clone();
                    apply_document_content_changes_within(
                        &mut candidate,
                        retry,
                        position_encoding,
                        CONTENT_CHANGE_LIMITS,
                    )
                    .is_ok()
                });
                if refused_by_store_cap {
                    state.store_limit_refused = true;
                }
                return invalidate_incremental_document_state(&mut state);
            }
            return state.refresh_quarantine();
        }

        // didChange is valid only for an open document. Preserve the legacy
        // recovery for a range-less full replacement, but never invent a
        // base buffer for an incremental range when didOpen state is absent.
        let Some(last_full_replacement) = changes.iter().rposition(|change| change.range.is_none())
        else {
            return QuarantineTransition::Unchanged;
        };
        if new_uri_over_count {
            return self.insert_unknown_authority_document(uri, version);
        }
        let mut text = changes[last_full_replacement].text.clone();
        if text.len() > change_limits.max_document_bytes {
            return self.insert_unknown_authority_document(uri, version);
        }
        if apply_document_content_changes_within(
            &mut text,
            changes
                .into_iter()
                .skip(last_full_replacement + 1)
                .collect(),
            position_encoding,
            change_limits,
        )
        .is_err()
        {
            return QuarantineTransition::Unchanged;
        }
        let mut state = DocumentState::new(uri.clone(), version, text);
        let transition = state.refresh_quarantine();
        self.documents.insert(uri, state);
        transition
    }

    /// Fail closed when a didChange notification cannot be interpreted under
    /// the session's negotiated position encoding. The server must not guess
    /// an encoding and mutate retained text: the client may already have
    /// applied the change, so line identity is unknown until synchronization
    /// authority is re-established.
    pub(super) fn invalidate_change(&mut self, uri: &Uri, version: i32) -> QuarantineTransition {
        let Some(mut state) = self.state_for_uri_mut(uri) else {
            return QuarantineTransition::Unchanged;
        };
        state.version = Some(version);
        invalidate_incremental_document_state(&mut state)
    }

    /// Record a save: the didSave digest is the new saved-content identity
    /// (#2129), and the buffer now holds the persisted text when the client
    /// included it. The quarantine recomputation may lift the withdrawal
    /// when the buffer matches the analyzed saved content again. While the
    /// buffer is not a synchronization authority (#1746), a save without
    /// client text observes nothing: the caller could only offer a digest of
    /// the same disowned buffer, so neither identity is adopted and the
    /// fail-closed quarantine holds. Client-provided save text is itself the
    /// authoritative document content and restores authority.
    pub(super) fn save(
        &mut self,
        uri: &Uri,
        saved_digest: Option<String>,
        text: Option<String>,
    ) -> QuarantineTransition {
        let other_bytes = self.retained_bytes_except(uri);
        let max_bytes = self.limits.max_retained_document_bytes;
        let accepted_slots_full = self.accepted_slots_are_full(uri);
        let Some(mut state) = self.documents.get_mut(uri) else {
            return QuarantineTransition::Unchanged;
        };
        // A client save wrote the file, so it exists again.
        state.missing_on_disk = false;
        if !state.buffer_authority_unknown
            && text
                .as_ref()
                .is_some_and(|incoming| other_bytes.saturating_add(incoming.len()) > max_bytes)
        {
            // A healthy document's client save text is retained text too:
            // refuse it past the store-wide cap exactly as a full-replacement
            // didChange is refused, lose authority under the store-limit
            // reason and adopt neither the text nor its digest (#11666).
            state.store_limit_refused = true;
            return invalidate_incremental_document_state(&mut state);
        }
        if state.buffer_authority_unknown {
            if text.is_none() {
                return state.refresh_quarantine();
            }
            // Client-provided save text restores authority only when it fits
            // both store-wide budgets; otherwise the cap would be bypassed on
            // the same path that clears `buffer_authority_unknown`.
            if accepted_slots_full
                || text
                    .as_ref()
                    .is_some_and(|incoming| other_bytes.saturating_add(incoming.len()) > max_bytes)
            {
                return state.refresh_quarantine();
            }
            state.buffer_authority_unknown = false;
            state.store_limit_refused = false;
        }
        if let Some(digest) = saved_digest {
            state.saved_digest = Some(digest);
            state.saved_after_analysis = true;
        }
        if let Some(text) = text {
            state.text = text;
        }
        state.refresh_quarantine()
    }

    /// Prepare identities without changing document state. `.rs` paths use only raw
    /// bytes captured by this analysis, including cache hits. Missing or
    /// conflicting commitments cannot fall back to disk or didSave state.
    /// Other extensions retain their existing saved-content behavior; this
    /// carrier does not establish their consumed-input provenance, including
    /// non-`.rs` Rust-language buffers and uncaptured include inputs.
    /// Also return clean URIs that would enter quarantine under that identity.
    pub(super) fn pending_analyzed_digests(
        &self,
        root: &Path,
        consumed: &crate::analysis::consumed_source::ConsumedRustSources,
    ) -> (BTreeMap<Uri, Option<String>>, Vec<Uri>) {
        let mut digests = BTreeMap::new();
        let mut entered = Vec::new();
        // One projector per refresh: the root and each directory are
        // canonicalized once, not once per open document (#11763).
        let mut projector = super::uri::RelativeKeyProjector::new(root);
        for (uri, state) in &self.documents {
            let analyzed = if state
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
            {
                projector
                    .relative(uri)
                    .and_then(|relative| consumed.digest(&relative))
            } else {
                read_saved_digest(uri).or_else(|| state.saved_digest.clone())
            };
            if !state.is_quarantined() && state.staleness_for_analyzed(analyzed.as_ref()).is_some()
            {
                entered.push(uri.clone());
            }
            digests.insert(uri.clone(), analyzed);
        }
        (digests, entered)
    }

    /// Record that the committed refresh snapshot analyzed the given saved
    /// content of every open document (#1970). Called only from the snapshot
    /// commit path, so document identities advance exclusively with the
    /// committed snapshot — a superseded or failed transaction leaves them
    /// untouched. `analyzed` carries the pending identities computed at
    /// prepare time from the producer commitments for Rust (see
    /// `pending_analyzed_digests`); `pre_disclosed` lists URIs whose pending
    /// withdrawal was already disclosed during publication, so the new
    /// episode does not disclose a second time.
    pub(super) fn note_refresh_analyzed(
        &mut self,
        input_identity: Option<String>,
        analyzed: &BTreeMap<Uri, Option<String>>,
        pre_disclosed: &[Uri],
    ) -> QuarantineEdges {
        let mut edges = QuarantineEdges::default();
        self.documents.for_each_mut(|uri, state| {
            if let Some(digest) = analyzed.get(uri) {
                state.analyzed_saved_digest = digest.clone();
                state.saved_after_analysis = false;
            }
            state.analyzed_input_identity = input_identity.clone();
            match state.refresh_quarantine() {
                QuarantineTransition::Entered => {
                    if pre_disclosed.iter().any(|disclosed| disclosed == uri)
                        && let Some(quarantine) = state.quarantine.as_mut()
                    {
                        quarantine.withdrawal_disclosed = true;
                    }
                    edges.entered.push(uri.clone());
                }
                QuarantineTransition::Exited { was_disclosed } => {
                    edges.exited.push((uri.clone(), was_disclosed));
                }
                QuarantineTransition::ReasonChanged | QuarantineTransition::Unchanged => {}
            }
        });
        edges
    }

    pub(super) fn close(&mut self, params: DidCloseTextDocumentParams) {
        self.rust_index_keys.remove(&params.text_document.uri);
        self.documents.remove(&params.text_document.uri);
    }

    /// The single accessor for a document's state: the stored state, or, when
    /// an earlier refused URI could not be tracked, a synthetic unknown-
    /// authority state under `DocumentStoreLimitReached` for any URI without
    /// one. Every reader that treats absence as "not quarantined" must go
    /// through this (#11666).
    pub(super) fn state_or_untracked(
        &self,
        uri: &Uri,
    ) -> Option<std::borrow::Cow<'_, DocumentState>> {
        self.or_untracked(uri, self.state_for_uri(uri))
    }

    /// Exact matches need no index. On the first admitted alias miss, index
    /// the open documents once, retaining the first BTreeMap entry just as
    /// state_for_uri's ordered fallback does. The borrow pins this batch.
    pub(super) fn batch_state_lookup<'a>(
        &'a self,
    ) -> impl FnMut(&Uri) -> Option<std::borrow::Cow<'a, DocumentState>> {
        let mut aliases = None;
        move |uri| {
            let tracked = self.documents.get(uri).or_else(|| {
                let key = super::uri::file_uri_lookup_key(uri)?;
                let aliases = aliases.get_or_insert_with(|| {
                    let mut index = BTreeMap::new();
                    for (stored_uri, state) in &self.documents {
                        if let Some(key) = super::uri::file_uri_lookup_key(stored_uri) {
                            index.entry(key).or_insert(state);
                        }
                    }
                    index
                });
                aliases.get(&key).copied()
            });
            self.or_untracked(uri, tracked)
        }
    }

    fn or_untracked<'a>(
        &self,
        uri: &Uri,
        tracked: Option<&'a DocumentState>,
    ) -> Option<std::borrow::Cow<'a, DocumentState>> {
        if let Some(state) = tracked {
            return Some(std::borrow::Cow::Borrowed(state));
        }
        if !self.untracked_overflow {
            return None;
        }
        // Built directly: `DocumentState::new` reads and hashes the file,
        // which must not happen under the documents lock on a read path.
        let mut state = DocumentState {
            uri: uri.clone(),
            path: document_path(uri),
            version: None,
            text: String::new(),
            saved_digest: None,
            analyzed_saved_digest: None,
            analyzed_input_identity: None,
            buffer_authority_unknown: true,
            store_limit_refused: true,
            saved_after_analysis: false,
            missing_on_disk: false,
            quarantine: None,
        };
        state.refresh_quarantine();
        Some(std::borrow::Cow::Owned(state))
    }

    /// Shutdown only: the one point that ends untracked-overflow saturation.
    /// Neither closing documents nor a root transition does, because the
    /// untracked buffers may still be open in the client.
    pub(super) fn clear_untracked_overflow(&mut self) {
        self.untracked_overflow = false;
    }

    /// Look up a document by exact URI, tolerating spelling differences the
    /// same way the snapshot diagnostic lookups do.
    pub(super) fn state_for_uri(&self, uri: &Uri) -> Option<&DocumentState> {
        self.documents.get(uri).or_else(|| {
            self.documents
                .iter()
                .find(|(stored_uri, _)| file_uris_match(stored_uri, uri))
                .map(|(_, state)| state)
        })
    }

    pub(super) fn state_for_uri_mut(&mut self, uri: &Uri) -> Option<BudgetedDocumentMut<'_>> {
        if self.documents.contains_key(uri) {
            return self.documents.get_mut(uri);
        }
        let stored_uri = self
            .documents
            .keys()
            .find(|stored_uri| file_uris_match(stored_uri, uri))
            .cloned()?;
        self.documents.get_mut(&stored_uri)
    }
}

/// Project a document URI to the path used for display. A URI the shared
/// decoder (`lsp::uri::normalized_file_uri_path`) refuses has no local file
/// path, so the wire string is kept as display text.
///
/// Digest reads do not use this fallback. [`read_saved_digest`] reads only a
/// path [`path_from_file_uri`] admits. A refused URI, including one whose
/// path contains `..`, therefore has no saved-content bytes. On Unix the wire
/// string is a relative path, and a working directory that contains a
/// directory named `file:` would otherwise let `std::fs::read` follow `..`
/// out of that directory.
///
/// Containment is a separate check. `path_is_within_root` refuses a relative
/// candidate whose first component carries a URI scheme separator, so this
/// fallback cannot read as contained under the selected root. The fallback is
/// published in the MCP-visible `workspace_status` projection as a display
/// string. It does not reach code actions, apply-edit, or any spawned command
/// payload; those are built from admitted `file_uri_for_path` output.
fn document_path(uri: &Uri) -> PathBuf {
    path_from_file_uri(uri).unwrap_or_else(|| PathBuf::from(uri.as_str()))
}

/// Digest of the persisted bytes for an admitted local file URI.
/// `None` when the decoder refuses the URI, the admitted path is not a regular
/// file, or it cannot be read within the bound.
fn read_saved_digest(uri: &Uri) -> Option<String> {
    let path = path_from_file_uri(uri)?;
    read_saved_bytes(&path).map(|bytes| content_digest(&bytes))
}

/// A client names this path in `didOpen`, so it may be a device, FIFO or
/// huge file (`/dev/zero`, `/dev/stdin`). Read only a regular file, and no
/// more than one LSP message can carry: an open document never exceeds that.
pub(super) fn read_saved_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let limit = crate::lsp::transport_bounds::MAX_MESSAGE_BYTES as u64;
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub(super) fn format_duration(duration: Duration) -> String {
    if duration.as_secs() == 0 {
        return format!("{} ms", duration.as_millis());
    }
    if duration.as_secs() == 1 {
        return "1 second".to_string();
    }
    format!("{} seconds", duration.as_secs())
}

/// Timestamp slack for [`persisted_file_predates`]: a write within this
/// window of the analysis start may share a coarse filesystem timestamp tick
/// with it, so it is not treated as older (#18070).
const PERSISTED_PREDATES_SLACK: Duration = Duration::from_secs(2);

/// Whether the file at `path` was last written, changed and created clearly
/// before `analysis_started`, so an analysis that began then read its
/// current bytes. Unreadable metadata, a missing required timestamp, or a
/// timestamp within [`PERSISTED_PREDATES_SLACK`] of the start returns
/// `false`, the conservative answer (#18070).
pub(super) fn persisted_file_predates(path: &Path, analysis_started: SystemTime) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        match (
            u64::try_from(meta.ctime()),
            u32::try_from(meta.ctime_nsec()),
        ) {
            (Ok(secs), Ok(nanos)) => SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos)),
            _ => None,
        }
    };
    #[cfg(not(unix))]
    let changed = None;
    persisted_timestamps_predate(
        analysis_started,
        PersistedTimestamps {
            modified: meta.modified().ok(),
            changed,
            created: meta.created().ok(),
        },
    )
}

/// The persisted-file timestamps [`persisted_file_predates`] weighs.
#[derive(Clone, Copy, Debug)]
pub(super) struct PersistedTimestamps {
    /// Last write time. A copy or archive extraction can preserve it, so it
    /// is never enough alone.
    pub(super) modified: Option<SystemTime>,
    /// Inode change time (Unix). No writer can set it back, so a file put in
    /// place after the analysis started always shows it.
    pub(super) changed: Option<SystemTime>,
    /// Creation (birth) time where the platform reports it. On Windows,
    /// which has no change time in std, an ordinary copy keeps the source's
    /// write time but gets a new creation time. This is a best-effort
    /// heuristic there: a same-volume move, or a tool that copies creation
    /// times too, keeps both old timestamps and is not detected (#18070
    /// route (a), producer-captured bytes, would close that).
    pub(super) created: Option<SystemTime>,
}

/// The decision behind [`persisted_file_predates`]: the write time must
/// predate the analysis start, every reported change or creation time must
/// too, and at least one of those two must be reported, because a write
/// time alone can be preserved by a copy made after the analysis started.
pub(super) fn persisted_timestamps_predate(
    analysis_started: SystemTime,
    timestamps: PersistedTimestamps,
) -> bool {
    let predates = |instant: SystemTime| {
        analysis_started
            .duration_since(instant)
            .is_ok_and(|age| age > PERSISTED_PREDATES_SLACK)
    };
    let PersistedTimestamps {
        modified,
        changed,
        created,
    } = timestamps;
    modified.is_some_and(predates)
        && (changed.is_some() || created.is_some())
        && changed.is_none_or(predates)
        && created.is_none_or(predates)
}

#[cfg(test)]
mod tests;
