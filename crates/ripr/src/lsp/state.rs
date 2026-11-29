use super::capabilities::WorkspaceRootResolution;
use super::component_outcome::ComponentOutcome;
use super::gap_artifacts::{GapArtifactRejection, ValidatedGapArtifact};
use super::input_identity::LspAnalysisInputIdentity;
use super::uri::{
    RelativeKeyProjector, file_uri_is_lexically_non_rust, file_uri_relative_to_root,
    file_uris_match, path_from_file_uri,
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
        for advisory in advisories {
            if advisory.enabled {
                continue;
            }
            languages.push(UnavailableLanguage {
                language: advisory.language.clone(),
                file_count: advisory.file_count,
            });
            named_paths.extend(advisory.sample_paths.iter().cloned());
            if advisory.sample_paths.len() < advisory.file_count {
                incomplete_languages.push(advisory.language.clone());
            }
        }
        Self {
            named_paths,
            incomplete_languages,
            languages,
        }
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
        if self.buffer_authority_unknown {
            let was_quarantined = self.quarantine.is_some();
            let was_disclosed = self
                .quarantine
                .as_ref()
                .is_some_and(|quarantine| quarantine.withdrawal_disclosed);
            self.quarantine = Some(DocumentQuarantine {
                reason: self.authority_loss_reason(),
                withdrawal_disclosed: was_disclosed,
            });
            return if was_quarantined {
                QuarantineTransition::Unchanged
            } else {
                QuarantineTransition::Entered
            };
        }
        let mut next = self
            .staleness_for_analyzed(self.analyzed_saved_digest.as_ref())
            .map(|reason| DocumentQuarantine {
                reason,
                withdrawal_disclosed: false,
            });
        let was_disclosed = self
            .quarantine
            .as_ref()
            .is_some_and(|quarantine| quarantine.withdrawal_disclosed);
        // Staying quarantined is one episode even when the reason changes;
        // keep the disclosed marker so the withdrawal is disclosed at most
        // once per episode.
        if let (Some(_), Some(next_quarantine)) = (&self.quarantine, &mut next) {
            next_quarantine.withdrawal_disclosed = was_disclosed;
        }
        let prior_reason = self.quarantine.as_ref().map(|quarantine| quarantine.reason);
        self.quarantine = next;
        let reason = self.quarantine.as_ref().map(|quarantine| quarantine.reason);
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
    let was_disclosed = state
        .quarantine
        .as_ref()
        .is_some_and(|quarantine| quarantine.withdrawal_disclosed);
    // The retained buffer is no longer a synchronization authority (#1746):
    // later saves and refresh commits must not silently lift this quarantine
    // through the ordinary staleness recomputation.
    state.buffer_authority_unknown = true;
    state.quarantine = Some(DocumentQuarantine {
        reason: state.authority_loss_reason(),
        withdrawal_disclosed: was_disclosed,
    });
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
        let prefix = event.as_str().trim_end_matches('/');
        // Equivalent spellings of one file (`file://localhost/...`, percent
        // escapes) differ as raw strings, so the decoded paths are compared
        // too.
        let event_path = path_from_file_uri(event);
        self.rust_index_keys.retain(|uri, _| {
            let candidate = uri.as_str();
            let raw_below = candidate == prefix
                || candidate
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'));
            let path_below = match (&event_path, path_from_file_uri(uri)) {
                (Some(event_path), Some(path)) => path.starts_with(event_path),
                _ => false,
            };
            !(raw_below || path_below)
        });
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
        if let Some(state) = self.state_for_uri(uri) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp_server::ls_types::{Position, Range};

    fn digest_of(text: &str) -> String {
        content_digest(text.as_bytes())
    }

    fn clean_document_state(uri: &Uri, saved_text: &str) -> DocumentState {
        DocumentState {
            uri: uri.clone(),
            path: PathBuf::from("/workspace/src/lib.rs"),
            version: Some(1),
            text: saved_text.to_string(),
            saved_digest: Some(digest_of(saved_text)),
            analyzed_saved_digest: Some(digest_of(saved_text)),
            analyzed_input_identity: Some("input:test".to_string()),
            buffer_authority_unknown: false,
            store_limit_refused: false,
            saved_after_analysis: false,
            quarantine: None,
        }
    }

    #[test]
    fn config_pull_coordinator_coalesces_and_guards_epoch() {
        let pull = ConfigPullCoordinator::default();
        assert_eq!(pull.state(), ConfigPullState::NotApplicable);
        assert!(pull.begin_or_queue(), "first schedule claims the slot");
        assert!(pull.in_flight());
        assert!(!pull.begin_or_queue(), "second schedule only queues");
        assert!(pull.finish_cycle(), "queued re-pull runs once");
        assert!(!pull.finish_cycle(), "then the slot is released");
        assert!(!pull.in_flight());
        assert!(pull.begin_or_queue(), "slot is reusable after release");

        let epoch = pull.epoch();
        pull.bump_epoch();
        assert_ne!(pull.epoch(), epoch, "a bump invalidates in-flight epochs");

        assert_eq!(pull.scope_root(), None);
        pull.set_scope_root(PathBuf::from("/workspace"));
        assert_eq!(pull.scope_root(), Some(PathBuf::from("/workspace")));
        pull.set_state(ConfigPullState::Applied);
        assert_eq!(pull.state(), ConfigPullState::Applied);
    }

    #[test]
    fn analysis_failure_kinds_keep_stable_wire_names() {
        let cases = [
            (AnalysisFailureKind::AnalysisError, "analysis_error"),
            (AnalysisFailureKind::BaseUnresolvable, "base_unresolvable"),
            (AnalysisFailureKind::TaskFailure, "task_failure"),
            (AnalysisFailureKind::RootProjection, "root_projection"),
            (
                AnalysisFailureKind::SnapshotCommitFailure,
                "snapshot_commit_failure",
            ),
            (AnalysisFailureKind::ConfigInvalid, "config_invalid"),
            (AnalysisFailureKind::ConfigPullFailed, "config_pull_failed"),
            (
                AnalysisFailureKind::ConfigPullInvalid,
                "config_pull_invalid",
            ),
            (
                AnalysisFailureKind::SessionStateInconsistent,
                "session_state_inconsistent",
            ),
            (AnalysisFailureKind::DeadlineExceeded, "deadline_exceeded"),
        ];

        for (kind, expected) in cases {
            assert_eq!(kind.as_str(), expected);
        }
    }

    #[test]
    fn quarantine_ledger_owns_digests_and_disclosure_once() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let ledger = QuarantineLedger::default();
        if ledger.saved_content_digest_matches(&uri, "a") {
            return Err("unrecorded digest must not match".to_string());
        }
        ledger.record_saved_content_digest(&uri, "a".to_string(), 5);
        if !ledger.saved_content_digest_matches(&uri, "a")
            || ledger.saved_content_digest_matches(&uri, "b")
        {
            return Err("recorded digest must match only itself".to_string());
        }
        ledger.retain_covered_digests(4);
        if ledger.saved_content_digest_matches(&uri, "a") {
            return Err("digest above covered revision must be dropped".to_string());
        }
        ledger.record_saved_content_digest(&uri, "a".to_string(), 3);
        ledger.retain_covered_digests(4);
        if !ledger.saved_content_digest_matches(&uri, "a") {
            return Err("covered digest must be retained".to_string());
        }
        ledger.forget_saved_content_digest(&uri);
        if ledger.saved_content_digest_matches(&uri, "a") {
            return Err("closed document digest must be forgotten".to_string());
        }

        let mut state = clean_document_state(&uri, "fn saved() {}");
        if ledger.document_quarantine(&uri).is_some()
            || ledger.mark_withdrawal_disclosed(&uri).is_some()
        {
            return Err("unknown document is neither quarantined nor disclosable".to_string());
        }
        state.quarantine = Some(DocumentQuarantine {
            reason: DocumentStalenessReason::InvalidIncrementalChange,
            withdrawal_disclosed: false,
        });
        ledger
            .documents
            .lock()
            .map_err(|error| format!("documents lock poisoned: {error}"))?
            .documents
            .insert(uri.clone(), state);
        if ledger.document_quarantine(&uri).map(|(_, reason)| reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("quarantined document must report its reason".to_string());
        }
        if ledger.mark_withdrawal_disclosed(&uri).is_none()
            || ledger.mark_withdrawal_disclosed(&uri).is_some()
        {
            return Err("withdrawal must disclose exactly once per episode".to_string());
        }
        Ok(())
    }

    /// #15316: a buffer equal to the recorded saved content that the
    /// snapshot did not analyze is not a divergent unsaved buffer; saving
    /// again cannot restore it.
    #[test]
    fn saved_but_unanalyzed_buffer_names_the_saved_content_reason() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut state = clean_document_state(&uri, "fn analyzed() {}");
        state.text = "fn reverted() {}".to_string();
        if state.refresh_quarantine() != QuarantineTransition::Entered {
            return Err("a diverging buffer must enter quarantine".to_string());
        }
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
        {
            return Err("an unsaved buffer keeps the divergent-buffer reason".to_string());
        }
        // A digest seeded without a save (at open, or made stale by an
        // external rewrite) says nothing about which side is newer: the
        // divergent-buffer reason and its save route stay.
        state.saved_digest = Some(digest_of("fn reverted() {}"));
        state.refresh_quarantine();
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
        {
            return Err("an unsaved digest must keep the divergent-buffer reason".to_string());
        }
        state.saved_after_analysis = true;
        // The held quarantine's reason moves, so the client's marker must be
        // replaced even when diagnostic versions were not negotiated.
        let transition = state.refresh_quarantine();
        if transition != QuarantineTransition::ReasonChanged {
            return Err(format!(
                "a reason move inside a held quarantine must report ReasonChanged: {transition:?}"
            ));
        }
        if state.refresh_quarantine() != QuarantineTransition::Unchanged {
            return Err("recomputing an unchanged reason must stay Unchanged".to_string());
        }
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::SavedContentNotYetAnalyzed)
        {
            return Err(format!(
                "a saved, unanalyzed buffer must name the saved-content reason: {:?}",
                state.quarantine
            ));
        }
        Ok(())
    }

    #[test]
    fn quarantine_transitions_fold_into_one_net_edge() {
        use QuarantineTransition::{Entered, Exited, ReasonChanged, Unchanged};
        let exited = Exited {
            was_disclosed: true,
        };
        assert_eq!(Entered.then(Unchanged), Entered);
        assert_eq!(Entered.then(ReasonChanged), Entered);
        assert_eq!(Unchanged.then(Entered), Entered);
        assert_eq!(Unchanged.then(Unchanged), Unchanged);
        assert_eq!(Unchanged.then(ReasonChanged), ReasonChanged);
        assert_eq!(ReasonChanged.then(Unchanged), ReasonChanged);
        assert_eq!(Entered.then(exited), Unchanged);
        assert_eq!(Unchanged.then(exited), exited);
        assert_eq!(exited.then(Unchanged), exited);
        assert_eq!(exited.then(ReasonChanged), Entered);
    }

    #[test]
    fn quarantine_follows_buffer_against_analyzed_saved_content() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut state = clean_document_state(&uri, "fn saved() {}");
        if state.refresh_quarantine() != QuarantineTransition::Unchanged {
            return Err("clean buffer must not enter quarantine".to_string());
        }
        state.text = "fn dirty() {}".to_string();
        if state.refresh_quarantine() != QuarantineTransition::Entered {
            return Err("diverging buffer must enter quarantine".to_string());
        }
        let Some(quarantine) = state.quarantine.as_mut() else {
            return Err("expected quarantine marker".to_string());
        };
        if quarantine.reason != DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent {
            return Err("wrong staleness reason for a diverging buffer".to_string());
        }
        quarantine.withdrawal_disclosed = true;
        // Further edits keep one episode and its disclosed marker.
        state.text = "fn dirtier() {}".to_string();
        if state.refresh_quarantine() != QuarantineTransition::Unchanged {
            return Err("still-dirty buffer must stay in the same episode".to_string());
        }
        if !state
            .quarantine
            .as_ref()
            .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
        {
            return Err("disclosed marker must survive within an episode".to_string());
        }
        // Returning to the analyzed saved content lifts the quarantine.
        state.text = "fn saved() {}".to_string();
        if state.refresh_quarantine()
            != (QuarantineTransition::Exited {
                was_disclosed: true,
            })
        {
            return Err("matching buffer must lift the quarantine".to_string());
        }
        if state.is_quarantined() {
            return Err("quarantine marker must be cleared on lift".to_string());
        }
        Ok(())
    }

    #[test]
    fn quarantine_without_analyzed_saved_content_names_missing_baseline() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut state = clean_document_state(&uri, "fn saved() {}");
        state.analyzed_saved_digest = None;
        if state.refresh_quarantine() != QuarantineTransition::Entered {
            return Err("a missing analyzed baseline must quarantine".to_string());
        }
        let Some(quarantine) = &state.quarantine else {
            return Err("expected quarantine marker".to_string());
        };
        if quarantine.reason != DocumentStalenessReason::NoAnalyzedSavedContent {
            return Err("expected the no_analyzed_saved_content reason".to_string());
        }
        Ok(())
    }

    #[test]
    fn adopting_the_committed_digest_lifts_never_analyzed_quarantine_only_for_matching_bytes()
    -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        let mut state = clean_document_state(&uri, "fn saved() {}");
        state.analyzed_saved_digest = None;
        state.analyzed_input_identity = None;
        state.refresh_quarantine();
        store.documents.insert(uri.clone(), state);

        let other = digest_of("fn other() {}");
        if store.adopt_committed_identity(&uri, &other, Some("input:42".to_string())) {
            return Err("a digest the saved bytes do not carry must not be adopted".to_string());
        }
        let quarantined = store
            .state_for_uri(&uri)
            .is_some_and(DocumentState::is_quarantined);
        if !quarantined {
            return Err("a refused adoption must leave the quarantine".to_string());
        }

        // A buffer that diverges from the saved bytes the snapshot analyzed
        // stays quarantined even when the saved digest matches.
        if let Some(mut state) = store.documents.get_mut(&uri) {
            state.text = "fn edited() {}".to_string();
        }
        let saved = digest_of("fn saved() {}");
        if store.adopt_committed_identity(&uri, &saved, Some("input:42".to_string())) {
            return Err("a diverging buffer must not adopt the committed digest".to_string());
        }
        if let Some(mut state) = store.documents.get_mut(&uri) {
            state.text = "fn saved() {}".to_string();
        }
        if !store.adopt_committed_identity(&uri, &saved, Some("input:42".to_string())) {
            return Err("matching saved bytes must adopt the committed digest".to_string());
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("expected the document state".to_string());
        };
        if state.is_quarantined() || state.analyzed_input_identity.as_deref() != Some("input:42") {
            return Err("adoption must clear quarantine and record the input identity".to_string());
        }
        Ok(())
    }

    #[test]
    fn save_lifts_quarantine_when_buffer_matches_analyzed_saved_content() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        store
            .documents
            .insert(uri.clone(), clean_document_state(&uri, "fn saved() {}"));
        let transition = store.save(
            &uri,
            Some(digest_of("fn dirty() {}")),
            Some("fn dirty() {}".to_string()),
        );
        if transition != QuarantineTransition::Entered {
            return Err("saving divergent text must enter quarantine".to_string());
        }
        // Dedup-style save: the recorded saved digest is unchanged and the
        // buffer again matches the analyzed saved content, so the quarantine
        // lifts even though no refresh will run.
        let transition = store.save(
            &uri,
            Some(digest_of("fn saved() {}")),
            Some("fn saved() {}".to_string()),
        );
        if transition
            != (QuarantineTransition::Exited {
                was_disclosed: false,
            })
        {
            return Err("a buffer matching the analyzed saved content must lift".to_string());
        }
        Ok(())
    }

    #[test]
    fn note_refresh_analyzed_records_identities_and_edges() -> Result<(), String> {
        let clean_uri = test_uri("file:///workspace/src/clean.rs")?;
        let dirty_uri = test_uri("file:///workspace/src/dirty.rs")?;
        let lifted_uri = test_uri("file:///workspace/src/lifted.rs")?;
        let mut store = DocumentStore::default();
        let mut clean = clean_document_state(&clean_uri, "fn clean() {}");
        clean.analyzed_saved_digest = None;
        let mut dirty = clean_document_state(&dirty_uri, "fn saved() {}");
        dirty.text = "fn dirty() {}".to_string();
        let mut lifted = clean_document_state(&lifted_uri, "fn saved() {}");
        lifted.quarantine = Some(DocumentQuarantine {
            reason: DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent,
            withdrawal_disclosed: true,
        });
        store.documents.insert(clean_uri.clone(), clean);
        store.documents.insert(dirty_uri.clone(), dirty);
        store.documents.insert(lifted_uri.clone(), lifted);

        let analyzed = store
            .documents
            .iter()
            .map(|(uri, state)| (uri.clone(), state.saved_digest.clone()))
            .collect::<BTreeMap<_, _>>();
        let edges = store.note_refresh_analyzed(Some("input:42".to_string()), &analyzed, &[]);
        if edges.entered != vec![dirty_uri.clone()] {
            return Err(format!(
                "expected only the dirty document to enter quarantine: {:?}",
                edges.entered
            ));
        }
        if edges.exited != vec![(lifted_uri.clone(), true)] {
            return Err(format!(
                "expected the lifted document to exit with its disclosed marker: {:?}",
                edges.exited
            ));
        }
        let Some(dirty_state) = store.state_for_uri(&dirty_uri) else {
            return Err("missing dirty document state".to_string());
        };
        if dirty_state.analyzed_saved_digest != dirty_state.saved_digest {
            return Err("analyzed identity must track the saved identity".to_string());
        }
        if dirty_state.analyzed_input_identity.as_deref() != Some("input:42") {
            return Err("analyzed input identity must be recorded".to_string());
        }
        if store
            .state_for_uri(&lifted_uri)
            .is_some_and(|state| state.is_quarantined())
        {
            return Err("lifted document must be clean".to_string());
        }
        Ok(())
    }

    #[test]
    fn note_refresh_analyzed_marks_pre_disclosed_entries() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/dirty.rs")?;
        let mut store = DocumentStore::default();
        let mut state = clean_document_state(&uri, "fn saved() {}");
        state.analyzed_saved_digest = None;
        state.quarantine = None;
        state.text = "fn dirty() {}".to_string();
        let analyzed_digest = state.saved_digest.clone();
        store.documents.insert(uri.clone(), state);
        let analyzed = BTreeMap::from([(uri.clone(), analyzed_digest)]);

        // The pending withdrawal was disclosed during publication, so the
        // episode created at commit must not disclose a second time.
        let edges = store.note_refresh_analyzed(None, &analyzed, std::slice::from_ref(&uri));
        if edges.entered != vec![uri.clone()] {
            return Err(format!(
                "expected the document to enter quarantine: {:?}",
                edges.entered
            ));
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if !state
            .quarantine
            .as_ref()
            .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
        {
            return Err("pre-disclosed episode must keep the disclosed marker".to_string());
        }
        Ok(())
    }

    #[test]
    fn open_seeds_saved_identity_from_persisted_bytes() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ripr-state-open-seed-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
        let path = dir.join("lib.rs");
        std::fs::write(&path, "fn on_disk() {}").map_err(|err| format!("write failed: {err}"))?;
        let uri = crate::lsp::uri::file_uri_for_path(&path)
            .map_err(|err| format!("file URI failed: {err}"))?;
        let mut store = DocumentStore::default();
        let transition = store.open(DidOpenTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                uri.clone(),
                "rust".to_string(),
                1,
                "fn unsaved_buffer() {}".to_string(),
            ),
        });
        let result = (|| {
            if transition != QuarantineTransition::Entered {
                return Err("a divergent fresh buffer must enter quarantine".to_string());
            }
            let Some(state) = store.documents.get(&uri) else {
                return Err("missing opened document".to_string());
            };
            if state.saved_digest.as_deref() != Some(digest_of("fn on_disk() {}").as_str()) {
                return Err(
                    "saved identity must come from persisted bytes, not the didOpen text"
                        .to_string(),
                );
            }
            if state.saved_digest.as_deref() == Some(digest_of("fn unsaved_buffer() {}").as_str()) {
                return Err("saved identity must not be seeded from the didOpen text".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn incremental_content_changes_apply_in_wire_order_for_utf16() -> Result<(), String> {
        let mut text = "a🎉b\r\nsecond\n".to_string();
        let changes = vec![
            TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 1,
                    },
                    end: Position {
                        line: 0,
                        character: 3,
                    },
                }),
                range_length: None,
                text: "é".to_string(),
            },
            TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 1,
                        character: 0,
                    },
                    end: Position {
                        line: 1,
                        character: 6,
                    },
                }),
                range_length: None,
                text: "next".to_string(),
            },
        ];
        apply_document_content_changes(&mut text, changes, &PositionEncodingKind::UTF16)
            .map_err(|()| "incremental UTF-16 change unexpectedly failed".to_string())?;
        if text != "aéb\r\nnext\n" {
            return Err(format!("unexpected incremental result: {text:?}"));
        }
        Ok(())
    }

    #[test]
    fn incremental_positions_follow_the_negotiated_encoding() -> Result<(), String> {
        for (encoding, start, end) in [
            (PositionEncodingKind::UTF8, 1, 3),
            (PositionEncodingKind::UTF16, 1, 2),
            (PositionEncodingKind::UTF32, 1, 2),
        ] {
            let mut text = "aéb".to_string();
            apply_document_content_changes(
                &mut text,
                vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: start,
                        },
                        end: Position {
                            line: 0,
                            character: end,
                        },
                    }),
                    range_length: None,
                    text: "X".to_string(),
                }],
                &encoding,
            )
            .map_err(|()| format!("change failed for encoding {encoding:?}"))?;
            if text != "aXb" {
                return Err(format!("wrong result for encoding {encoding:?}: {text:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn incremental_positions_follow_lf_crlf_and_bare_cr_line_terminators() -> Result<(), String> {
        let edit = |text: &str, line: u32, character: u32| -> Result<String, String> {
            let mut buffer = text.to_string();
            let position = Position { line, character };
            apply_document_content_changes(
                &mut buffer,
                vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: position,
                        end: position,
                    }),
                    range_length: None,
                    text: "X".to_string(),
                }],
                &PositionEncodingKind::UTF16,
            )
            .map_err(|()| format!("edit at {line}:{character} of {text:?} was refused"))?;
            Ok(buffer)
        };
        // CRLF control: the CR stays outside the span, line 1 starts after LF.
        assert_eq!(edit("ab\r\ncd", 0, 2)?, "abX\r\ncd");
        assert_eq!(edit("ab\r\ncd", 1, 0)?, "ab\r\nXcd");
        // A bare CR ends a line, mid-buffer and at the end of the buffer.
        assert_eq!(edit("ab\rcd", 1, 1)?, "ab\rcXd");
        assert_eq!(edit("ab\r", 1, 0)?, "ab\rX");
        assert_eq!(edit("ab\r", 0, 2)?, "abX\r");
        // An offset past the line end clamps to the line end (LSP 3.17).
        assert_eq!(edit("ab\r", 0, 3)?, "abX\r");
        // A line past the final line defaults back to the document end.
        assert_eq!(edit("ab\r", 2, 0)?, "ab\rX");
        // An empty final line after CRLF, and mixed terminators in one buffer.
        assert_eq!(edit("ab\r\n", 1, 0)?, "ab\r\nX");
        assert_eq!(edit("a\nb\rc\r\nd", 3, 1)?, "a\nb\rc\r\ndX");
        assert_eq!(edit("a\nb\rc\r\nd", 2, 0)?, "a\nb\rXc\r\nd");
        Ok(())
    }

    #[test]
    fn incremental_change_rejects_mid_character_and_reversed_ranges() {
        let mut mid_surrogate = "a🎉b".to_string();
        let original = mid_surrogate.clone();
        let result = apply_document_content_changes(
            &mut mid_surrogate,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 2,
                    },
                    end: Position {
                        line: 0,
                        character: 3,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            &PositionEncodingKind::UTF16,
        );
        assert!(result.is_err());
        assert_eq!(mid_surrogate, original);

        let mut reversed = "abcd".to_string();
        let result = apply_document_content_changes(
            &mut reversed,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 3,
                    },
                    end: Position {
                        line: 0,
                        character: 1,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            &PositionEncodingKind::UTF16,
        );
        assert!(result.is_err());
        assert_eq!(reversed, "abcd");
    }

    fn ranged_insert(line: u32, character: u32, text: &str) -> TextDocumentContentChangeEvent {
        let at = Position { line, character };
        TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range { start: at, end: at }),
            range_length: None,
            text: text.to_string(),
        }
    }

    fn tiny_limits() -> ContentChangeLimits {
        ContentChangeLimits {
            max_changes: 3,
            max_document_bytes: 16,
            max_scan_bytes: 40,
        }
    }

    #[test]
    fn content_change_count_is_capped_and_refusal_leaves_the_buffer_untouched() {
        let encoding = PositionEncodingKind::UTF16;
        let within = vec![
            ranged_insert(0, 0, "a"),
            ranged_insert(0, 0, "b"),
            ranged_insert(0, 0, "c"),
        ];
        let mut text = "xy".to_string();
        assert!(
            apply_document_content_changes_within(&mut text, within, &encoding, tiny_limits())
                .is_ok()
        );
        assert_eq!(text, "cbaxy");

        let over = vec![
            ranged_insert(0, 0, "a"),
            ranged_insert(0, 0, "b"),
            ranged_insert(0, 0, "c"),
            ranged_insert(0, 0, "d"),
        ];
        let mut text = "xy".to_string();
        assert!(
            apply_document_content_changes_within(&mut text, over, &encoding, tiny_limits())
                .is_err()
        );
        assert_eq!(text, "xy");
    }

    #[test]
    fn retained_document_size_is_capped_for_replacement_and_growth() {
        let encoding = PositionEncodingKind::UTF16;
        let replace = |len: usize| TextDocumentContentChangeEvent {
            range: None,
            range_length: None,
            text: "a".repeat(len),
        };
        let mut text = String::new();
        assert!(
            apply_document_content_changes_within(
                &mut text,
                vec![replace(16)],
                &encoding,
                tiny_limits()
            )
            .is_ok()
        );
        assert_eq!(text.len(), 16);
        assert!(
            apply_document_content_changes_within(
                &mut text,
                vec![replace(17)],
                &encoding,
                tiny_limits()
            )
            .is_err()
        );
        assert_eq!(text.len(), 16);
        // Growth by a ranged insert past the cap is refused; shrinking is not.
        let limits = ContentChangeLimits {
            max_scan_bytes: 1_000,
            ..tiny_limits()
        };
        assert!(
            apply_document_content_changes_within(
                &mut text,
                vec![ranged_insert(0, 0, "b")],
                &encoding,
                limits
            )
            .is_err()
        );
        assert_eq!(text, "a".repeat(16));
        let shrink = TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 8,
                },
            }),
            range_length: None,
            text: "b".to_string(),
        };
        assert!(
            apply_document_content_changes_within(&mut text, vec![shrink], &encoding, limits)
                .is_ok()
        );
        assert_eq!(text, format!("b{}", "a".repeat(8)));
    }

    #[test]
    fn ranged_scan_work_is_budgeted_per_notification() {
        let encoding = PositionEncodingKind::UTF16;
        // Each ranged change on a 10-byte buffer is charged 20 scan bytes, so
        // a 40-byte budget admits two and refuses a third.
        let mut text = "0123456789".to_string();
        let two = vec![ranged_insert(0, 0, ""), ranged_insert(0, 0, "")];
        assert!(
            apply_document_content_changes_within(&mut text, two, &encoding, tiny_limits()).is_ok()
        );
        let three = vec![
            ranged_insert(0, 0, ""),
            ranged_insert(0, 0, ""),
            ranged_insert(0, 0, ""),
        ];
        assert!(
            apply_document_content_changes_within(&mut text, three, &encoding, tiny_limits())
                .is_err()
        );
        // Range-less replacements scan nothing, so they never spend budget.
        let replacements = (0..3)
            .map(|_| TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: "0123456789".to_string(),
            })
            .collect();
        assert!(
            apply_document_content_changes_within(
                &mut text,
                replacements,
                &encoding,
                tiny_limits()
            )
            .is_ok()
        );
    }

    #[test]
    fn production_limits_admit_an_ordinary_edit_and_refuse_the_stall_shape() {
        let encoding = PositionEncodingKind::UTF16;
        let mut text = "fn main() {}\n".repeat(1_000);
        assert!(
            apply_document_content_changes(
                &mut text,
                vec![ranged_insert(3, 0, "// x\n")],
                &encoding
            )
            .is_ok()
        );
        // The reported shape: a large newline-free buffer and a flood of
        // single-byte edits. It is refused before any scan.
        let mut big = "a".repeat(16 * 1024 * 1024);
        let flood: Vec<_> = (0..190_000).map(|_| ranged_insert(0, 0, "b")).collect();
        let started = std::time::Instant::now();
        assert!(apply_document_content_changes(&mut big, flood, &encoding).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(big.len(), 16 * 1024 * 1024);
        // Within the count cap the scan budget still stops a flood: a 16 MiB
        // buffer is charged 32 MiB per edit, so 8 fit and a 9th does not.
        let few: Vec<_> = (0..8).map(|_| ranged_insert(0, 0, "")).collect();
        assert!(apply_document_content_changes(&mut big, few, &encoding).is_ok());
        let many: Vec<_> = (0..9).map(|_| ranged_insert(0, 0, "")).collect();
        assert!(apply_document_content_changes(&mut big, many, &encoding).is_err());
    }

    /// Run explicitly to compare the real store admission path on the same
    /// host. Virtual URIs isolate budget work from filesystem and refresh work.
    #[test]
    #[ignore = "manual document admission throughput measurement"]
    fn document_budget_admission_measurement() -> Result<(), String> {
        for count in [4_000, 8_000, 20_000] {
            let mut store = DocumentStore::default();
            let started = std::time::Instant::now();
            for index in 0..count {
                let uri = test_uri(&format!("untitled:budget-{index}"))?;
                store.open(open_params(uri, "fn sample() {}"));
            }
            let elapsed = started.elapsed();
            assert_eq!(store.documents.len(), count);
            assert_eq!(
                store
                    .documents
                    .values()
                    .filter(|state| !DocumentStore::is_store_overflow_placeholder(state))
                    .count(),
                count.min(DOCUMENT_STORE_LIMITS.max_open_documents)
            );
            eprintln!(
                "document_budget_admission documents={count} wall_ms={}",
                elapsed.as_millis()
            );
        }
        Ok(())
    }

    /// The oracle intentionally recomputes from retained states, independent
    /// of incremental totals and the overflow helper used by production.
    fn assert_document_budget_matches_scan(store: &DocumentStore, absent: &Uri) {
        for uri in store.documents.keys().chain(std::iter::once(absent)) {
            let mut bytes = 0;
            let mut count = 0;
            for (stored, state) in &store.documents {
                if stored != uri {
                    bytes += state.text.len();
                    count += usize::from(!state.buffer_authority_unknown || !state.text.is_empty());
                }
            }
            assert_eq!(
                store.retained_bytes_except(uri),
                bytes,
                "bytes excluding {uri:?}"
            );
            assert_eq!(
                store.accepted_document_count_except(uri),
                count,
                "slots excluding {uri:?}"
            );
        }
    }

    #[test]
    fn document_budget_matches_scan_across_mutation_and_recovery() -> Result<(), String> {
        let mut store = DocumentStore::with_limits(DocumentStoreLimits {
            max_open_documents: 4,
            max_retained_document_bytes: 128,
            max_overflow_placeholders: 64,
        });
        let absent = test_uri("untitled:absent")?;
        // Deterministic varied interleavings exercise caps, placeholders, reopen,
        // close, accepted empty buffers, failed edits and both recovery paths.
        let mut seed = 13_u64;
        for step in 0..2_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let uri = test_uri(&format!("untitled:budget-{}", (seed >> 32) % 12))?;
            let text = "x".repeat(((seed >> 40) % 65) as usize);
            match (seed >> 48) % 7 {
                0 => {
                    store.open(open_params(uri, &text));
                }
                1 => {
                    store.close(close_params(uri));
                }
                2 => {
                    store.change(
                        full_replace_params(uri, step, &text),
                        &PositionEncodingKind::UTF16,
                    );
                }
                3 => {
                    store.save(&uri, Some(digest_of(&text)), Some(text));
                }
                4 => {
                    store.save(&uri, None, None);
                }
                5 => {
                    store.invalidate_change(&uri, step);
                }
                _ => {
                    // A valid replacement may change bytes before a subsequent
                    // invalid range fails. Accounting must cover this return too.
                    // A UTF-16 position inside the inserted surrogate pair is
                    // refused whatever the text; a line past the end is not.
                    let mut params = full_replace_params(uri, step, &text);
                    params
                        .content_changes
                        .push(ranged_insert(0, 0, "\u{1F389}"));
                    params.content_changes.push(ranged_insert(0, 1, "bad"));
                    store.change(params, &PositionEncodingKind::UTF16);
                }
            }
            assert_document_budget_matches_scan(&store, &absent);
        }
        Ok(())
    }

    #[test]
    fn document_budget_alias_invalidation_releases_an_empty_slot() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/empty.rs")?;
        let alias = test_uri("file://localhost/workspace/src/empty.rs")?;
        let other = test_uri("untitled:other")?;
        let absent = test_uri("untitled:absent")?;
        let mut store = DocumentStore::with_limits(DocumentStoreLimits {
            max_open_documents: 1,
            max_retained_document_bytes: 16,
            max_overflow_placeholders: 64,
        });
        store.open(open_params(uri.clone(), ""));
        store.open(open_params(other.clone(), "x"));
        assert_overflow_quarantined(&store, &other)?;
        // Exact URI differs; state_for_uri_mut must account for its alias hit.
        store.invalidate_change(&alias, 2);
        assert_document_budget_matches_scan(&store, &absent);
        store.change(
            full_replace_params(other.clone(), 3, "x"),
            &PositionEncodingKind::UTF16,
        );
        assert_accepted_text(&store, &other, "x")?;
        store.close(close_params(uri));
        store.close(close_params(other));
        assert_document_budget_matches_scan(&store, &absent);
        Ok(())
    }

    fn tiny_count_limits() -> DocumentStoreLimits {
        DocumentStoreLimits {
            max_open_documents: 2,
            max_retained_document_bytes: 1_024,
            max_overflow_placeholders: 64,
        }
    }

    fn tiny_byte_limits() -> DocumentStoreLimits {
        DocumentStoreLimits {
            max_open_documents: 8,
            max_retained_document_bytes: 16,
            max_overflow_placeholders: 64,
        }
    }

    fn open_params(uri: Uri, text: &str) -> DidOpenTextDocumentParams {
        DidOpenTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                uri,
                "rust".to_string(),
                1,
                text.to_string(),
            ),
        }
    }

    fn close_params(uri: Uri) -> DidCloseTextDocumentParams {
        DidCloseTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier::new(uri),
        }
    }

    fn full_replace_params(uri: Uri, version: i32, text: &str) -> DidChangeTextDocumentParams {
        DidChangeTextDocumentParams {
            text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                uri,
                version,
            },
            content_changes: vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: text.to_string(),
            }],
        }
    }

    fn assert_overflow_quarantined(store: &DocumentStore, uri: &Uri) -> Result<(), String> {
        let Some(state) = store.state_for_uri(uri) else {
            return Err(format!("overflow URI must stay in the store: {uri:?}"));
        };
        if !state.text.is_empty() {
            return Err(format!(
                "overflow document must retain empty text, got {:?}",
                state.text
            ));
        }
        if !state.buffer_authority_unknown {
            return Err("overflow document must pin buffer_authority_unknown".to_string());
        }
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::DocumentStoreLimitReached)
        {
            return Err("overflow document must use the document-store-limit quarantine".into());
        }
        Ok(())
    }

    fn assert_accepted_text(store: &DocumentStore, uri: &Uri, text: &str) -> Result<(), String> {
        let Some(state) = store.state_for_uri(uri) else {
            return Err(format!("accepted URI must stay in the store: {uri:?}"));
        };
        if state.text != text {
            return Err(format!(
                "accepted document must retain its text, got {:?}",
                state.text
            ));
        }
        if state.buffer_authority_unknown {
            return Err("accepted document must not pin buffer_authority_unknown".to_string());
        }
        if state.store_limit_refused
            || state
                .quarantine
                .as_ref()
                .is_some_and(|quarantine| quarantine.reason.is_buffer_authority_loss())
        {
            return Err("accepted document must not use an authority-loss quarantine".into());
        }
        Ok(())
    }

    fn reason_of(store: &DocumentStore, uri: &Uri) -> Option<DocumentStalenessReason> {
        store.state_for_uri(uri).and_then(|state| {
            state
                .quarantine
                .as_ref()
                .map(|quarantine| quarantine.reason)
        })
    }

    fn reversed_range_change(uri: Uri, version: i32) -> DidChangeTextDocumentParams {
        let mut params = full_replace_params(uri, version, "x");
        params.content_changes[0].range = Some(tower_lsp_server::ls_types::Range {
            start: Position {
                line: 0,
                character: 5,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        });
        params
    }

    #[test]
    fn store_limit_flag_clears_on_recovery_so_a_later_bad_edit_is_an_edit_failure()
    -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        let encoding = PositionEncodingKind::UTF16;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first, "fn a() {}"));
        store.open(open_params(second.clone(), "fn b() {}"));
        store.open(open_params(overflow.clone(), "fn overflow() {}"));
        if reason_of(&store, &overflow) != Some(DocumentStalenessReason::DocumentStoreLimitReached)
        {
            return Err("overflow placeholder must name the store limit".to_string());
        }
        store.close(close_params(second));
        store.change(
            full_replace_params(overflow.clone(), 2, "fn recovered() {}"),
            &encoding,
        );
        assert_accepted_text(&store, &overflow, "fn recovered() {}")?;
        store.change(reversed_range_change(overflow.clone(), 3), &encoding);
        if reason_of(&store, &overflow) != Some(DocumentStalenessReason::InvalidIncrementalChange) {
            return Err("a failed edit after recovery must report the edit failure".to_string());
        }
        Ok(())
    }

    #[test]
    fn existing_document_refused_at_the_byte_cap_names_the_store_limit() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/a.rs")?;
        let encoding = PositionEncodingKind::UTF16;
        let mut store = DocumentStore::with_limits(tiny_byte_limits());
        store.open(open_params(uri.clone(), "aaaaaaaa"));
        assert_accepted_text(&store, &uri, "aaaaaaaa")?;
        store.change(
            full_replace_params(uri.clone(), 2, "bbbbbbbbbbbbbbbbbbbbbbbb"),
            &encoding,
        );
        if reason_of(&store, &uri) != Some(DocumentStalenessReason::DocumentStoreLimitReached) {
            return Err("replacement past the retained-text cap must name the store limit".into());
        }
        // A genuinely bad edit under the same tight headroom stays an edit failure.
        let other = test_uri("file:///workspace/src/b.rs")?;
        store.open(open_params(other.clone(), "cc"));
        store.change(reversed_range_change(other.clone(), 2), &encoding);
        if reason_of(&store, &other) != Some(DocumentStalenessReason::InvalidIncrementalChange) {
            return Err("a rejected range must not be blamed on the store cap".into());
        }
        Ok(())
    }

    #[test]
    fn invalidating_an_overflow_placeholder_keeps_the_store_limit_reason() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first, "fn a() {}"));
        store.open(open_params(second, "fn b() {}"));
        store.open(open_params(overflow.clone(), "fn overflow() {}"));
        store.invalidate_change(&overflow, 2);
        assert_overflow_quarantined(&store, &overflow)?;
        if DocumentStalenessReason::DocumentStoreLimitReached.as_str()
            != "document_store_limit_reached"
        {
            return Err("store-limit reason id must stay stable".to_string());
        }
        Ok(())
    }

    #[test]
    fn open_document_count_cap_quarantines_the_overflow_uri() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first.clone(), "fn a() {}"));
        store.open(open_params(second.clone(), "fn b() {}"));
        store.open(open_params(overflow.clone(), "fn overflow() {}"));
        assert_accepted_text(&store, &first, "fn a() {}")?;
        assert_accepted_text(&store, &second, "fn b() {}")?;
        assert_overflow_quarantined(&store, &overflow)?;
        Ok(())
    }

    #[test]
    fn closing_a_document_frees_the_open_count_budget() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let third = test_uri("file:///workspace/src/c.rs")?;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first.clone(), "fn a() {}"));
        store.open(open_params(second.clone(), "fn b() {}"));
        store.open(open_params(third.clone(), "fn c() {}"));
        assert_overflow_quarantined(&store, &third)?;
        store.close(close_params(second.clone()));
        store.close(close_params(third.clone()));
        store.open(open_params(third.clone(), "fn c() {}"));
        assert_accepted_text(&store, &first, "fn a() {}")?;
        assert_accepted_text(&store, &third, "fn c() {}")?;
        if store.documents.contains_key(&second) {
            return Err("closed document must leave the store".to_string());
        }
        Ok(())
    }

    #[test]
    fn full_replacement_of_a_count_overflow_uri_stays_quarantined() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first.clone(), "fn a() {}"));
        store.open(open_params(second.clone(), "fn b() {}"));
        store.open(open_params(overflow.clone(), "fn overflow() {}"));
        assert_overflow_quarantined(&store, &overflow)?;
        let over_cap = store.change(
            full_replace_params(overflow.clone(), 2, "fn still_over() {}"),
            &PositionEncodingKind::UTF16,
        );
        if over_cap != QuarantineTransition::Unchanged {
            return Err("count-overflow full replacement must not restore authority".to_string());
        }
        assert_overflow_quarantined(&store, &overflow)?;
        store.close(close_params(second));
        let recovered = store.change(
            full_replace_params(overflow.clone(), 3, "fn recovered() {}"),
            &PositionEncodingKind::UTF16,
        );
        if recovered == QuarantineTransition::Unchanged
            && store
                .state_for_uri(&overflow)
                .is_some_and(|state| state.buffer_authority_unknown)
        {
            return Err(
                "closing an accepted document must free a slot for overflow recovery".into(),
            );
        }
        assert_accepted_text(&store, &overflow, "fn recovered() {}")?;
        Ok(())
    }

    #[test]
    fn reopening_an_existing_uri_at_the_count_cap_is_accepted() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let mut store = DocumentStore::with_limits(tiny_count_limits());
        store.open(open_params(first.clone(), "fn a() {}"));
        store.open(open_params(second.clone(), "fn b() {}"));
        store.open(open_params(first.clone(), "fn a_reopened() {}"));
        assert_accepted_text(&store, &first, "fn a_reopened() {}")?;
        assert_accepted_text(&store, &second, "fn b() {}")?;
        if store.documents.len() != 2 {
            return Err("reopen must replace the existing URI, not add a third".to_string());
        }
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        store.open(open_params(overflow.clone(), "fn overflow() {}"));
        store.open(open_params(overflow.clone(), "fn overflow_reopen() {}"));
        assert_overflow_quarantined(&store, &overflow)?;
        Ok(())
    }

    #[test]
    fn open_total_retained_bytes_are_capped_and_reopen_counts_the_delta() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let second = test_uri("file:///workspace/src/b.rs")?;
        let overflow = test_uri("file:///workspace/src/c.rs")?;
        let mut store = DocumentStore::with_limits(tiny_byte_limits());
        store.open(open_params(first.clone(), "aaaaaaaa"));
        store.open(open_params(second.clone(), "bbbbbbbb"));
        assert_accepted_text(&store, &first, "aaaaaaaa")?;
        assert_accepted_text(&store, &second, "bbbbbbbb")?;
        store.open(open_params(overflow.clone(), "c"));
        assert_overflow_quarantined(&store, &overflow)?;
        // Replacing first in place must count the delta (8 -> 8), not
        // 8 + 8 + 8, or the reopen would be falsely refused.
        store.open(open_params(first.clone(), "aaaaaaaa"));
        assert_accepted_text(&store, &first, "aaaaaaaa")?;
        Ok(())
    }

    #[test]
    fn full_replacement_over_the_store_byte_cap_stays_quarantined() -> Result<(), String> {
        let first = test_uri("file:///workspace/src/a.rs")?;
        let overflow = test_uri("file:///workspace/src/b.rs")?;
        let mut store = DocumentStore::with_limits(tiny_byte_limits());
        store.open(open_params(first.clone(), "aaaaaaaa"));
        store.open(open_params(overflow.clone(), "bbbbbbbbb"));
        assert_overflow_quarantined(&store, &overflow)?;
        let transition = store.change(
            full_replace_params(overflow.clone(), 2, "bbbbbbbbb"),
            &PositionEncodingKind::UTF16,
        );
        if transition != QuarantineTransition::Unchanged {
            return Err("over-cap full replacement must not lift overflow quarantine".to_string());
        }
        assert_overflow_quarantined(&store, &overflow)?;
        Ok(())
    }

    #[test]
    fn under_cap_open_retains_text_and_does_not_pin_invalid_change() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        store.open(open_params(uri.clone(), "fn main() {}"));
        assert_accepted_text(&store, &uri, "fn main() {}")?;
        Ok(())
    }

    #[test]
    fn incremental_change_list_is_transactional_on_late_rejection() {
        let mut text = "abcd".to_string();
        let result = apply_document_content_changes(
            &mut text,
            vec![
                TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    }),
                    range_length: None,
                    text: "A".to_string(),
                },
                TextDocumentContentChangeEvent {
                    // A reversed range: rejected after the first change applied.
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: 3,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    }),
                    range_length: None,
                    text: "X".to_string(),
                },
            ],
            &PositionEncodingKind::UTF16,
        );
        assert!(result.is_err());
        assert_eq!(text, "abcd");
    }

    #[test]
    fn invalid_incremental_change_enters_fail_closed_quarantine() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        store
            .documents
            .insert(uri.clone(), clean_document_state(&uri, "a🎉b"));
        let transition = store.change(
            DidChangeTextDocumentParams {
                text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 2,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: 2,
                        },
                        end: Position {
                            line: 0,
                            character: 3,
                        },
                    }),
                    range_length: None,
                    text: "X".to_string(),
                }],
            },
            &PositionEncodingKind::UTF16,
        );
        if transition != QuarantineTransition::Entered {
            return Err("an invalid incremental change must enter quarantine".to_string());
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if state.quarantine.as_ref().map(|q| q.reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("invalid incremental change must name its quarantine reason".to_string());
        }
        if state.text != "a🎉b" {
            return Err("a rejected incremental change must not corrupt retained text".to_string());
        }
        Ok(())
    }

    #[test]
    fn unavailable_position_encoding_invalidates_without_mutating_retained_text()
    -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        store
            .documents
            .insert(uri.clone(), clean_document_state(&uri, "aéb"));

        let transition = store.invalidate_change(&uri, 2);
        if transition != QuarantineTransition::Entered {
            return Err("uninterpretable didChange must enter quarantine".to_string());
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if state.version != Some(2) {
            return Err("uninterpretable didChange must still advance the observed version".into());
        }
        if state.text != "aéb" {
            return Err(
                "uninterpretable didChange must not guess an encoding or mutate text".into(),
            );
        }
        if state.quarantine.as_ref().map(|q| q.reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("uninterpretable didChange must use invalid-change quarantine".into());
        }
        Ok(())
    }

    #[test]
    fn invalid_incremental_state_requires_full_replacement_to_recover() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        let mut state = clean_document_state(&uri, "abcd");
        state.quarantine = Some(DocumentQuarantine {
            reason: DocumentStalenessReason::InvalidIncrementalChange,
            withdrawal_disclosed: true,
        });
        store.documents.insert(uri.clone(), state);

        let range_only = store.change(
            DidChangeTextDocumentParams {
                text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 3,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    }),
                    range_length: None,
                    text: "X".to_string(),
                }],
            },
            &PositionEncodingKind::UTF16,
        );
        if range_only != QuarantineTransition::Unchanged {
            return Err("range-only edit must not recover unknown buffer authority".to_string());
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if state.text != "abcd"
            || state.quarantine.as_ref().map(|q| q.reason)
                != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("range-only edit must preserve invalid-change quarantine".to_string());
        }

        let recovered = store.change(
            DidChangeTextDocumentParams {
                text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 4,
                },
                content_changes: vec![
                    TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: "wxyz".to_string(),
                    },
                    TextDocumentContentChangeEvent {
                        range: Some(tower_lsp_server::ls_types::Range {
                            start: Position {
                                line: 0,
                                character: 0,
                            },
                            end: Position {
                                line: 0,
                                character: 1,
                            },
                        }),
                        range_length: None,
                        text: "W".to_string(),
                    },
                ],
            },
            &PositionEncodingKind::UTF16,
        );
        if recovered != QuarantineTransition::ReasonChanged {
            // The document remains quarantined because the recovered buffer
            // still differs from the analyzed saved digest. What changes is
            // the reason: buffer authority is known again, so the episode
            // continues and only the marker text is replaced (#15316).
            return Err(format!(
                "recovery must continue the existing quarantine episode under a new reason: {recovered:?}"
            ));
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing recovered document state".to_string());
        };
        if state.text != "Wxyz" {
            return Err(format!(
                "full replacement did not recover buffer: {:?}",
                state.text
            ));
        }
        if state.quarantine.as_ref().map(|q| q.reason)
            != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
        {
            return Err(
                "full replacement must restore ordinary dirty-buffer quarantine".to_string(),
            );
        }
        if !state
            .quarantine
            .as_ref()
            .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
        {
            return Err(
                "recovery inside one quarantine episode must retain disclosure state".into(),
            );
        }
        Ok(())
    }

    #[test]
    fn save_without_client_text_during_unknown_buffer_authority_refuses_identity()
    -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        let mut state = clean_document_state(&uri, "fn saved() {}");
        state.quarantine = Some(DocumentQuarantine {
            reason: DocumentStalenessReason::InvalidIncrementalChange,
            withdrawal_disclosed: true,
        });
        state.buffer_authority_unknown = true;
        store.documents.insert(uri.clone(), state);

        // includeText: false: the caller can only offer a digest of the same
        // disowned buffer. The store must adopt neither identity and must not
        // let the recomputation lift the fail-closed quarantine (#1746).
        let transition = store.save(&uri, Some(digest_of("fn fabricated() {}")), None);
        if transition != QuarantineTransition::Unchanged {
            return Err("an unobserved save must not move the quarantine edges".to_string());
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if state.saved_digest.as_deref() != Some(digest_of("fn saved() {}").as_str()) {
            return Err("an unobserved save must not adopt a fabricated digest".to_string());
        }
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("unknown buffer authority must hold the quarantine".to_string());
        }

        // Client-provided save text is itself the authoritative document
        // content: it restores ordinary staleness semantics.
        let transition = store.save(
            &uri,
            Some(digest_of("fn saved() {}")),
            Some("fn saved() {}".to_string()),
        );
        if transition
            != (QuarantineTransition::Exited {
                was_disclosed: true,
            })
        {
            return Err("client save text must restore authority and end the episode".to_string());
        }
        Ok(())
    }

    #[test]
    fn refresh_commit_cannot_lift_unknown_buffer_authority_quarantine() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/lib.rs")?;
        let mut store = DocumentStore::default();
        let mut state = clean_document_state(&uri, "fn saved() {}");
        state.quarantine = Some(DocumentQuarantine {
            reason: DocumentStalenessReason::InvalidIncrementalChange,
            withdrawal_disclosed: true,
        });
        state.buffer_authority_unknown = true;
        store.documents.insert(uri.clone(), state);

        // The committed snapshot analyzed exactly the frozen buffer's bytes;
        // the ordinary recomputation would read that as clean and lift the
        // quarantine even though no full replacement ever re-established
        // buffer authority (#1746).
        let analyzed = store
            .documents
            .iter()
            .map(|(uri, state)| (uri.clone(), state.saved_digest.clone()))
            .collect::<BTreeMap<_, _>>();
        let edges = store.note_refresh_analyzed(Some("input:43".to_string()), &analyzed, &[]);
        if !edges.entered.is_empty() || !edges.exited.is_empty() {
            return Err(format!(
                "unknown buffer authority must hold the quarantine across a refresh commit: {edges:?}"
            ));
        }
        let Some(state) = store.state_for_uri(&uri) else {
            return Err("missing document state".to_string());
        };
        if state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
        {
            return Err("refresh commit must keep the invalid-change quarantine".to_string());
        }
        Ok(())
    }

    #[test]
    fn saved_digest_refuses_oversized_and_non_regular_paths() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ripr-state-saved-bound-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
        let result = (|| {
            let limit = crate::lsp::transport_bounds::MAX_MESSAGE_BYTES as u64;
            let at_limit = dir.join("at_limit.rs");
            std::fs::File::create(&at_limit)
                .and_then(|file| file.set_len(limit))
                .map_err(|err| format!("create at-limit file failed: {err}"))?;
            let at_limit_uri = crate::lsp::uri::file_uri_for_path(&at_limit)
                .map_err(|err| format!("file URI failed: {err}"))?;
            if read_saved_digest(&at_limit_uri).is_none() {
                return Err("a file within the message bound must still be digested".to_string());
            }
            // Sparse: a client-named multi-GB file must not be read whole.
            let oversized = dir.join("oversized.rs");
            std::fs::File::create(&oversized)
                .and_then(|file| file.set_len(limit + 1))
                .map_err(|err| format!("create oversized file failed: {err}"))?;
            let oversized_uri = crate::lsp::uri::file_uri_for_path(&oversized)
                .map_err(|err| format!("file URI failed: {err}"))?;
            if read_saved_digest(&oversized_uri).is_some() {
                return Err("a file larger than one LSP message must not be read".to_string());
            }
            let directory_uri = crate::lsp::uri::file_uri_for_path(&dir)
                .map_err(|err| format!("file URI failed: {err}"))?;
            if read_saved_digest(&directory_uri).is_some() {
                return Err("a directory has no saved digest".to_string());
            }
            #[cfg(target_os = "linux")]
            if read_saved_bytes(Path::new("/dev/zero")).is_some() {
                return Err("a device must not be read as saved content".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn parent_directory_uri_does_not_seed_saved_digest_from_traversed_bytes() -> Result<(), String>
    {
        let stamp = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("ripr-state-dotdot-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(dir.join("a"))
            .map_err(|err| format!("create temp dir failed: {err}"))?;
        std::fs::write(dir.join("secret.txt"), "secret-bytes")
            .map_err(|err| format!("write secret failed: {err}"))?;
        let keep_path = dir.join("a").join("keep.txt");
        std::fs::write(&keep_path, "keep-bytes")
            .map_err(|err| format!("write keep failed: {err}"))?;
        let keep_uri = crate::lsp::uri::file_uri_for_path(&keep_path)
            .map_err(|err| format!("keep URI failed: {err}"))?;
        // `%2e%2e` decodes to `..`. The `a` directory exists, so a decoder that
        // admits the segment lets `std::fs::read` resolve it to secret.txt.
        let display = dir.to_string_lossy().replace('\\', "/");
        let rooted = if display.starts_with('/') {
            display
        } else {
            format!("/{display}")
        };
        let traversal = format!("file://{rooted}/a/%2e%2e/secret.txt");
        let traversal_uri = test_uri(&traversal)?;
        let mut store = DocumentStore::default();
        store.open(DidOpenTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                keep_uri.clone(),
                "rust".to_string(),
                1,
                "client-keep".to_string(),
            ),
        });
        store.open(DidOpenTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                traversal_uri.clone(),
                "rust".to_string(),
                1,
                "client-secret".to_string(),
            ),
        });
        let result = (|| {
            let Some(keep) = store.documents.get(&keep_uri) else {
                return Err("missing admitted document".to_string());
            };
            if keep.saved_digest.as_deref() != Some(digest_of("keep-bytes").as_str()) {
                return Err(
                    "an admitted sibling must still seed its digest from its own bytes".to_string(),
                );
            }
            if path_from_file_uri(&traversal_uri).is_some() {
                return Err("parent-segment URI must not be admitted as a local path".to_string());
            }
            let Some(state) = store.documents.get(&traversal_uri) else {
                return Err("missing traversal document".to_string());
            };
            if state.saved_digest.is_some() {
                return Err(format!(
                    "refused parent-segment URI must not seed a saved digest: {:?}",
                    state.saved_digest
                ));
            }
            let (pending, _) = store.pending_analyzed_digests(&PathBuf::new(), &Default::default());
            if matches!(pending.get(&traversal_uri), Some(Some(_))) {
                return Err(
                    "pending analyzed digest must not read through a parent segment".to_string(),
                );
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// A refused `file:` URI is a relative path. On Unix, `file:/a/../../secret`
    /// resolves to `<cwd>/secret` when `<cwd>/file:/a` exists. The digest reads
    /// must not follow that fallback. The control read is the oracle: if it
    /// cannot see the secret, this test is blind rather than green.
    #[cfg(unix)]
    #[test]
    fn refused_parent_uri_is_not_read_from_a_file_scheme_cwd_directory() -> Result<(), String> {
        let cwd = std::env::current_dir().map_err(|err| format!("cwd failed: {err}"))?;
        let scheme_root = cwd.join("file:");
        let nested = scheme_root.join("a");
        let created_root = !scheme_root.exists();
        let created_nested = !nested.exists();
        let secret_name = format!("ripr-uri-cwd-secret-{}", std::process::id());
        let secret = cwd.join(&secret_name);
        let wire = format!("file:///a/../../{secret_name}");
        let prepared = (|| {
            std::fs::create_dir_all(&nested)
                .map_err(|err| format!("create file-scheme dir failed: {err}"))?;
            std::fs::write(&secret, "secret-bytes")
                .map_err(|err| format!("write secret failed: {err}"))?;
            Ok(())
        })();
        let result = prepared.and_then(|()| {
            let control = std::fs::read(PathBuf::from(&wire)).map_err(|err| {
                format!(
                    "cwd fixture must resolve the refused wire string, or the oracle is blind: {err}"
                )
            })?;
            if control != b"secret-bytes" {
                return Err("cwd fixture resolved a different file".to_string());
            }
            let uri = test_uri(&wire)?;
            if path_from_file_uri(&uri).is_some() {
                return Err("parent-segment URI must stay refused".to_string());
            }
            let mut store = DocumentStore::default();
            store.open(DidOpenTextDocumentParams {
                text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                    uri.clone(),
                    "rust".to_string(),
                    1,
                    "client-text".to_string(),
                ),
            });
            let Some(state) = store.documents.get(&uri) else {
                return Err("missing document".to_string());
            };
            if state.saved_digest.is_some() {
                return Err(format!(
                    "refused URI must not digest the cwd traversal target: {:?}",
                    state.saved_digest
                ));
            }
            let (pending, _) = store.pending_analyzed_digests(&PathBuf::new(), &Default::default());
            if matches!(pending.get(&uri), Some(Some(_))) {
                return Err("pending digest must not read the cwd traversal target".to_string());
            }
            Ok(())
        });
        let _ = std::fs::remove_file(&secret);
        if created_nested {
            let _ = std::fs::remove_dir_all(&nested);
        }
        if created_root {
            let _ = std::fs::remove_dir(&scheme_root);
        }
        result
    }

    #[test]
    fn rejected_uri_document_path_fallback_is_never_contained() -> Result<(), String> {
        // `document_path` keeps the wire string when the shared URI decoder
        // refuses the URI. That text is relative, so without the containment
        // guard it would join under any selected root and read as a workspace
        // file. #4060.
        let root = PathBuf::from("/workspace/ripr");
        for value in [
            "file://remote.example/workspace/ripr/src/lib.rs",
            "file://127.0.0.1/workspace/ripr/src/lib.rs",
            "file:////remote.example/share/workspace/ripr/src/lib.rs",
            "FILE://LOCALHOST/workspace/ripr/src/lib.rs?revision=1",
            "file:/workspace/ripr/src/lib.rs#symbol",
            "file:///a/../../etc/passwd",
            "file://localhost/tmp/%2e%2e/etc/passwd",
            "file:///workspace/src/../lib.rs",
        ] {
            let uri = test_uri(value)?;
            let fallback = document_path(&uri);
            if !fallback.is_relative() {
                return Err(format!("expected a relative fallback for {value}"));
            }
            if crate::lsp::uri::path_is_within_root(&root, &fallback) {
                return Err(format!(
                    "rejected-URI fallback must not read as contained: {value}"
                ));
            }
            if crate::lsp::uri::file_uri_is_within_root(&root, &uri) {
                return Err(format!("rejected URI must not be contained: {value}"));
            }
        }

        // The admitted spelling still yields a real absolute path that does
        // resolve under the same root, so the guard is not over-broad.
        let admitted = document_path(&test_uri("file:///workspace/ripr/src/lib.rs")?);
        if admitted.as_path() != std::path::Path::new("/workspace/ripr/src/lib.rs") {
            return Err(format!(
                "admitted URI must keep its local path: {admitted:?}"
            ));
        }
        if !crate::lsp::uri::path_is_within_root(&root, &admitted) {
            return Err("an admitted local path must stay contained".to_string());
        }
        Ok(())
    }

    #[test]
    fn analysis_health_run_status_preserves_limited_partial_scope() {
        // RIPR-PROP-0019 (#1999): a partial partition is a limited run
        // state; the DTO must not fall through to "full" (#2142 review).
        let health = AnalysisHealth {
            snapshot_id: Some("snap-1".to_string()),
            state: AnalysisAttemptState::Succeeded,
            snapshot_run_status: Some(crate::analysis::PartialDiffScope::RUN_STATUS.to_string()),
            ..AnalysisHealth::default()
        };
        assert_eq!(health.run_status(), "limited_partial_scope");
    }

    #[test]
    fn snapshot_consistency_counts_gap_record_diagnostics() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/pricing.rs")?;
        let mut diagnostics_by_uri = BTreeMap::new();
        diagnostics_by_uri.insert(uri, vec![gap_diagnostic()]);
        let snapshot = AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: None,
            mode: Mode::Draft,
            refresh: RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspDiagnosticProfile::Full,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: diagnostics_by_uri.into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        };

        if !snapshot.is_consistent() {
            return Err("gap diagnostics should count as explicit diagnostics".to_string());
        }
        Ok(())
    }

    #[test]
    fn snapshot_consistency_rejects_unknown_extra_diagnostic() -> Result<(), String> {
        let uri = test_uri("file:///workspace/src/pricing.rs")?;
        let mut diagnostics_by_uri = BTreeMap::new();
        diagnostics_by_uri.insert(uri, vec![plain_diagnostic()]);
        let snapshot = AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: None,
            mode: Mode::Draft,
            refresh: RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspDiagnosticProfile::Full,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: diagnostics_by_uri.into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        };

        if snapshot.is_consistent() {
            return Err(
                "plain diagnostics should still require matching source evidence".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn snapshot_consistency_counts_scope_guard_disclosures() -> Result<(), String> {
        // #2299 / #4325: the oversized-diff warning is a governed,
        // code-marked limited-run disclosure, so it is accounted without
        // findings, seams, or gap records. A lookalike with a different code
        // stays unaccounted.
        let uri = test_uri("file:///workspace/src/pricing.rs")?;
        let mut scope_guard = plain_diagnostic();
        scope_guard.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
            crate::lsp::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE.to_string(),
        ));
        let mut diagnostics_by_uri = BTreeMap::new();
        diagnostics_by_uri.insert(uri.clone(), vec![scope_guard]);
        let snapshot = AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: None,
            mode: Mode::Draft,
            refresh: RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspDiagnosticProfile::Full,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: diagnostics_by_uri.into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        };

        if !snapshot.is_consistent() {
            return Err("scope-guard disclosures should count as explicit diagnostics".to_string());
        }

        let mut lookalike = plain_diagnostic();
        lookalike.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
            "ripr-something-else".to_string(),
        ));
        let mut lookalike_by_uri = BTreeMap::new();
        lookalike_by_uri.insert(uri, vec![lookalike]);
        let lookalike_snapshot = AnalysisSnapshot {
            diagnostics_by_uri: lookalike_by_uri.into(),
            ..snapshot
        };

        if lookalike_snapshot.is_consistent() {
            return Err("a lookalike code must stay unaccounted".to_string());
        }
        Ok(())
    }

    fn preview_withheld_snapshot(code: &str) -> Result<AnalysisSnapshot, String> {
        let uri = test_uri("file:///workspace/src/pricing.py")?;
        let mut marker = plain_diagnostic();
        marker.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
            code.to_string(),
        ));
        let mut diagnostics_by_uri = BTreeMap::new();
        diagnostics_by_uri.insert(uri, vec![marker]);
        Ok(AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: None,
            mode: Mode::Draft,
            refresh: RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspDiagnosticProfile::Actionable,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: diagnostics_by_uri.into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        })
    }

    #[test]
    fn snapshot_consistency_counts_preview_withheld_marker() -> Result<(), String> {
        // #11296: the governed marker is accounted without a finding.
        let snapshot = preview_withheld_snapshot(
            crate::lsp::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE,
        )?;
        if !snapshot.is_consistent() {
            return Err("the preview-withheld marker should be accounted".to_string());
        }
        Ok(())
    }

    #[test]
    fn snapshot_consistency_rejects_preview_withheld_lookalike() -> Result<(), String> {
        let lookalike = preview_withheld_snapshot("ripr-diagnostic-preview-withheld-x")?;
        if lookalike.is_consistent() {
            return Err("a lookalike code must stay unaccounted".to_string());
        }
        Ok(())
    }

    fn gap_diagnostic() -> Diagnostic {
        let mut diagnostic = plain_diagnostic();
        diagnostic.data = Some(serde_json::json!({
            "source": "gap_decision_ledger",
            "gap_id": "gap:pr:pricing:threshold-boundary"
        }));
        diagnostic
    }

    fn plain_diagnostic() -> Diagnostic {
        Diagnostic {
            range: Range {
                start: Position {
                    line: 10,
                    character: 0,
                },
                end: Position {
                    line: 10,
                    character: 120,
                },
            },
            severity: None,
            code: None,
            code_description: None,
            source: Some("ripr".to_string()),
            message: "test diagnostic".to_string(),
            related_information: None,
            tags: None,
            data: None,
        }
    }

    fn test_uri(uri: &str) -> Result<Uri, String> {
        uri.parse::<Uri>()
            .map_err(|err| format!("failed to parse test URI: {err}"))
    }

    fn folder(uri: &str) -> Result<WorkspaceFolder, String> {
        Ok(WorkspaceFolder {
            uri: test_uri(uri)?,
            name: "test".to_string(),
        })
    }

    fn entry_paths(set: &WorkspaceFolderSet) -> Vec<PathBuf> {
        set.entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    #[test]
    fn workspace_folder_set_canonicalizes_order_and_duplicates() -> Result<(), String> {
        let first = WorkspaceFolderSet::from_folder_list(&[
            folder("file:///workspace/b")?,
            folder("file:///workspace/a")?,
            folder("file:///workspace/b")?,
        ])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        let second = WorkspaceFolderSet::from_folder_list(&[
            folder("file:///workspace/a")?,
            folder("file:///workspace/b")?,
        ])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if first != second {
            return Err(
                "an equivalent folder list in any order must canonicalize equal".to_string(),
            );
        }
        if entry_paths(&first) != vec![PathBuf::from("/workspace/a"), PathBuf::from("/workspace/b")]
        {
            return Err("entries must sort by normalized path".to_string());
        }
        if first.selection() != WorkspaceFolderSelection::AmbiguousFolders {
            return Err("two folders must read as ambiguous".to_string());
        }
        let empty = WorkspaceFolderSet::default();
        if empty.selection() != WorkspaceFolderSelection::NoFolders {
            return Err("an empty set must read as no_folders".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_rejects_invalid_file_uri() -> Result<(), String> {
        let rejection = WorkspaceFolderSet::from_folder_list(&[folder("https://example.test/x")?])
            .err()
            .ok_or_else(|| "a non-file URI must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::InvalidFileUri {
            return Err("expected the invalid_file_uri rejection kind".to_string());
        }
        if rejection.kind.as_str() != "invalid_file_uri" {
            return Err("unexpected rejection kind string".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_apply_event_validates_before_mutating() -> Result<(), String> {
        let mut set = WorkspaceFolderSet::from_folder_list(&[folder("file:///workspace/a")?])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        let epoch = set.folder_set_epoch();

        // Duplicate addition: already stored.
        let rejection = set
            .apply_event(&[folder("file:///workspace/a")?], &[])
            .err()
            .ok_or_else(|| "adding a stored folder must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::DuplicateAddition {
            return Err("expected duplicate_addition for a stored folder".to_string());
        }
        // Duplicate addition within one event.
        let rejection = set
            .apply_event(
                &[
                    folder("file:///workspace/b")?,
                    folder("file:///workspace/b")?,
                ],
                &[],
            )
            .err()
            .ok_or_else(|| "adding the same folder twice must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::DuplicateAddition {
            return Err("expected duplicate_addition within one event".to_string());
        }
        // Contradictory event.
        let rejection = set
            .apply_event(
                &[folder("file:///workspace/b")?],
                &[folder("file:///workspace/b")?],
            )
            .err()
            .ok_or_else(|| "add+remove of one folder must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::ContradictoryEvent {
            return Err("expected contradictory_event".to_string());
        }
        // Removal of an unknown folder.
        let rejection = set
            .apply_event(&[], &[folder("file:///workspace/b")?])
            .err()
            .ok_or_else(|| "removing an unknown folder must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::UnknownRemoval {
            return Err("expected unknown_removal".to_string());
        }
        // Every rejection left the set untouched: entries, epoch, and the
        // last applied event identity are unchanged.
        if set.entries().len() != 1
            || set.folder_set_epoch() != epoch
            || set.last_applied_event().is_some()
        {
            return Err("a rejected event must not mutate the stored set".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_rejects_membership_capacity_at_exact_limit_plus_one()
    -> Result<(), String> {
        let folders: Vec<WorkspaceFolder> = (0
            ..=super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES)
            .map(|index| folder(&format!("file:///workspace/f{index}")))
            .collect::<Result<Vec<_>, _>>()?;
        let rejection = WorkspaceFolderSet::from_folder_list(&folders)
            .err()
            .ok_or_else(|| "one over the entry limit must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
            return Err("expected membership_capacity_exceeded".to_string());
        }
        if rejection.detail.contains("file:///") {
            return Err("rejection detail must not echo folder URIs".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_apply_event_rejects_cumulative_growth() -> Result<(), String> {
        let limit = super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES;
        let mut set = WorkspaceFolderSet::default();
        for index in 0..limit {
            set.apply_event(&[folder(&format!("file:///workspace/f{index}"))?], &[])
                .map_err(|rejection| format!("unexpected rejection at {index}: {rejection:?}"))?;
        }
        if set.entries().len() != limit {
            return Err("exact limit must be retained".to_string());
        }
        let rejection = set
            .apply_event(&[folder("file:///workspace/extra")?], &[])
            .err()
            .ok_or_else(|| "cumulative growth past the cap must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
            return Err("expected membership_capacity_exceeded".to_string());
        }
        if set.entries().len() != limit {
            return Err("a rejected event must not mutate membership".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_removal_allows_addition_after_capacity_rejection() -> Result<(), String>
    {
        let limit = super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES;
        let mut set = WorkspaceFolderSet::default();
        for index in 0..limit {
            set.apply_event(&[folder(&format!("file:///workspace/f{index}"))?], &[])
                .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        }
        set.apply_event(&[folder("file:///workspace/extra")?], &[])
            .err()
            .ok_or_else(|| "expected capacity rejection".to_string())?;
        set.apply_event(&[], &[folder("file:///workspace/f0")?])
            .map_err(|rejection| format!("removal must succeed: {rejection:?}"))?;
        set.apply_event(&[folder("file:///workspace/recovered")?], &[])
            .map_err(|rejection| format!("addition after removal must succeed: {rejection:?}"))?;
        Ok(())
    }

    #[test]
    fn workspace_folder_set_rejects_oversized_single_uri() -> Result<(), String> {
        let long =
            "a".repeat(super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_URI_BYTES + 1);
        let rejection =
            WorkspaceFolderSet::from_folder_list(&[folder(&format!("file:///workspace/{long}"))?])
                .err()
                .ok_or_else(|| "oversized URI must be rejected".to_string())?;
        if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
            return Err("expected membership_capacity_exceeded for oversized URI".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_apply_event_tracks_epoch_and_event_identity() -> Result<(), String> {
        let mut set = WorkspaceFolderSet::default();
        // First folder after none: one content change, one applied event.
        let outcome = set
            .apply_event(&[folder("file:///workspace/a")?], &[])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if !outcome.changed || outcome.folder_set_epoch != 1 || outcome.event_id != 1 {
            return Err("the first addition must change the set exactly once".to_string());
        }
        if set.selection() != WorkspaceFolderSelection::SingleFolder
            || set.last_applied_event() != Some(1)
        {
            return Err("one stored folder must select as single_folder".to_string());
        }
        // An empty delta is accepted but changes nothing and bumps no epoch.
        let outcome = set
            .apply_event(&[], &[])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if outcome.changed || outcome.folder_set_epoch != 1 || outcome.event_id != 2 {
            return Err("an empty delta must be a recorded no-op".to_string());
        }
        if set.last_applied_event() != Some(2) {
            return Err("an accepted no-op event still advances the event identity".to_string());
        }
        // A direct switch in one event replaces the entries canonically.
        let outcome = set
            .apply_event(
                &[folder("file:///workspace/b")?],
                &[folder("file:///workspace/a")?],
            )
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if !outcome.changed
            || outcome.folder_set_epoch != 2
            || entry_paths(&set) != vec![PathBuf::from("/workspace/b")]
        {
            return Err("a one-event switch must replace the stored entries".to_string());
        }
        // A full-list reconciliation with an equivalent set is a no-op.
        let replaced = set
            .replace_from_folder_list(&[folder("file:///workspace/b")?])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if replaced || set.folder_set_epoch() != 2 {
            return Err("an equivalent reconciliation must not bump the epoch".to_string());
        }
        // A different reconciliation list replaces and bumps.
        let replaced = set
            .replace_from_folder_list(&[
                folder("file:///workspace/c")?,
                folder("file:///workspace/b")?,
            ])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if !replaced
            || set.folder_set_epoch() != 3
            || entry_paths(&set)
                != vec![PathBuf::from("/workspace/b"), PathBuf::from("/workspace/c")]
        {
            return Err("a changed reconciliation must replace canonically".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_folder_set_reconciliation_with_equivalent_uri_spelling_is_noop()
    -> Result<(), String> {
        // Identity is the normalized path, not the URI spelling
        // (RIPR-SPEC-0139): a reconciliation answer that re-sends the same
        // folder with a byte-different but path-equivalent URI spelling
        // (here: percent-encoded characters) is a no-op — no epoch bump, no
        // entry change, and the stored spelling is kept for display.
        let mut set = WorkspaceFolderSet::from_folder_list(&[folder("file:///workspace/ab")?])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if set
            .apply_event(&[folder("file:///workspace/cd")?], &[])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?
            .folder_set_epoch
            != 1
        {
            return Err("setup: the addition must bump the epoch once".to_string());
        }
        let replaced = set
            .replace_from_folder_list(&[
                folder("file:///workspace/%61%62")?,
                folder("file:///workspace/%63d")?,
            ])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
        if replaced || set.folder_set_epoch() != 1 {
            return Err("a path-equivalent respelling must not bump the epoch".to_string());
        }
        if entry_paths(&set)
            != vec![
                PathBuf::from("/workspace/ab"),
                PathBuf::from("/workspace/cd"),
            ]
        {
            return Err("a path-equivalent respelling must not change entries".to_string());
        }
        if set.entries().iter().any(|entry| entry.uri.contains('%')) {
            return Err("the stored URI spelling must be kept, not rewritten".to_string());
        }
        // The consistency check agrees: both spellings match the stored set.
        if !set.matches_folder_list_paths(&[
            folder("file:///workspace/%61%62")?,
            folder("file:///workspace/cd")?,
        ]) {
            return Err("path-equivalent spellings must be consistent".to_string());
        }
        if set.matches_folder_list_paths(&[folder("file:///workspace/ab")?]) {
            return Err("a smaller list must not be consistent".to_string());
        }
        if set.matches_folder_list_paths(&[folder("https://example.test/ab")?]) {
            return Err("an unparseable list must not be consistent".to_string());
        }
        Ok(())
    }

    /// The view of a run whose python adapter was not selected, beside a
    /// complete rust sibling. Built from the aggregate, as the producer does.
    fn python_unavailable_outcome() -> Result<LanguageCompletenessView, String> {
        use crate::analysis::language_outcome::{LanguageAggregate, LanguageAnalysisOutcomeV1};
        let mut aggregate = LanguageAggregate::new("full".to_string());
        aggregate.record(LanguageAnalysisOutcomeV1::not_selected(
            "python",
            1,
            "language not in the effective [languages].enabled set",
            "full",
        ));
        Ok(LanguageCompletenessView::from_aggregate(
            &aggregate.finish(),
        ))
    }

    #[test]
    fn unavailable_adapter_named_path_requires_matching_aggregate_row() -> Result<(), String> {
        let coverage = UnavailableAdapterCoverage {
            named_paths: vec!["zpy/pricing.py".to_string()],
            incomplete_languages: Vec::new(),
            ..Default::default()
        };
        let relative = Path::new("zpy/pricing.py");
        if coverage.not_enabled_language(relative, None).is_some() {
            return Err(
                "named paths without a matching aggregate row must not invent not_analyzed".into(),
            );
        }
        let outcome = python_unavailable_outcome()?;
        if coverage.not_enabled_language(relative, Some(&outcome)) != Some(LanguageId::Python) {
            return Err("a named changed python file must bind to python".into());
        }
        if coverage
            .not_enabled_language(Path::new("src/main.rs"), Some(&outcome))
            .is_some()
        {
            return Err("a rust sibling must not inherit the python limitation".into());
        }
        if coverage
            .not_enabled_language(Path::new("zpy/unchanged.py"), Some(&outcome))
            .is_some()
        {
            return Err("an unnamed python file must stay outside a complete listing".into());
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_named_path_matches_producer_literal_percent() -> Result<(), String> {
        let coverage =
            UnavailableAdapterCoverage::from_preview_advisories(&[PreviewLanguageAdvisory {
                language: "python".to_string(),
                file_count: 1,
                sample_paths: vec!["zpy/pricing_%.py".to_string()],
                javascript_file_count: 0,
                enabled: false,
                nested_packages: Vec::new(),
            }]);
        let outcome = python_unavailable_outcome()?;
        if coverage.not_enabled_language(Path::new("zpy/pricing_%.py"), Some(&outcome))
            != Some(LanguageId::Python)
        {
            return Err(
                "a producer-raw % in the sample path must still bind the opened document".into(),
            );
        }
        if coverage
            .not_enabled_language(Path::new("zpy/pricing_%25.py"), Some(&outcome))
            .is_some()
        {
            return Err("a distinct %25 filename must not match a literal-% sample".into());
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_incomplete_listing_fail_closes_by_language() -> Result<(), String> {
        let coverage = UnavailableAdapterCoverage {
            named_paths: vec!["zpy/a.py".to_string()],
            incomplete_languages: vec!["python".to_string()],
            ..Default::default()
        };
        let outcome = python_unavailable_outcome()?;
        if coverage.not_enabled_language(Path::new("zpy/b.py"), Some(&outcome))
            != Some(LanguageId::Python)
        {
            return Err("an incomplete listing must fail closed for other python files".into());
        }
        if coverage
            .not_enabled_language(Path::new("web/discount.ts"), Some(&outcome))
            .is_some()
        {
            return Err("an incomplete python listing must not cover typescript".into());
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_from_preview_advisories_skips_enabled_runs() {
        let coverage = UnavailableAdapterCoverage::from_preview_advisories(&[
            PreviewLanguageAdvisory {
                language: "python".to_string(),
                file_count: 1,
                sample_paths: vec!["zpy/pricing.py".to_string()],
                javascript_file_count: 0,
                enabled: false,
                nested_packages: Vec::new(),
            },
            PreviewLanguageAdvisory {
                language: "typescript".to_string(),
                file_count: 1,
                sample_paths: vec!["web/discount.ts".to_string()],
                javascript_file_count: 0,
                enabled: true,
                nested_packages: Vec::new(),
            },
        ]);
        assert_eq!(coverage.named_paths, vec!["zpy/pricing.py".to_string()]);
        assert!(coverage.incomplete_languages.is_empty());
        let incomplete =
            UnavailableAdapterCoverage::from_preview_advisories(&[PreviewLanguageAdvisory {
                language: "python".to_string(),
                file_count: 4,
                sample_paths: vec!["a.py".to_string(), "b.py".to_string(), "c.py".to_string()],
                javascript_file_count: 0,
                enabled: false,
                nested_packages: Vec::new(),
            }]);
        assert_eq!(incomplete.incomplete_languages, vec!["python".to_string()]);
    }

    #[test]
    fn unavailable_adapter_paths_eq_impl_matches_mixed_case_only_when_asked() -> Result<(), String>
    {
        let git = normalize_unavailable_adapter_path(Path::new("zpy/pricing.py"));
        let editor = normalize_unavailable_adapter_path(Path::new("ZPY/Pricing.py"));
        if git == editor {
            return Err("the mixed-case fixture must actually differ before matching".into());
        }
        if !unavailable_adapter_paths_eq_impl(&git, &editor, true) {
            return Err(
                "Windows named-path identity must treat Git casing and editor URI casing as the same file"
                    .into(),
            );
        }
        if unavailable_adapter_paths_eq_impl(&git, &editor, false) {
            return Err("Linux named-path identity must stay case-sensitive".into());
        }
        if !unavailable_adapter_paths_eq_impl(&git, &git, false)
            || !unavailable_adapter_paths_eq_impl(&git, &git, true)
        {
            return Err("an exact sample must match in both modes".into());
        }
        let other = normalize_unavailable_adapter_path(Path::new("zpy/helpers.py"));
        if unavailable_adapter_paths_eq_impl(&git, &other, true) {
            return Err("a distinct filename must not match even when ignoring ascii case".into());
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_named_path_mixed_case_follows_host_file_identity() -> Result<(), String>
    {
        let coverage = UnavailableAdapterCoverage {
            named_paths: vec!["zpy/pricing.py".to_string()],
            incomplete_languages: Vec::new(),
            ..Default::default()
        };
        let outcome = python_unavailable_outcome()?;
        let mixed = coverage.not_enabled_language(Path::new("ZPY/Pricing.py"), Some(&outcome));
        let expected =
            crate::output::path::host_paths_case_insensitive().then_some(LanguageId::Python);
        if mixed != expected {
            return Err(format!(
                "named-path mixed-case identity must follow host file identity, got {mixed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_paths_eq_impl_keeps_percent_and_case_distinct() -> Result<(), String> {
        let literal = normalize_unavailable_adapter_path(Path::new("zpy/pricing_%.py"));
        let encoded = normalize_unavailable_adapter_path(Path::new("zpy/pricing_%25.py"));
        if unavailable_adapter_paths_eq_impl(&literal, &encoded, true)
            || unavailable_adapter_paths_eq_impl(&literal, &encoded, false)
        {
            return Err("a literal % sample must not bind a distinct %25 filename".into());
        }
        let mixed_literal = normalize_unavailable_adapter_path(Path::new("ZPY/Pricing_%.py"));
        if !unavailable_adapter_paths_eq_impl(&literal, &mixed_literal, true) {
            return Err("Windows must still bind mixed-case names that contain a literal %".into());
        }
        Ok(())
    }

    #[test]
    fn route_unavailable_adapter_document_folds_extension_only_when_asked() -> Result<(), String> {
        let exact = Path::new("zpy/pricing.py");
        if route_unavailable_adapter_document_impl(exact, false) != Some(LanguageId::Python)
            || route_unavailable_adapter_document_impl(exact, true) != Some(LanguageId::Python)
        {
            return Err("an exact lowercase extension must route in both modes".into());
        }
        let upper = Path::new("ZPY/Pricing.PY");
        if crate::analysis::route(upper).is_some() {
            return Err("the shared router must stay case-sensitive so this gap is real".into());
        }
        if route_unavailable_adapter_document_impl(upper, false).is_some() {
            return Err("Linux must not route an uppercase extension".into());
        }
        if route_unavailable_adapter_document_impl(upper, true) != Some(LanguageId::Python) {
            return Err("Windows must route an uppercase extension after ASCII fold".into());
        }
        if route_unavailable_adapter_document_impl(Path::new("notes.TXT"), true).is_some() {
            return Err("folding must not invent a language for an unrelated extension".into());
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_named_path_uppercase_extension_follows_host() -> Result<(), String> {
        let coverage = UnavailableAdapterCoverage {
            named_paths: vec!["zpy/pricing.py".to_string()],
            incomplete_languages: Vec::new(),
            ..Default::default()
        };
        let outcome = python_unavailable_outcome()?;
        let mixed = coverage.not_enabled_language(Path::new("ZPY/Pricing.PY"), Some(&outcome));
        let expected =
            crate::output::path::host_paths_case_insensitive().then_some(LanguageId::Python);
        if mixed != expected {
            return Err(format!(
                "uppercase-extension identity must follow host file identity, got {mixed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn unavailable_adapter_language_follows_the_aggregate_row_not_limitation_text()
    -> Result<(), String> {
        use crate::analysis::LanguageRunStatus;
        use crate::analysis::language_outcome::{LanguageAggregate, LanguageAnalysisOutcomeV1};
        let view_of = |children: Vec<LanguageAnalysisOutcomeV1>| {
            let mut aggregate = LanguageAggregate::new("full".to_string());
            for child in children {
                aggregate.record(child);
            }
            LanguageCompletenessView::from_aggregate(&aggregate.finish())
        };
        let not_selected = |label: &str| {
            LanguageAnalysisOutcomeV1::not_selected(
                label,
                1,
                "language not in the effective [languages].enabled set",
                "full",
            )
        };
        let coverage = UnavailableAdapterCoverage {
            named_paths: vec![
                "zpy/a.py".to_string(),
                "web/a.js".to_string(),
                "lib/A.pl".to_string(),
            ],
            ..Default::default()
        };
        // (case, view, document, expected language). Expectations are
        // literal and independent of the view code under test.
        let cases: Vec<(
            &str,
            Option<LanguageCompletenessView>,
            &str,
            Option<LanguageId>,
        )> = vec![
            (
                "python not selected",
                Some(view_of(vec![not_selected("python")])),
                "zpy/a.py",
                Some(LanguageId::Python),
            ),
            (
                "javascript alone not selected; the router sends .js to typescript",
                Some(view_of(vec![not_selected("javascript")])),
                "web/a.js",
                Some(LanguageId::TypeScript),
            ),
            (
                "perl adapter error beside its not-selected row",
                Some(view_of(vec![
                    LanguageAnalysisOutcomeV1::from_diff_err(
                        LanguageId::Perl,
                        "boom".to_string(),
                        LanguageRunStatus::Unavailable,
                        "full",
                    ),
                    not_selected("perl"),
                ])),
                "lib/A.pl",
                Some(LanguageId::Perl),
            ),
            (
                "python adapter failed, not unselected",
                Some(view_of(vec![LanguageAnalysisOutcomeV1::from_diff_err(
                    LanguageId::Python,
                    "boom".to_string(),
                    LanguageRunStatus::Failed,
                    "full",
                )])),
                "zpy/a.py",
                None,
            ),
            (
                "sibling language not selected",
                Some(view_of(vec![not_selected("typescript")])),
                "zpy/a.py",
                None,
            ),
            ("no view", None, "zpy/a.py", None),
        ];
        for (case, view, document, expected) in cases {
            let actual = coverage.not_enabled_language(Path::new(document), view.as_ref());
            if actual != expected {
                return Err(format!("{case}: expected {expected:?}, got {actual:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn root_authority_from_resolution_selects_only_an_absolute_directory() {
        let dir = std::env::temp_dir();
        let selected =
            WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(dir.clone()));
        assert_eq!(selected.state, WorkspaceRootState::SelectedSingleRoot);
        assert_eq!(selected.effective_root, Some(dir.clone()));

        let relative = WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(
            PathBuf::from("relative/root"),
        ));
        assert_eq!(relative.state, WorkspaceRootState::RootUnavailable);
        assert!(relative.effective_root.is_none());

        let missing = WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(
            dir.join("ripr-state-missing-root-3020"),
        ));
        assert_eq!(missing.state, WorkspaceRootState::RootUnavailable);
        assert!(!missing.allows_analysis());
    }

    #[test]
    fn root_authority_from_resolution_keeps_ambiguity_only_for_valid_candidates() {
        let dir = std::env::temp_dir();
        let ambiguous =
            WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Ambiguous(vec![
                dir.clone(),
                dir.clone(),
            ]));
        assert_eq!(ambiguous.state, WorkspaceRootState::WorkspaceAmbiguous);
        assert_eq!(ambiguous.candidate_roots.len(), 2);

        let invalid =
            WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Ambiguous(vec![
                dir,
                PathBuf::from("relative"),
            ]));
        assert_eq!(invalid.state, WorkspaceRootState::RootUnavailable);
        assert!(invalid.candidate_roots.is_empty());

        let unavailable = WorkspaceRootAuthority::from_resolution(
            WorkspaceRootResolution::Unavailable("no folders".to_string()),
        );
        assert_eq!(unavailable.detail.as_deref(), Some("no folders"));
    }

    /// Overlong LSP character offsets clamp to the line end for every negotiated
    /// encoding (#7316). Mid-character positions stay refused.
    #[test]
    fn overlong_incremental_character_offsets_clamp_to_line_end() -> Result<(), String> {
        let line = "abc";
        let past_end = 99u32;

        for encoding in [
            PositionEncodingKind::UTF8,
            PositionEncodingKind::UTF16,
            PositionEncodingKind::UTF32,
        ] {
            let end_units = if encoding == PositionEncodingKind::UTF8 {
                line.len() as u32
            } else if encoding == PositionEncodingKind::UTF16 {
                line.chars().map(|c| c.len_utf16()).sum::<usize>() as u32
            } else {
                line.chars().count() as u32
            };

            let apply_range = |start: u32, end: u32, insert: &str| -> Result<String, String> {
                let mut buffer = line.to_string();
                apply_document_content_changes(
                    &mut buffer,
                    vec![TextDocumentContentChangeEvent {
                        range: Some(tower_lsp_server::ls_types::Range {
                            start: Position {
                                line: 0,
                                character: start,
                            },
                            end: Position {
                                line: 0,
                                character: end,
                            },
                        }),
                        range_length: None,
                        text: insert.to_string(),
                    }],
                    &encoding,
                )
                .map_err(|()| format!("refused for {encoding:?} range {start}..{end}"))?;
                Ok(buffer)
            };

            // Overlong start only: insert at line end.
            assert_eq!(
                apply_range(past_end, end_units, "X")?,
                "abcX",
                "overlong start, {encoding:?}"
            );
            // Overlong end only: replace suffix from true start to clamped end.
            assert_eq!(
                apply_range(1, past_end, "X")?,
                "aX",
                "overlong end, {encoding:?}"
            );
            // Both overlong: zero-width insert at line end.
            assert_eq!(
                apply_range(past_end, past_end, "X")?,
                "abcX",
                "both overlong, {encoding:?}"
            );
        }

        // Mid-surrogate (UTF-16 code unit inside emoji) is still refused.
        let mut emoji = "a🎉b".to_string();
        let original = emoji.clone();
        let mid = apply_document_content_changes(
            &mut emoji,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 2,
                    },
                    end: Position {
                        line: 0,
                        character: 3,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            &PositionEncodingKind::UTF16,
        );
        assert!(mid.is_err());
        assert_eq!(emoji, original);

        Ok(())
    }

    /// A line past the document's last line defaults back to the document end,
    /// as an overlong character defaults back to the line end. A client that
    /// appends below the last line must not quarantine the document.
    #[test]
    fn incremental_line_past_end_clamps_to_document_end() -> Result<(), String> {
        let apply = |text: &str,
                     start: (u32, u32),
                     end: (u32, u32),
                     insert: &str,
                     encoding: &PositionEncodingKind|
         -> Result<String, String> {
            let mut buffer = text.to_string();
            apply_document_content_changes(
                &mut buffer,
                vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: start.0,
                            character: start.1,
                        },
                        end: Position {
                            line: end.0,
                            character: end.1,
                        },
                    }),
                    range_length: None,
                    text: insert.to_string(),
                }],
                encoding,
            )
            .map_err(|()| format!("refused {start:?}..{end:?} on {text:?}"))?;
            Ok(buffer)
        };

        // Eleven lines ending in a newline; line 14 lies past the final line.
        let eleven: String = (0..11).map(|n| format!("// line {n}\n")).collect();
        for encoding in [
            PositionEncodingKind::UTF8,
            PositionEncodingKind::UTF16,
            PositionEncodingKind::UTF32,
        ] {
            assert_eq!(
                apply(&eleven, (14, 0), (14, 0), "// tail\n", &encoding)?,
                format!("{eleven}// tail\n"),
                "append past the last line, {encoding:?}"
            );
            // Past-end end with an in-document start replaces the suffix.
            assert_eq!(
                apply("ab\ncd", (1, 1), (9, 4), "X", &encoding)?,
                "ab\ncX",
                "past-end end, {encoding:?}"
            );
        }
        // Without a trailing terminator the clamp lands after the last
        // character, not at the start of a phantom line.
        assert_eq!(
            apply("abc", (9, 0), (9, 0), "X", &PositionEncodingKind::UTF16)?,
            "abcX"
        );
        // A past-end start with an in-document end is reversed and refused.
        let reversed = apply("ab\ncd", (9, 0), (0, 1), "X", &PositionEncodingKind::UTF16);
        assert!(reversed.is_err(), "reversed range applied: {reversed:?}");
        // The line clamp does not relax mid-surrogate refusal on a real line.
        let mid_surrogate = apply(
            "a\u{1F389}b",
            (0, 2),
            (5, 0),
            "X",
            &PositionEncodingKind::UTF16,
        );
        assert!(
            mid_surrogate.is_err(),
            "mid-surrogate start applied: {mid_surrogate:?}"
        );
        Ok(())
    }
}
