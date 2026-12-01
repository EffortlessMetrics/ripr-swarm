//! Internal repository observation and edit-cage evaluation for a future
//! durable `RepairAttempt`.
//!
//! This slice captures a bounded Git/worktree baseline and feeds its derived
//! delta into the pure verdict kernel. Binding that evidence into the durable
//! attempt manifest remains a separate #2927/#3163 slice.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Producer-neutral inline test-module region cage (#4783), bound to the
/// repair attempt for a production Rust target (#5210).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the explicit-module capture API and authority fields beyond the attempt binding are exercised by tests only"
    )
)]
pub(crate) mod inline_test_region;

/// Pure-insertion content cage for external Rust test-surface files (#8710).
pub(crate) mod external_test_file_region;

#[cfg(test)]
mod binding_omission_tests;

#[cfg(kani)]
#[path = "kani_proofs.rs"]
mod kani_proofs;

const MAX_CAPTURE_PATHS: usize = 10_000;
pub(crate) const MAX_CAPTURE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CAPTURE_TOTAL_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CAPTURE_TOTAL_WORK_BYTES: u64 = 384 * 1024 * 1024;
const IGNORED_FILE_SAMPLE_BYTES: u64 = 4 * 1024;

/// Opt-in stderr trace switch for repair-attempt persist latency (#6897):
/// before-phase baseline capture and attempt publication, plus the
/// after-phase state recapture (`reevaluate_*` spans). Presence enables
/// tracing; the value is never read. Mirrors the
/// `RIPR_REPO_EXPOSURE_LATENCY_TRACE` contract: unset means nothing is
/// printed, so default stdout and default stderr are unchanged.
pub(crate) const PERSIST_LATENCY_TRACE_ENV: &str = "RIPR_PERSIST_LATENCY_TRACE";

/// Whether the persist-latency trace family is enabled for this process.
pub(crate) fn persist_latency_trace_enabled() -> bool {
    std::env::var_os(PERSIST_LATENCY_TRACE_ENV).is_some()
}

/// Emit one wall-clock persist-phase line. The single owner of that line
/// shape for every persist span, so a new span cannot invent a parallel
/// spelling. Spans trace completed work only: a span that errors returns
/// before its line, so every printed line is a measurement, not an attempt.
pub(crate) fn trace_persist_latency(phase: &str, duration: Duration) {
    if persist_latency_trace_enabled() {
        eprintln!("{}", persist_latency_trace_line(phase, duration));
    }
}

/// The wall-clock persist-phase line. Crate visible so a consumer's test
/// can assert the exact wire shape without reading stderr.
pub(crate) fn persist_latency_trace_line(phase: &str, duration: Duration) -> String {
    format!(
        "ripr_persist_latency phase={phase} status=ok duration_ms={}",
        duration.as_millis()
    )
}

/// Which repair-loop operation a repository-state capture serves. The
/// persist-latency trace prefixes capture spans with the operation, so an
/// after-phase recapture never reads as baseline work when stderr is
/// aggregated by phase (#6917).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CaptureTraceLabel {
    /// Before-phase baseline recording (`baseline_*` spans).
    Baseline,
    /// After-phase state recapture for edit evaluation (`reevaluate_*`
    /// spans).
    Reevaluation,
}

impl CaptureTraceLabel {
    fn as_str(self) -> &'static str {
        match self {
            CaptureTraceLabel::Baseline => "baseline",
            CaptureTraceLabel::Reevaluation => "reevaluate",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttemptPathChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AttemptPathChangeWire")]
pub(crate) struct AttemptPathChange {
    path: PathBuf,
    kind: AttemptPathChangeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_path: Option<PathBuf>,
    /// The observed post-change index and worktree identity. The verdict is
    /// path-oriented, but currentness must also notice later byte changes to
    /// a path already present in the delta.
    #[serde(skip_serializing_if = "Option::is_none")]
    after_state: Option<RepositoryPathState>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttemptPathChangeWire {
    path: PathBuf,
    kind: AttemptPathChangeKind,
    previous_path: Option<PathBuf>,
    #[serde(default)]
    after_state: Option<RepositoryPathState>,
}

impl TryFrom<AttemptPathChangeWire> for AttemptPathChange {
    type Error = String;

    fn try_from(wire: AttemptPathChangeWire) -> Result<Self, Self::Error> {
        let after_state = wire.after_state;
        let mut change = match (wire.kind, wire.previous_path) {
            (AttemptPathChangeKind::Renamed, Some(previous_path)) => {
                Ok(Self::renamed(previous_path, wire.path))
            }
            (AttemptPathChangeKind::Renamed, None) => {
                Err("a renamed path change requires previous_path".to_string())
            }
            (kind, Some(_)) => Err(format!(
                "a {} path change must not carry previous_path",
                path_change_kind_name(kind)
            )),
            (kind, None) => Ok(Self::new(wire.path, kind)),
        }?;
        change.after_state = after_state;
        Ok(change)
    }
}

impl AttemptPathChange {
    pub(crate) fn added(path: impl Into<PathBuf>) -> Self {
        Self::new(path, AttemptPathChangeKind::Added)
    }

    pub(crate) fn modified(path: impl Into<PathBuf>) -> Self {
        Self::new(path, AttemptPathChangeKind::Modified)
    }

    pub(crate) fn deleted(path: impl Into<PathBuf>) -> Self {
        Self::new(path, AttemptPathChangeKind::Deleted)
    }

    pub(crate) fn renamed(from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Self {
        Self {
            path: to.into(),
            kind: AttemptPathChangeKind::Renamed,
            previous_path: Some(from.into()),
            after_state: None,
        }
    }

    fn new(path: impl Into<PathBuf>, kind: AttemptPathChangeKind) -> Self {
        Self {
            path: path.into(),
            kind,
            previous_path: None,
            after_state: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct AttemptDelta {
    /// False when HEAD/worktree/baseline movement makes attribution unsafe.
    /// Under [`HeadMovement::AdmitDescendantCommits`], a HEAD that moved only
    /// by commits on top of the baseline head stays comparable: the commits'
    /// changes are part of `changes`.
    pub(crate) comparable: bool,
    pub(crate) changes: Vec<AttemptPathChange>,
    /// The selected target's inline test-module confinement, observed when
    /// the policy confines a production Rust target to its one governed
    /// inline `#[cfg(test)]` module and that target changed (#5210). Part of
    /// the bound delta, so a later edit of production code in the same file
    /// changes the recomputed delta and breaks the receipt binding. Absent
    /// for every other attempt, which keeps their serialized deltas unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) inline_test_region: Option<inline_test_region::InlineTestRegionObservation>,
    /// Pure-insertion observation for an external Rust test file (#8710).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) external_test_file_region:
        Option<external_test_file_region::ExternalTestFileObservation>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct AttemptBaseline {
    root: PathBuf,
    head: String,
    policy: EditCagePolicy,
    paths: BTreeMap<String, RepositoryPathState>,
    ambiguous: bool,
    /// Exact before text and module identity of the selected target's inline
    /// test module, captured only when the policy confines the target to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inline_test_region: Option<inline_test_region::InlineTestRegionBaseline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_test_file_region: Option<external_test_file_region::ExternalTestFileBaseline>,
    #[cfg(windows)]
    #[serde(skip, default)]
    _unknown_ignored_write_guards: Vec<fs::File>,
    #[cfg(windows)]
    #[serde(skip, default)]
    _expected_write_authorities: Vec<winsafe::guard::CloseHandleGuard<winsafe::HFILE>>,
}

impl AttemptBaseline {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The declared cage policy the baseline was captured under, for consumers
    /// that restate the retained edit surface (repair-attempt binding records).
    pub(crate) fn policy(&self) -> &EditCagePolicy {
        &self.policy
    }

    /// The governed inline test module's name when the policy confines the
    /// target to one (the focused-run binding reads it, #13203).
    pub(crate) fn inline_test_module_name(&self) -> Option<&str> {
        self.inline_test_region
            .as_ref()
            .map(|region| region.module_name.as_str())
    }

    /// The selected file's text when the attempt began, for the inline region
    /// the baseline captured (#13203 C's baseline test set).
    pub(crate) fn inline_test_region_source(&self) -> Option<&str> {
        self.inline_test_region
            .as_ref()
            .map(|region| region.source.as_str())
    }

    /// The new-test proposal the attempt follows, when its policy records one
    /// (#13205: the manifest discloses the target's preflight state).
    pub(crate) fn followed_new_test_proposal(&self) -> Option<&FollowedNewTestProposal> {
        self.policy.new_test_proposal.as_ref()
    }

    /// The baseline index entry metadata (`git ls-files --stage` shape) for
    /// one path, for consumers that must verify the index copy a checkout
    /// would restore is still the baseline's index copy.
    pub(crate) fn index_entry(&self, path: &str) -> Option<&str> {
        self.paths
            .get(path)
            .and_then(|state| state.index_entry.as_deref())
    }

    /// The baseline worktree content digest (sha256 hex) for one path when the
    /// baseline captured it as a regular file.
    pub(crate) fn worktree_digest(&self, path: &str) -> Option<&str> {
        self.paths
            .get(path)
            .and_then(|state| match &state.worktree_identity {
                WorktreeIdentity::File { digest, .. } => Some(digest.as_str()),
                _ => None,
            })
    }

    /// Whether the baseline captured anything at `path` (a regular file, an
    /// ignored file, a symlink or a special file): every identity but
    /// `Missing`. A new-test proposal's premise is that nothing is there.
    pub(crate) fn worktree_has_anything_at(&self, path: &str) -> bool {
        self.paths
            .get(path)
            .is_some_and(|state| !matches!(state.worktree_identity, WorktreeIdentity::Missing))
    }

    /// Whether the capture recorded a condition that left the exact measured
    /// worktree state unprovable. The flag already serializes into
    /// `attempt-baseline.json`; this accessor lets the attempt publication
    /// disclose it at before-time and the after-phase narration name it
    /// instead of leaving it artifact-only (#7204).
    pub(crate) fn is_ambiguous(&self) -> bool {
        self.ambiguous
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct RepositoryPathState {
    index_entry: Option<String>,
    worktree_identity: WorktreeIdentity,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
enum WorktreeIdentity {
    Missing,
    File {
        digest: String,
        executable: bool,
        /// Digest of the CRLF-normalized bytes, recorded only when the file
        /// actually carries CRLF sequences so a later line-ending flip
        /// (for example a `core.autocrlf` checkout rewrite between phases)
        /// can be told apart from a real edit (#7377). Absent means
        /// normalization would be the identity, so the exact digest already
        /// carries the content identity. Skipped on serialization when
        /// absent so baselines for CR-free files keep their old shape.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        eol_normalized_digest: Option<String>,
    },
    IgnoredFileProbe {
        sample_digest: String,
        snapshot: BoundedFileSnapshot,
    },
    Symlink(PathBuf),
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct BoundedFileSnapshot {
    len: u64,
    modified: Duration,
    executable: bool,
    #[cfg(unix)]
    change_seconds: i64,
    #[cfg(unix)]
    change_nanoseconds: i64,
    #[cfg(windows)]
    creation_time: u64,
    #[cfg(windows)]
    file_attributes: u32,
}

pub(crate) fn capture_attempt_baseline(
    root: &Path,
    policy: &EditCagePolicy,
) -> Result<AttemptBaseline, String> {
    let root = canonical_repository_root(root)?;
    // A production Rust target is admitted only with its one governed inline
    // test module captured first: no region, no attempt.
    let inline_test_region = if policy.inline_test_module_target {
        Some(inline_test_region::capture_attempt_inline_region(
            &root,
            &policy.selected_target.path,
        )?)
    } else {
        None
    };
    let mut baseline =
        capture_repository_state(root.clone(), policy.clone(), CaptureTraceLabel::Baseline)?;
    let external_target_absent = policy.external_test_file_target
        && !baseline.ambiguous
        && external_target_is_absent(&baseline, &policy.selected_target.path)?;
    let external_test_file_region = if policy.external_test_file_target && !baseline.ambiguous {
        Some(external_test_file_region::capture_attempt_external_region(
            &root,
            &policy.selected_target.path,
            external_target_absent,
        )?)
    } else {
        None
    };
    // The proposal is stale at the moment it is bound when its premise is
    // already false: an integration proposal names a file that must not
    // exist yet, an inline proposal an existing production file.
    if let Some(proposal) = &policy.new_test_proposal {
        // An integration path holding any identity (a symlink or special file
        // included) is existing, so the proposal is stale and fails closed.
        let exists = match proposal.kind {
            crate::analysis::new_test_target::NewTestKind::Integration => {
                baseline.worktree_has_anything_at(&proposal.file)
            }
            crate::analysis::new_test_target::NewTestKind::InlineUnit => {
                baseline.worktree_digest(&proposal.file).is_some()
            }
        };
        if let Some(reason) = crate::analysis::new_test_target::proposal_premise_error(
            proposal.kind,
            &proposal.file,
            exists,
        ) {
            return Err(reason);
        }
    }
    if let Some(region) = &inline_test_region
        && baseline.worktree_digest(&region.path)
            != Some(inline_test_region::digest_bytes(region.source.as_bytes()).as_str())
    {
        // The file moved between the region capture and the repository
        // capture; the retained before text would not be the baseline's.
        baseline.ambiguous = true;
    }
    if let Some(region) = &external_test_file_region
        && !external_target_absent
        && baseline.worktree_digest(&region.path)
            != Some(inline_test_region::digest_bytes(region.source.as_bytes()).as_str())
    {
        baseline.ambiguous = true;
    }
    if let Some(region) = &inline_test_region {
        require_inline_target_at_head(&baseline, &region.path)?;
    }
    if let Some(region) = &external_test_file_region
        && !external_target_absent
    {
        require_inline_target_at_head(&baseline, &region.path)?;
    }
    baseline.inline_test_region = inline_test_region;
    baseline.external_test_file_region = external_test_file_region;
    Ok(baseline)
}

pub(crate) fn evaluate_repository_edit_cage(
    baseline: &AttemptBaseline,
) -> Result<EditCageVerdict, String> {
    Ok(evaluate_repository_edit_cage_with_delta(baseline)?.1)
}

pub(crate) fn evaluate_repository_edit_cage_with_delta(
    baseline: &AttemptBaseline,
) -> Result<(AttemptDelta, EditCageVerdict), String> {
    evaluate_repository_edit_cage_with_head_movement(baseline, HeadMovement::RequireBaselineHead)
}

/// How an evaluation treats a repository HEAD that moved after the baseline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HeadMovement {
    /// Any HEAD movement makes the delta incomparable.
    RequireBaselineHead,
    /// Commits made on top of the baseline head belong to the attempt (a
    /// developer who commits the focused test before the after phase). The
    /// delta stays comparable only when the current HEAD descends from the
    /// baseline head, and every path the commits changed (the tree diff from
    /// the baseline head, renames split into a deletion and an addition) is
    /// evaluated by the same rules as a worktree edit. A rebase, amend, reset,
    /// or checkout to a non-descendant stays incomparable.
    AdmitDescendantCommits,
}

pub(crate) fn evaluate_repository_edit_cage_with_head_movement(
    baseline: &AttemptBaseline,
    movement: HeadMovement,
) -> Result<(AttemptDelta, EditCageVerdict), String> {
    let (delta, verdict, _, _) =
        evaluate_repository_edit_cage_with_captured_digest(baseline, movement, None)?;
    Ok((delta, verdict))
}

/// Return the selected path's exact identity from the same capture that owns
/// the verdict. A missing or non-regular file has no digest. The last element
/// lists the paths left out of the delta as git-invisible line-ending flips
/// (#13833), so the caller can say why a rewritten file is not listed.
pub(crate) fn evaluate_repository_edit_cage_with_captured_digest(
    baseline: &AttemptBaseline,
    movement: HeadMovement,
    selected_path: Option<&str>,
) -> Result<(AttemptDelta, EditCageVerdict, Option<String>, Vec<String>), String> {
    let after = reevaluation_capture(baseline)?;
    let selected_digest = selected_path
        .and_then(|path| after.worktree_digest(path))
        .map(str::to_string);
    let committed = match movement {
        HeadMovement::RequireBaselineHead => (baseline.head == after.head).then(Vec::new),
        HeadMovement::AdmitDescendantCommits => {
            committed_changes(&baseline.root, &baseline.head, &after.head)?
        }
    };
    let (mut delta, line_ending_only_paths) =
        delta_and_line_ending_only_paths(baseline, &after, committed.as_deref(), &BTreeMap::new());
    if let Some(region) = &baseline.inline_test_region
        && delta.changes.iter().any(|change| {
            normalize_repo_relative_path(&change.path).is_ok_and(|path| path == region.path)
        })
    {
        delta.inline_test_region = Some(observe_inline_target(baseline, &after, region)?);
    }
    if let Some(region) = &baseline.external_test_file_region
        && delta.changes.iter().any(|change| {
            normalize_repo_relative_path(&change.path).is_ok_and(|path| path == region.path)
        })
    {
        delta.external_test_file_region = Some(observe_external_target(baseline, &after, region)?);
    }
    let verdict = evaluate_edit_cage(&baseline.policy, &delta);
    Ok((delta, verdict, selected_digest, line_ending_only_paths))
}

/// Retained, independently validated producer bytes for one absent workflow
/// projection. This is never an authorization to replace a present path.
pub(crate) struct MissingWorkflowProjection {
    pub(crate) path: PathBuf,
    pub(crate) bytes: Vec<u8>,
}

/// Enumerate the bounded executable-bit possibilities for absent, retained
/// projections against one real capture. The caller must accept only a
/// unique candidate whose *whole* delta digest and verdict match the durable
/// finish; this function itself does not establish provenance or currentness.
pub(crate) fn visit_reconstructed_workflow_deltas(
    baseline: &AttemptBaseline,
    movement: HeadMovement,
    projections: &[MissingWorkflowProjection],
    mut visit: impl FnMut(AttemptDelta) -> Result<(), String>,
) -> Result<(), String> {
    const MAX_PROJECTIONS: usize = 6;
    if projections.is_empty() || projections.len() > MAX_PROJECTIONS {
        return Err("invalid number of missing workflow projections".to_string());
    }
    let after = reevaluation_capture(baseline)?;
    let committed = match movement {
        HeadMovement::RequireBaselineHead => (baseline.head == after.head).then(Vec::new),
        HeadMovement::AdmitDescendantCommits => {
            committed_changes(&baseline.root, &baseline.head, &after.head)?
        }
    };
    // At most 64 candidates over the existing capture path budget, including
    // the committed-path side; refuse rather than amplify a larger delta.
    if baseline.paths.len() > MAX_CAPTURE_PATHS
        || after.paths.len() > MAX_CAPTURE_PATHS
        || committed
            .as_ref()
            .is_some_and(|paths| paths.len() > MAX_CAPTURE_PATHS)
    {
        return Err(
            "workflow projection reconstruction exceeds the capture path budget".to_string(),
        );
    }
    let policy = baseline.policy();
    let mut entries = Vec::with_capacity(projections.len());
    let mut names = BTreeSet::new();
    for projection in projections {
        let path = normalize_repo_relative_path(&projection.path)?;
        if !names.insert(path.clone())
            || projection.bytes.len() as u64 > MAX_CAPTURE_FILE_BYTES
            || baseline.index_entry(&path).is_some()
            || after.paths.contains_key(&path)
            || policy.selected_target.matches(&path)
            || policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(&path))
            || policy
                .forbidden_paths
                .iter()
                .any(|rule| rule.matches(&path))
            || !policy
                .expected_operational_writes
                .iter()
                .any(|rule| rule.matches(&path))
            || !writable_path_components_are_safe(&baseline.root, &path)?
        {
            return Err(format!(
                "missing workflow projection `{path}` is not eligible for reconstruction"
            ));
        }
        if baseline
            .paths
            .get(&path)
            .is_some_and(|state| !matches!(&state.worktree_identity, WorktreeIdentity::File { .. }))
        {
            return Err(format!(
                "baseline workflow projection `{path}` is not a regular file"
            ));
        }
        match fs::symlink_metadata(baseline.root.join(&path)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(format!("workflow projection `{path}` is not absent")),
        }
        entries.push((
            path,
            format!("{:x}", Sha256::digest(&projection.bytes)),
            eol_normalized_file_digest(&projection.bytes),
        ));
    }
    for mask in 0..(1usize << entries.len()) {
        let overrides = entries
            .iter()
            .enumerate()
            .map(|(index, (path, digest, eol))| {
                (
                    path.clone(),
                    RepositoryPathState {
                        index_entry: None,
                        worktree_identity: WorktreeIdentity::File {
                            digest: digest.clone(),
                            executable: mask & (1 << index) != 0,
                            eol_normalized_digest: eol.clone(),
                        },
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut delta = delta_from_repository_states_with_overrides(
            baseline,
            &after,
            committed.as_deref(),
            &overrides,
        );
        if let Some(region) = &baseline.inline_test_region
            && delta.changes.iter().any(|change| {
                normalize_repo_relative_path(&change.path).is_ok_and(|path| path == region.path)
            })
        {
            delta.inline_test_region = Some(observe_inline_target(baseline, &after, region)?);
        }
        if let Some(region) = &baseline.external_test_file_region
            && delta.changes.iter().any(|change| {
                normalize_repo_relative_path(&change.path).is_ok_and(|path| path == region.path)
            })
        {
            delta.external_test_file_region =
                Some(observe_external_target(baseline, &after, region)?);
        }
        visit(delta)?;
    }
    Ok(())
}

/// Captures taken for re-evaluations inside one [`ReevaluationMemoScope`].
#[derive(Default)]
struct ReevaluationMemo {
    entries: Vec<(PathBuf, EditCagePolicy, Rc<AttemptBaseline>)>,
    captures: usize,
}

thread_local! {
    static REEVALUATION_MEMO: RefCell<Option<ReevaluationMemo>> = const { RefCell::new(None) };
}

/// One read-only status call's reuse of after-captures (#9823). Every finished
/// attempt's currentness reading re-captures the same worktree; inside this
/// scope, attempts whose captures are identical share one. The scope is the
/// only cache: it ends with the call, so an edit made between two calls is
/// always observed. Only a successful capture is kept, so an error recaptures,
/// and the key is the root plus the whole policy, so a differing policy
/// recaptures. An inner scope is inert; the outermost one owns the memo.
pub(crate) struct ReevaluationMemoScope {
    owner: bool,
    /// The memo is thread-local, so the scope must drop on the thread that
    /// opened it: a `*const ()` makes it `!Send`.
    _same_thread: std::marker::PhantomData<*const ()>,
}

impl ReevaluationMemoScope {
    pub(crate) fn begin() -> Self {
        let owner = REEVALUATION_MEMO.with(|memo| {
            let mut memo = memo.borrow_mut();
            if memo.is_some() {
                false
            } else {
                *memo = Some(ReevaluationMemo::default());
                true
            }
        });
        Self {
            owner,
            _same_thread: std::marker::PhantomData,
        }
    }

    /// Repository captures this scope actually performed.
    #[cfg(test)]
    pub(crate) fn captures(&self) -> usize {
        REEVALUATION_MEMO.with(|memo| memo.borrow().as_ref().map_or(0, |memo| memo.captures))
    }
}

impl Drop for ReevaluationMemoScope {
    fn drop(&mut self) {
        if self.owner {
            REEVALUATION_MEMO.with(|memo| *memo.borrow_mut() = None);
        }
    }
}

fn reevaluation_capture(baseline: &AttemptBaseline) -> Result<Rc<AttemptBaseline>, String> {
    let cached = REEVALUATION_MEMO.with(|memo| {
        memo.borrow().as_ref().and_then(|memo| {
            memo.entries
                .iter()
                .find(|(root, policy, _)| *root == baseline.root && *policy == baseline.policy)
                .map(|(_, _, state)| Rc::clone(state))
        })
    });
    if let Some(state) = cached {
        return Ok(state);
    }
    let state = Rc::new(capture_repository_state(
        baseline.root.clone(),
        baseline.policy.clone(),
        CaptureTraceLabel::Reevaluation,
    )?);
    REEVALUATION_MEMO.with(|memo| {
        if let Some(memo) = memo.borrow_mut().as_mut() {
            memo.captures += 1;
            memo.entries.push((
                baseline.root.clone(),
                baseline.policy.clone(),
                Rc::clone(&state),
            ));
        }
    });
    Ok(state)
}

/// The confined selected target must match HEAD in both the worktree and
/// the index. The region validator compares the after bytes with the captured
/// before bytes, and the premise gate admits this path because it is the
/// allowed surface, so an uncommitted production edit outside the module
/// would otherwise become part of the "before" text and reach the receipt
/// unseen (#6678 closed the same hole for test-surface targets).
///
/// The worktree hash here intentionally keeps Git's filters (no
/// `--no-filters`): in the before phase it must agree with `git status` under
/// `core.autocrlf` (a CRLF worktree file of an LF blob is clean), and it is
/// never compared against validated bytes; any later staging is compared raw
/// in [`observe_inline_target`]. Accepted residual (#6310): a normalizing
/// clean filter can make a raw uncommitted worktree edit read as "at HEAD"
/// here. That is accepted because the edit then lands in the captured before
/// text, and the after-phase raw comparison still refuses any staged or
/// committed copy that is not exactly the validated bytes.
fn require_inline_target_at_head(baseline: &AttemptBaseline, path: &str) -> Result<(), String> {
    let root = &baseline.root;
    let committed = git_text(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{}:{path}", baseline.head),
        ],
    )
    .ok()
    .filter(|object| !object.is_empty());
    let worktree = git_text(root, &["hash-object", "--", path]).ok();
    let index = baseline
        .index_entry(path)
        .and_then(|entry| entry.split_ascii_whitespace().nth(1))
        .map(str::to_string);
    if inline_target_copies_at_head(committed.as_deref(), worktree.as_deref(), index.as_deref()) {
        Ok(())
    } else if baseline.policy().external_test_file_target
        && baseline.policy().selected_target.matches(path)
    {
        Err(external_test_file_region::uncommitted_target_refusal(path))
    } else {
        Err(inline_test_region::uncommitted_target_refusal(path))
    }
}

/// A new external test has no protected before text only when the trusted
/// repository snapshot, recorded commit and current safe filesystem path all
/// establish absence. A deleted tracked file or failed Git read is not absence.
fn external_target_is_absent(baseline: &AttemptBaseline, path: &str) -> Result<bool, String> {
    if !baseline.paths.get(path).is_some_and(|state| {
        state.index_entry.is_none() && matches!(state.worktree_identity, WorktreeIdentity::Missing)
    }) {
        return Ok(false);
    }
    let committed = git_text(
        &baseline.root,
        &["--literal-pathspecs", "ls-tree", &baseline.head, "--", path],
    )?;
    if !committed.is_empty() || !writable_path_components_are_safe(&baseline.root, path)? {
        return Ok(false);
    }
    let mut remaining_file_bytes = MAX_CAPTURE_FILE_BYTES;
    let mut remaining_work_bytes = MAX_CAPTURE_FILE_BYTES;
    Ok(matches!(
        worktree_identity(
            &baseline.root,
            path,
            &mut remaining_file_bytes,
            &mut remaining_work_bytes,
            false,
            true,
        )?,
        WorktreeIdentity::Missing
    ))
}

/// The one law for "the inline target is at HEAD": a committed object exists
/// and both the worktree and index copies equal it.
fn inline_target_copies_at_head(
    committed: Option<&str>,
    worktree: Option<&str>,
    index: Option<&str>,
) -> bool {
    committed.is_some() && worktree == committed && index == committed
}

/// Whether `ripr repair` would refuse `path` as a confined inline target
/// because its worktree or index copy differs from HEAD. Uses the same
/// predicate as the attempt's baseline capture ([`require_inline_target_at_head`])
/// so `ripr check` can withhold a repair start the attempt would refuse.
/// Like that predicate, the worktree hash intentionally keeps Git's filters so
/// it agrees with `git status` under `core.autocrlf` (same accepted residual,
/// #6310: a normalizing clean filter can hide a raw uncommitted edit here).
/// Fails open (`false`, leaving the attempt's own refusal authoritative)
/// whenever the answer is not positively established: `root` is not the exact
/// Git top-level (the attempt refuses that root itself, and `<rev>:<path>`
/// would resolve from the top-level rather than `root`), HEAD is unborn, or
/// any git command fails for a reason other than the file being absent.
pub(crate) fn inline_target_is_uncommitted(root: &Path, path: &str) -> bool {
    inline_target_uncommitted(root, path, false).is_some()
}

/// An inline target [`inline_target_is_uncommitted`] establishes as differing
/// from HEAD, with what a path-limited commit of it would do (#16409).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UncommittedInlineTarget {
    /// Why `git commit -- <path>` cannot record this target as it is, or
    /// `None` when that commit records it correctly.
    pub(crate) commit_hazard: Option<PathCommitHazard>,
}

/// Why `git commit -- <path>` would not record `path` as the user has it
/// (#16409). The commit records each listed path's worktree copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathCommitHazard {
    /// The staged copy differs from the worktree copy and from HEAD (`MM`,
    /// `AM`, or an index-only change whose worktree copy matches HEAD): the
    /// commit would replace the staged work with the worktree copy, or
    /// commit nothing for the path.
    StagedDiffers,
    /// Neither HEAD nor the index carries the path: the commit fails
    /// ("pathspec did not match any file(s) known to git").
    Untracked,
    /// The path's copies could not be read, so no commit naming it is
    /// offered as safe.
    Unverified,
    /// A merge, cherry-pick, revert or rebase pick is in progress (#16440,
    /// #16570). Git
    /// refuses a path commit during a merge or cherry-pick ("cannot do a
    /// partial commit during a merge"), and during a conflicted revert the
    /// path commit succeeds but clears `REVERT_HEAD`, dropping the revert
    /// (both checked with git 2.43). Reported for every path.
    OperationInProgress(PathCommitOperation),
}

/// The Git operation whose state a path commit cannot run under (#16440).
/// A plain rebase stop is not one: Git 2.43 records a path commit at an edit
/// stop and at a conflicted pick and keeps the rebase state. A merge or a
/// pick marker beside the rebase state still blocks, as Git's own guard does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathCommitOperation {
    Merge,
    CherryPick,
    Revert,
    /// A rebase stopped on a pick that left `CHERRY_PICK_HEAD` equal to
    /// `REBASE_HEAD`, which Git refuses a path commit under ("cannot do a
    /// partial commit during a rebase", #16440).
    RebasePick,
}

impl PathCommitOperation {
    /// The operation's name and its own finish and abort commands.
    pub(crate) fn name_and_steps(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Merge => ("merge", "git merge --continue", "git merge --abort"),
            Self::CherryPick => (
                "cherry-pick",
                "git cherry-pick --continue",
                "git cherry-pick --abort",
            ),
            Self::Revert => ("revert", "git revert --continue", "git revert --abort"),
            Self::RebasePick => ("rebase", "git rebase --continue", "git rebase --abort"),
        }
    }
}

/// The in-progress operation a path commit cannot run under, `Ok(None)` for
/// none (including a rebase stop with no `CHERRY_PICK_HEAD`), `Err` when Git's operation markers
/// could not be resolved. Markers are resolved with `rev-parse --git-path`,
/// so a linked worktree reads its own state. A repository whose refs live in
/// the reftable backend (`reftable` beside the markers) is an `Err` too
/// (#16653): there `CHERRY_PICK_HEAD`, `REVERT_HEAD` and `REBASE_HEAD` are
/// refs inside the table, not files, so their absence as files establishes
/// nothing.
fn path_commit_operation(root: &Path) -> Result<Option<PathCommitOperation>, String> {
    let markers = git_text(
        root,
        &[
            "rev-parse",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply",
            "--git-path",
            "MERGE_HEAD",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "REBASE_HEAD",
            "--git-path",
            "reftable",
        ],
    )?;
    operation_from_markers(
        &markers,
        |path| {
            root.join(path)
                .try_exists()
                .map_err(|err| format!("check {path}: {err}"))
        },
        |path| {
            std::fs::read_to_string(root.join(path)).map_err(|err| format!("read {path}: {err}"))
        },
    )
}

/// [`path_commit_operation`]'s decision over `rev-parse --git-path`'s answer
/// (one path per marker, in the order asked), a fallible presence test and a
/// fallible read of a ref file. Any other answer shape, a blank row, or a
/// presence test or read that cannot answer is an error, so the caller
/// withholds the commit.
fn operation_from_markers(
    markers: &str,
    exists: impl Fn(&str) -> Result<bool, String>,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Option<PathCommitOperation>, String> {
    let paths: Vec<&str> = markers.lines().map(str::trim).collect();
    let present: Vec<bool> = paths
        .iter()
        .map(|path| {
            if path.is_empty() {
                return Err(format!("blank git-path row: {markers:?}"));
            }
            exists(path)
        })
        .collect::<Result<_, _>>()?;
    let [
        rebase_merge,
        _rebase_apply,
        merge,
        cherry_pick,
        revert,
        rebase_head,
        reftable,
    ] = present.as_slice()
    else {
        return Err(format!(
            "unexpected git-path answer {markers:?}; run `git status` to check the repository state"
        ));
    };
    // Git's own order (`determine_whence` in the sequencer, which the
    // partial-commit guard in `builtin/commit.c` reads): a merge first, then
    // a pick, which is the rebase's own only under `rebase-merge` with an
    // equal `REBASE_HEAD`. A rebase stop with neither marker allows a path
    // commit (Git 2.43, measured on #16440). A revert has no guard there, but
    // a path commit ends it, so it blocks under a rebase too.
    if *merge {
        return Ok(Some(PathCommitOperation::Merge));
    }
    // #16653: `MERGE_HEAD` stays a file under the reftable backend, but the
    // pick, revert and rebase heads become refs inside the table, so past
    // the merge check nothing below can be read as files there.
    if *reftable {
        return Err(
            "the repository stores its refs in reftable, where Git's operation markers are not files; run `git status` to check the repository state"
                .to_string(),
        );
    }
    if *cherry_pick {
        let head = |index: usize| read(paths[index]).map(|text| text.trim().to_string());
        let rebase_pick = *rebase_merge && *rebase_head && head(3)? == head(5)?;
        return Ok(Some(if rebase_pick {
            PathCommitOperation::RebasePick
        } else {
            PathCommitOperation::CherryPick
        }));
    }
    Ok(revert.then_some(PathCommitOperation::Revert))
}

/// [`inline_target_is_uncommitted`]'s answer with the
/// [`UncommittedInlineTarget`] facts, from the same probes. `None` when the
/// target is at HEAD or the answer is not positively established.
///
/// With `with_hazard` false, `commit_hazard` is `None` without being read:
/// the extra `git config` and `git status` probes run only for a caller that
/// prints a commit or a start from the answer.
pub(crate) fn inline_target_uncommitted(
    root: &Path,
    path: &str,
    with_hazard: bool,
) -> Option<UncommittedInlineTarget> {
    target_uncommitted(root, path, true, with_hazard)
}

/// Whether `ripr repair` would refuse `path` as a selected external test
/// file because its tracked worktree or index copy differs from HEAD (#15265).
/// The same predicate as [`inline_target_is_uncommitted`] for a file HEAD
/// carries; a file HEAD does not carry stays with the attempt, which admits a
/// new external test only when its absence is established.
pub(crate) fn external_test_target_is_uncommitted(root: &Path, path: &str) -> bool {
    target_uncommitted(root, path, false, false).is_some()
}

/// The HEAD, worktree and index copies of one path, as object ids.
struct PathCopies {
    committed: Option<String>,
    worktree: Option<String>,
    /// `None` for a path the index does not carry; `Err` when `ls-files`
    /// failed.
    index: Result<Option<String>, ()>,
    /// The entry modes a path commit compares, or `Err` when Git could not
    /// report them (#16409).
    entry: Result<EntryFacts, ()>,
}

/// What Git keeps beside a path's blob ids that `git commit -- <path>` also
/// replaces (#16409, checked with git 2.43): the entry modes, and whether
/// the index entry is only an intent-to-add placeholder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct EntryFacts {
    /// HEAD's mode for the path (`100644`, `100755`).
    committed_mode: Option<String>,
    /// The index entry's mode.
    index_mode: Option<String>,
    /// The mode the path commit records: the worktree's executable bit when
    /// `core.filemode` is true, else HEAD's mode (`100644` for a new path),
    /// so a staged `--chmod` the worktree lacks is lost either way.
    recorded_mode: Option<String>,
    /// `git add -N`: the index carries the path with no staged content
    /// (status `.A`), so the commit records the worktree copy and loses
    /// nothing.
    intent_to_add: bool,
    /// Status printed no record for the path: Git reports it clean. A
    /// worktree copy that still differs from the index is then hidden by an
    /// index flag (checked with git 2.43): for a skip-worktree entry,
    /// `git commit -- <path>` records nothing ("nothing to commit"); for an
    /// assume-unchanged entry it records the worktree copy, but status no
    /// longer vouches for it, so the path is withheld as unverifiable.
    status_silent: bool,
    /// The index entry carries `--skip-worktree` (`ls-files -v` tag `S`, or
    /// `s` when it is also assume-unchanged).
    /// `git commit -- <path>` skips such an entry (checked with git 2.43:
    /// "nothing to commit"), so even a staged change whose worktree copy
    /// matches the index is not recorded.
    skip_worktree: bool,
}

/// Read `path`'s copies at the exact top-level `root` and `head`. `None` when
/// the answer is not comparable: a git failure (other than the index read),
/// or a HEAD entry that is not a regular-file blob (a symlink, directory or
/// submodule defers to the attempt).
///
/// With `read_entry` false the entry holds only the HEAD and index modes;
/// [`PathCopies::read_entry`] must complete it before
/// [`PathCopies::commit_hazard`] or [`PathCopies::differs_from_head`] reads it.
fn path_copies(root: &Path, head: &str, path: &str, read_entry: bool) -> Option<PathCopies> {
    // `ls-tree` succeeds with empty output for a path HEAD does not carry,
    // so that case stays distinct from a git failure.
    let listing = git_text(root, &["--literal-pathspecs", "ls-tree", head, "--", path]).ok()?;
    let committed = if listing.is_empty() {
        None
    } else {
        let mut fields = listing.split_ascii_whitespace();
        let (Some(mode), Some("blob"), Some(committed)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return None;
        };
        if mode == "120000" {
            return None;
        }
        Some(committed.to_string())
    };
    let worktree = match fs::symlink_metadata(root.join(path)) {
        // Deleted from the worktree.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
        Ok(_) => Some(git_text(root, &["hash-object", "--", path]).ok()?),
    };
    // Empty output means the path is not in the index (a staged deletion or
    // an untracked file).
    // `-v` prefixes the entry with its tag (`H`, or `S` for skip-worktree)
    // in the same read.
    let stage = git_text(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-v",
            "--",
            path,
        ],
    )
    .map_err(|_unreadable| ());
    let index = stage
        .clone()
        .map(|entry| entry.split_ascii_whitespace().nth(2).map(str::to_string));
    let index_mode = stage
        .as_ref()
        .ok()
        .and_then(|entry| entry.split_ascii_whitespace().nth(1).map(str::to_string));
    let skip_worktree = stage
        .as_ref()
        .is_ok_and(|entry| matches!(entry.split_ascii_whitespace().next(), Some("S" | "s")));
    let committed_mode = (!listing.is_empty())
        .then(|| listing.split_ascii_whitespace().next().map(str::to_string))
        .flatten();
    let entry = if read_entry {
        entry_facts(root, path, committed_mode, index_mode, skip_worktree)
    } else {
        Ok(EntryFacts {
            committed_mode,
            index_mode,
            skip_worktree,
            ..EntryFacts::default()
        })
    };
    Some(PathCopies {
        committed,
        worktree,
        index,
        entry,
    })
}

/// Read [`EntryFacts`] for `path` from `git status --porcelain=v2` (which
/// reports the worktree mode under `core.filemode` and marks an
/// intent-to-add entry `.A`) and `core.filemode`. `--no-optional-locks`
/// keeps the read from refreshing the index.
fn entry_facts(
    root: &Path,
    path: &str,
    committed_mode: Option<String>,
    index_mode: Option<String>,
    skip_worktree: bool,
) -> Result<EntryFacts, ()> {
    let filemode = git_text(
        root,
        &[
            "config",
            "--type=bool",
            "--default",
            "true",
            "--get",
            "core.filemode",
        ],
    )
    .map_err(|_unreadable| ())?;
    let status = git_bytes(
        root,
        &[
            "--no-optional-locks",
            "--literal-pathspecs",
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignored=no",
            "--",
            path,
        ],
    )
    .map_err(|_unreadable| ())?;
    let status = String::from_utf8(status).map_err(|_unreadable| ())?;
    let mut intent_to_add = false;
    let mut status_worktree_mode = None;
    let status_silent = status.split('\0').all(str::is_empty);
    if let Some(record) = status.split('\0').find(|record| !record.is_empty()) {
        let fields: Vec<&str> = record.splitn(9, ' ').collect();
        match fields.first().copied() {
            Some("1" | "2") => {
                // `<kind> <XY> <sub> <mH> <mI> <mW> ...`
                let (Some(xy), Some(mode)) = (fields.get(1), fields.get(5)) else {
                    return Err(());
                };
                intent_to_add = *xy == ".A";
                status_worktree_mode = Some((*mode).to_string());
            }
            Some("?") => {}
            // Unmerged or unrecognised: no answer.
            _ => return Err(()),
        }
    }
    let recorded_mode = if filemode == "true" {
        // No status line: the path is clean, so its worktree mode is the
        // index mode.
        status_worktree_mode.or_else(|| index_mode.clone())
    } else {
        Some(
            committed_mode
                .clone()
                .unwrap_or_else(|| "100644".to_string()),
        )
    };
    Ok(EntryFacts {
        committed_mode,
        index_mode,
        recorded_mode,
        intent_to_add,
        status_silent,
        skip_worktree,
    })
}

impl PathCopies {
    /// Complete an entry [`path_copies`] read without its status facts.
    fn read_entry(&mut self, root: &Path, path: &str) {
        if let Ok(entry) = &self.entry {
            self.entry = entry_facts(
                root,
                path,
                entry.committed_mode.clone(),
                entry.index_mode.clone(),
                entry.skip_worktree,
            );
        }
    }

    /// Why `git commit -- <path>` would not record these copies, if any.
    fn commit_hazard(&self) -> Option<PathCommitHazard> {
        let (Ok(index), Ok(entry)) = (self.index.as_ref().map(Option::as_deref), &self.entry)
        else {
            return Some(PathCommitHazard::Unverified);
        };
        let worktree = self.worktree.as_deref();
        let committed = self.committed.as_deref();
        if entry.intent_to_add {
            // Nothing is staged; the commit records the worktree copy.
            return worktree.is_none().then_some(PathCommitHazard::Unverified);
        }
        if index.is_none() && committed.is_none() {
            // Untracked: the commit fails. Nowhere at all (a recorded path
            // since removed): it fails too ("pathspec did not match").
            return Some(match worktree {
                Some(_) => PathCommitHazard::Untracked,
                None => PathCommitHazard::Unverified,
            });
        }
        if entry.skip_worktree && index.is_some() {
            // The path commit skips the entry, recording none of its change.
            return Some(PathCommitHazard::Unverified);
        }
        if entry.status_silent && index.is_some() && worktree != index {
            // An index flag hides this worktree change: `--skip-worktree`
            // makes the path commit record nothing, and `--assume-unchanged`
            // leaves status unable to vouch for what it records.
            return Some(PathCommitHazard::Unverified);
        }
        // A copy is its mode with its blob: a staged `--chmod` is staged work.
        path_commit_unsafe(
            entry_copy(entry.committed_mode.as_deref(), committed),
            entry_copy(entry.recorded_mode.as_deref(), worktree),
            entry_copy(entry.index_mode.as_deref(), index),
        )
        .then_some(PathCommitHazard::StagedDiffers)
    }
}

/// One path copy as Git records it: its mode with its blob.
fn entry_copy<'a>(
    mode: Option<&'a str>,
    blob: Option<&'a str>,
) -> Option<(Option<&'a str>, &'a str)> {
    blob.map(|blob| (mode, blob))
}

fn target_uncommitted(
    root: &Path,
    path: &str,
    absent_at_head: bool,
    with_hazard: bool,
) -> Option<UncommittedInlineTarget> {
    let root = canonical_repository_root(root).ok()?;
    let head = git_text(&root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .ok()
        .filter(|head| !head.is_empty())?;
    let mut copies = path_copies(&root, &head, path, false)?;
    // The status facts are read only for a target that differs from HEAD
    // and a caller that prints from its hazard. An in-progress merge,
    // cherry-pick or revert blocks the commit before any per-file fact
    // (#16440), and unreadable operation markers leave it unverified.
    let hazard = |copies: &mut PathCopies| {
        with_hazard
            .then(|| match path_commit_operation(&root) {
                Ok(Some(operation)) => Some(PathCommitHazard::OperationInProgress(operation)),
                Err(_) => Some(PathCommitHazard::Unverified),
                Ok(None) => {
                    copies.read_entry(&root, path);
                    copies.commit_hazard()
                }
            })
            .flatten()
    };
    if copies.committed.is_none() {
        // HEAD exists but does not carry the file: the attempt refuses an
        // inline target too, and judges a new external test file itself.
        return absent_at_head.then(|| UncommittedInlineTarget {
            commit_hazard: hazard(&mut copies),
        });
    }
    let uncommitted = match copies.index.as_ref() {
        // A worktree deletion differs from HEAD whatever the index says.
        Err(()) if copies.worktree.is_none() => {
            return Some(UncommittedInlineTarget {
                commit_hazard: Some(PathCommitHazard::Unverified),
            });
        }
        // A git failure is not an answer: defer.
        Err(()) => return None,
        Ok(index) => !inline_target_copies_at_head(
            copies.committed.as_deref(),
            copies.worktree.as_deref(),
            index.as_deref(),
        ),
    };
    uncommitted.then(|| UncommittedInlineTarget {
        commit_hazard: hazard(&mut copies),
    })
}

/// The `paths` entries (relative to the exact Git top-level `root`) that a
/// path commit would record safely and that still differ from HEAD in the
/// index or the worktree, by blob or mode, so that `git commit -- <paths>`
/// has something to record (#16409). Each path's copies are read once and
/// both answers come from that read, so no path can be judged safe by one
/// read and pending by another. `None` when the root, HEAD or any path's
/// copies cannot be read, or any path carries a [`path_commit_hazards`]
/// hazard; an empty list means every path already equals HEAD (committed or
/// reverted since).
pub(crate) fn safe_paths_differing_from_head(root: &Path, paths: &[String]) -> Option<Vec<String>> {
    let root = canonical_repository_root(root).ok()?;
    let head = git_text(&root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .ok()
        .filter(|head| !head.is_empty())?;
    // #16440: no path commit runs safely during a merge, cherry-pick or revert.
    if !paths.is_empty() && path_commit_operation(&root).ok()?.is_some() {
        return None;
    }
    let mut differing = Vec::new();
    for path in paths {
        let copies = path_copies(&root, &head, path, true)?;
        if copies.commit_hazard().is_some() {
            return None;
        }
        if copies.differs_from_head()? {
            differing.push(path.clone());
        }
    }
    Some(differing)
}

impl PathCopies {
    /// Whether the index or the worktree copy differs from HEAD's, by blob
    /// or by mode; `None` when the copies could not be read.
    fn differs_from_head(&self) -> Option<bool> {
        let index = self.index.as_ref().ok()?.as_deref();
        let entry = self.entry.as_ref().ok()?;
        let committed = entry_copy(entry.committed_mode.as_deref(), self.committed.as_deref());
        Some(
            entry_copy(entry.index_mode.as_deref(), index) != committed
                || entry_copy(entry.recorded_mode.as_deref(), self.worktree.as_deref())
                    != committed,
        )
    }
}

/// Every `paths` entry (relative to the exact Git top-level `root`) that
/// `git commit -- <paths>` would not record as the user has it, with why
/// (#16409): the same copies and law the inline-target probe reads, for a
/// surface that prints a path commit over dirty files. A root or HEAD that
/// cannot be read marks every path [`PathCommitHazard::Unverified`].
pub(crate) fn path_commit_hazards(
    root: &Path,
    paths: &[String],
) -> Vec<(String, PathCommitHazard)> {
    let head = canonical_repository_root(root).ok().and_then(|root| {
        git_text(&root, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .ok()
            .filter(|head| !head.is_empty())
            .map(|head| (root, head))
    });
    // #16440: an operation that refuses or is undone by a path commit marks
    // every path; unreadable markers mark every path unverified.
    if let Some((root, _)) = head.as_ref()
        && !paths.is_empty()
    {
        let blocked = match path_commit_operation(root) {
            Ok(Some(operation)) => Some(PathCommitHazard::OperationInProgress(operation)),
            Ok(None) => None,
            Err(_) => Some(PathCommitHazard::Unverified),
        };
        if let Some(hazard) = blocked {
            return paths.iter().map(|path| (path.clone(), hazard)).collect();
        }
    }
    paths
        .iter()
        .filter_map(|path| {
            let hazard = match head.as_ref() {
                Some((root, head)) => match path_copies(root, head, path, true) {
                    Some(copies) => copies.commit_hazard()?,
                    None => PathCommitHazard::Unverified,
                },
                None => PathCommitHazard::Unverified,
            };
            Some((path.clone(), hazard))
        })
        .collect()
}

/// Whether `git commit -- <path>` would lose or fail to record the staged
/// copy (#16409): it records the worktree copy, so a staged copy that
/// differs from the worktree is safe only when it still equals HEAD (there
/// is no staged work to lose), and a path in neither HEAD nor the index is
/// unknown to Git.
fn path_commit_unsafe<T: PartialEq>(
    committed: Option<T>,
    worktree: Option<T>,
    index: Option<T>,
) -> bool {
    index != worktree && (index != committed || index.is_none())
}

/// Observe the confined selected target: the worktree bytes go through the
/// region validator, and the index and any committed copy must each be
/// unchanged since the before phase or exactly those validated bytes, so
/// nothing a commit could carry escapes validation.
fn observe_inline_target(
    baseline: &AttemptBaseline,
    after: &AttemptBaseline,
    region: &inline_test_region::InlineTestRegionBaseline,
) -> Result<inline_test_region::InlineTestRegionObservation, String> {
    let root = &baseline.root;
    // The validated bytes must be the bytes the after state recorded; a file
    // that moved between the two reads is not observed at all.
    let worktree =
        inline_test_region::read_attempt_inline_target(root, &region.path).and_then(|bytes| {
            let digest = inline_test_region::digest_bytes(bytes.as_bytes());
            if after.worktree_digest(&region.path) == Some(digest.as_str()) {
                Ok(bytes)
            } else {
                Err("the file changed while the after phase observed it".to_string())
            }
        });
    // The staged and committed copies are compared with the exact validated
    // bytes, so the object id is taken without clean filters or EOL
    // conversion (#6310). A `filter.*.clean` driver in `.git/config` or
    // `.git/info/attributes` could otherwise make a different blob hash equal
    // to the worktree. Under `core.autocrlf=true` a staged or committed copy
    // is the LF-normalized form of the CRLF worktree bytes, so it no longer
    // equals them and is refused (`index_copy_not_validated`): fail closed.
    // The unstaged, uncommitted flow is unaffected.
    let (worktree_object, object_unreadable) = if worktree.is_ok() {
        match git_text(root, &["hash-object", "--no-filters", "--", &region.path]) {
            Ok(object) => (Some(object), None),
            Err(error) => (None, Some(error)),
        }
    } else {
        (None, None)
    };
    let index_object = |state: &AttemptBaseline| {
        state
            .index_entry(&region.path)
            .and_then(|entry| entry.split_ascii_whitespace().nth(1))
            .map(str::to_string)
    };
    let before_index = index_object(baseline);
    let after_index = index_object(after);
    let index_matches =
        after_index == before_index || (after_index.is_some() && after_index == worktree_object);
    let head_matches = if after.head == baseline.head {
        true
    } else {
        let committed = |head: &str| {
            git_text(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{head}:{}", region.path),
                ],
            )
            .ok()
        };
        let before_commit = committed(&baseline.head);
        let after_commit = committed(&after.head);
        after_commit == before_commit || (after_commit.is_some() && after_commit == worktree_object)
    };
    Ok(inline_test_region::observe_attempt_inline_region(
        inline_test_region::InlineTargetCopies {
            worktree,
            index_matches,
            head_matches,
            object_unreadable,
            baseline: region,
        },
    ))
}

fn observe_external_target(
    baseline: &AttemptBaseline,
    after: &AttemptBaseline,
    region: &external_test_file_region::ExternalTestFileBaseline,
) -> Result<external_test_file_region::ExternalTestFileObservation, String> {
    let root = &baseline.root;
    let worktree =
        inline_test_region::read_attempt_inline_target(root, &region.path).and_then(|bytes| {
            let digest = inline_test_region::digest_bytes(bytes.as_bytes());
            if after.worktree_digest(&region.path) == Some(digest.as_str()) {
                Ok(bytes)
            } else {
                Err("the file changed while the after phase observed it".to_string())
            }
        });
    let (worktree_object, object_unreadable) = if worktree.is_ok() {
        match git_text(root, &["hash-object", "--no-filters", "--", &region.path]) {
            Ok(object) => (Some(object), None),
            Err(error) => (None, Some(error)),
        }
    } else {
        (None, None)
    };
    let index_object = |state: &AttemptBaseline| {
        state
            .index_entry(&region.path)
            .and_then(|entry| entry.split_ascii_whitespace().nth(1))
            .map(str::to_string)
    };
    let before_index = index_object(baseline);
    let after_index = index_object(after);
    let index_matches =
        after_index == before_index || (after_index.is_some() && after_index == worktree_object);
    let head_matches = if after.head == baseline.head {
        true
    } else {
        let committed = |head: &str| {
            git_text(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{head}:{}", region.path),
                ],
            )
            .ok()
        };
        let before_commit = committed(&baseline.head);
        let after_commit = committed(&after.head);
        after_commit == before_commit || (after_commit.is_some() && after_commit == worktree_object)
    };
    Ok(external_test_file_region::observe_attempt_external_region(
        external_test_file_region::ExternalTargetCopies {
            worktree,
            index_matches,
            head_matches,
            object_unreadable,
            baseline: region,
        },
    ))
}

/// The path changes committed between the baseline head and the current
/// head, or `None` when the current head does not descend from the baseline
/// head or HEAD moved while the range was read. Equal heads commit nothing.
fn committed_changes(
    root: &Path,
    baseline_head: &str,
    current_head: &str,
) -> Result<Option<Vec<AttemptPathChange>>, String> {
    if baseline_head == current_head {
        return Ok(Some(Vec::new()));
    }
    let ancestry = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &["merge-base", "--is-ancestor", baseline_head, current_head],
        Duration::from_secs(10),
        4 * 1024,
    )?;
    match ancestry.status.code() {
        Some(0) => {}
        Some(1) => return Ok(None),
        _ => {
            return Err(format!(
                "git merge-base --is-ancestor {baseline_head} {current_head} failed in {}: {}",
                root.display(),
                String::from_utf8_lossy(&ancestry.stderr).trim()
            ));
        }
    }
    let listing = git_bytes(
        root,
        &[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            // Ambient `diff.ignoreSubmodules=all` would hide a committed
            // gitlink change from the attempt's changed-path set.
            crate::git::SUBMODULE_POINTERS_ONLY,
            "--name-status",
            "-z",
            baseline_head,
            current_head,
            "--",
        ],
    )?;
    let mut changes = Vec::new();
    let mut records = nul_records(&listing);
    while let Some(status) = records.next() {
        let status = status?;
        let path = records.next().ok_or_else(|| {
            format!("git diff --name-status emitted status `{status}` without a path")
        })??;
        changes.push(match status.chars().next() {
            Some('A') => AttemptPathChange::added(path),
            Some('D') => AttemptPathChange::deleted(path),
            _ => AttemptPathChange::modified(path),
        });
    }
    if git_text(root, &["rev-parse", "--verify", "HEAD"])? != current_head {
        return Ok(None);
    }
    Ok(Some(changes))
}

fn capture_repository_state(
    root: PathBuf,
    policy: EditCagePolicy,
    trace_label: CaptureTraceLabel,
) -> Result<AttemptBaseline, String> {
    // One trace-switch read per capture: the span names below allocate,
    // so they are built only when tracing is on.
    let trace_spans = persist_latency_trace_enabled();
    let span_prefix = trace_label.as_str();
    let inventory_started = Instant::now();
    let head = git_text(&root, &["rev-parse", "--verify", "HEAD"])?;
    let index = git_bytes(&root, &["ls-files", "--stage", "-z"])?;
    let tracked = git_bytes(&root, &["ls-files", "-z"])?;
    let untracked = git_bytes(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let ignored = ignored_inventory(&root, &policy)?;

    let python_tool_caches = policy.expects_python_tool_caches();
    let (mut inventory, mut ambiguous) =
        inventory_paths(&tracked, &untracked, &ignored, MAX_CAPTURE_PATHS, |path| {
            python_tool_caches && is_python_tool_cache(path)
        })?;
    if trace_spans {
        trace_persist_latency(
            &format!("{span_prefix}_git_inventory"),
            inventory_started.elapsed(),
        );
    }

    // Git inventories omit a genuinely new target. Retain its Missing identity
    // through the same bounded capture and stability check as existing paths.
    if policy.external_test_file_target && !inventory.contains_key(&policy.selected_target.path) {
        let selected = &policy.selected_target.path;
        let key = crate::output::path::path_identity_key_on(Path::new(selected), false, true);
        if inventory.len() >= MAX_CAPTURE_PATHS
            || inventory.keys().any(|path| {
                crate::output::path::path_identity_key_on(Path::new(path), false, true) == key
            })
        {
            ambiguous = true;
        } else {
            inventory.insert(selected.clone(), false);
        }
    }

    let mut paths = BTreeMap::new();
    let mut remaining_file_bytes = MAX_CAPTURE_TOTAL_FILE_BYTES;
    let mut remaining_work_bytes = MAX_CAPTURE_TOTAL_WORK_BYTES;
    #[cfg(windows)]
    let mut unknown_ignored_write_guards = Vec::new();
    #[cfg(windows)]
    let mut expected_write_authorities = Vec::new();
    let explicit_store_scopes = explicit_store_pair_scopes(&policy);
    let identity_started = Instant::now();
    for (path, ignored_path) in inventory {
        // The before-phase serialization lock is an authority artifact, not
        // an agent edit. It is necessarily held while the baseline is
        // captured, so probing its metadata would make every real repair
        // incomparable on Windows.
        if path == "target/ripr/repair-attempts/.before.lock" {
            continue;
        }
        let expected_write = policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(&path));
        let writable_surface = expected_write
            || policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(&path));
        let exact_ignored = (expected_write && !is_bulk_attempt_artifact(&root, &path))
            || policy.selected_target.matches(&path)
            || policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(&path))
            || policy
                .forbidden_paths
                .iter()
                .any(|rule| rule.matches(&path));
        if writable_surface
            && !writable_path_components_are_safe_in(&root, &path, &explicit_store_scopes)?
        {
            ambiguous = true;
        }
        #[cfg(windows)]
        let expected_write_authority = if expected_write {
            match writable_regular_file_authority(&root.join(&path)) {
                Ok(authority) => authority,
                Err(_) => {
                    ambiguous = true;
                    None
                }
            }
        } else {
            None
        };
        #[cfg(windows)]
        if writable_surface
            && !expected_write
            && writable_regular_file_authority(&root.join(&path)).is_err()
        {
            ambiguous = true;
        }
        #[cfg(windows)]
        let unknown_ignored_write_guard = if ignored_path && !expected_write {
            // Windows metadata and sparse samples are only a bounded probe, not
            // content identity. Acquire the no-write/no-delete authority before
            // the first read and retain it for the whole attempt so an ignored
            // file cannot move through an unsampled, metadata-restored edit.
            match open_regular_file_no_follow_with_write_sharing(&root.join(&path), false) {
                Ok(guard) => Some(guard),
                Err(_) => {
                    ambiguous = true;
                    None
                }
            }
        } else {
            None
        };
        let worktree_identity = worktree_identity(
            &root,
            &path,
            &mut remaining_file_bytes,
            &mut remaining_work_bytes,
            ignored_path,
            ignored_path && exact_ignored,
        )?;
        ambiguous |= worktree_identity == WorktreeIdentity::Other;
        #[cfg(windows)]
        if let Some(guard) = unknown_ignored_write_guard {
            unknown_ignored_write_guards.push(guard);
        }
        #[cfg(windows)]
        if let Some(authority) = expected_write_authority {
            expected_write_authorities.push(authority);
        }
        paths.insert(
            path,
            RepositoryPathState {
                index_entry: None,
                worktree_identity,
            },
        );
    }
    if trace_spans {
        trace_persist_latency(
            &format!("{span_prefix}_worktree_identity"),
            identity_started.elapsed(),
        );
    }
    let index_records_started = Instant::now();
    apply_index_records(&mut paths, &mut ambiguous, &index)?;
    if trace_spans {
        trace_persist_latency(
            &format!("{span_prefix}_index_records"),
            index_records_started.elapsed(),
        );
    }

    // A capture is usable only when its repository identity stayed stable
    // while paths and content identities were read.
    let stability_started = Instant::now();
    let stable_head = git_text(&root, &["rev-parse", "--verify", "HEAD"])?;
    let stable_index = git_bytes(&root, &["ls-files", "--stage", "-z"])?;
    let stable_tracked = git_bytes(&root, &["ls-files", "-z"])?;
    let stable_untracked = git_bytes(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let stable_ignored = ignored_inventory(&root, &policy)?;
    let ignored_paths = nul_records(&stable_ignored).collect::<Result<BTreeSet<_>, _>>()?;
    let mut stable_file_bytes = MAX_CAPTURE_TOTAL_FILE_BYTES;
    let mut stable_worktree = true;
    for (path, state) in &paths {
        let identity = worktree_identity(
            &root,
            path,
            &mut stable_file_bytes,
            &mut remaining_work_bytes,
            ignored_paths.contains(path.as_str()),
            ignored_paths.contains(path.as_str())
                && ((!is_bulk_attempt_artifact(&root, path)
                    && policy
                        .expected_operational_writes
                        .iter()
                        .any(|rule| rule.matches(path)))
                    || policy.selected_target.matches(path)
                    || policy
                        .allowed_edit_surface
                        .iter()
                        .any(|rule| rule.matches(path))
                    || policy.forbidden_paths.iter().any(|rule| rule.matches(path))),
        );
        if !matches!(identity, Ok(identity) if identity == state.worktree_identity) {
            stable_worktree = false;
            break;
        }
    }
    if stable_head != head
        || stable_index != index
        || stable_tracked != tracked
        || stable_untracked != untracked
        || stable_ignored != ignored
        || !stable_worktree
    {
        ambiguous = true;
    }
    if trace_spans {
        trace_persist_latency(
            &format!("{span_prefix}_stability_recheck"),
            stability_started.elapsed(),
        );
    }

    Ok(AttemptBaseline {
        root,
        head,
        policy,
        paths,
        ambiguous,
        inline_test_region: None,
        external_test_file_region: None,
        #[cfg(windows)]
        _unknown_ignored_write_guards: unknown_ignored_write_guards,
        #[cfg(windows)]
        _expected_write_authorities: expected_write_authorities,
    })
}

const IGNORED_LISTING: [&str; 5] = [
    "ls-files",
    "--others",
    "--ignored",
    "--exclude-standard",
    "-z",
];

/// Why the build-output precondition failed. Callers that map the hold to a
/// typed refusal match the variant, never the rendered wording.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BuildOutputPreconditionError {
    /// The build directory is not effectively Git-ignored: a deliberate,
    /// recoverable hold that started nothing.
    NotIgnored(String),
    /// The directory could not be inspected or git could not answer.
    Inspection(String),
}

/// Before promising a Rust repair transaction, require Git to ignore the
/// declared build directory itself. Its callers hold the repair-attempt lock,
/// whose creation supplies the directory even before any Cargo build exists.
/// Query the existing directory without a trailing slash: adding one can make
/// a child wildcard look like a whole-directory rule despite reincluded output.
/// Git remains the authority for repository, local, and global excludes.
/// Merely finding some ignored files would accept a partial `target/debug/`
/// rule while Cargo's root-level output still becomes a terminal cage edit.
/// This admission check does not change the inventory or verdict authority.
pub(crate) fn check_build_output_precondition(
    root: &Path,
    policy: &EditCagePolicy,
) -> Result<(), BuildOutputPreconditionError> {
    use BuildOutputPreconditionError::{Inspection, NotIgnored};
    let Some(build_output) = &policy.ignored_build_output else {
        return Ok(());
    };
    let path = root.join(build_output.path());
    let metadata = fs::metadata(&path).map_err(|error| {
        Inspection(format!(
            "inspect build-output directory {} before ignore admission: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_dir() {
        return Err(Inspection(format!(
            "build-output path {} must be an existing directory before ignore admission",
            path.display()
        )));
    }
    let directory = format!("{}/", build_output.path());
    let args = [
        "check-ignore",
        "--no-index",
        "--quiet",
        "--",
        build_output.path(),
    ];
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &args,
        Duration::from_secs(10),
        64 * 1024,
    )
    .map_err(|error| Inspection(String::from(error)))?;
    match output.status.code() {
        Some(0) => Ok(()),
        Some(1) => Err(NotIgnored(format!(
            "Rust repair requires Cargo's build directory `{directory}` to be Git-ignored before the test edit. Add `/{directory}` to the repository's .gitignore (or an equivalent Git exclude rule). A rule for only a child directory is insufficient: Cargo also writes files at the build-directory root."
        ))),
        _ => Err(Inspection(format!(
            "check build-output ignore precondition failed in {}: git {args:?}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

/// Lists the git-ignored paths the cage observes.
///
/// Without a declared `ignored_build_output` this is every ignored path, the
/// historical behavior. With one (Cargo's `target/` for a Rust repair), the
/// ignored contents of that subtree are toolchain build output: running the
/// project tests between the phases rewrites them (fingerprints, dep-info,
/// incremental objects, test binaries), so observing them would turn the
/// documented `cargo test` step into a violation, and a real project's build
/// tree also exceeds the bounded inventory. The exclusion cannot hide a
/// source, test, or configuration edit:
///
/// - it applies only to this ignored listing; tracked paths (`ls-files`) and
///   untracked-not-ignored paths are inventoried separately and in full, even
///   inside the build-output subtree;
/// - every path the policy itself names under the subtree (for example the
///   `target/ripr` operational writes, or a forbidden rule) is listed again,
///   so its identity is still captured;
/// - static analysis never reads the build-output subtree as source
///   (workspace discovery skips `target`), so its bytes cannot move the
///   static evidence a receipt records.
///
/// The positive `.` pathspec keeps the listing fail-closed: if pathspec magic
/// is disabled (`GIT_LITERAL_PATHSPECS`), the exclusion becomes an unmatched
/// literal and the listing degrades to every ignored path. A rule path that
/// Git would read as a wildcard pattern disables the exclusion outright.
fn ignored_inventory(root: &Path, policy: &EditCagePolicy) -> Result<Vec<u8>, String> {
    let Some(build_output) = policy
        .ignored_build_output
        .as_ref()
        .filter(|rule| rule.scope == CagePathScope::Subtree)
    else {
        return git_bytes(root, &IGNORED_LISTING);
    };
    let build_output = build_output.path.as_str();
    let observed_rules = policy_rules(policy)
        .map(|rule| rule.path.as_str())
        .filter(|path| {
            *path == build_output
                || path
                    .strip_prefix(build_output)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
        .collect::<BTreeSet<_>>();
    if has_pathspec_wildcard(build_output)
        || observed_rules
            .iter()
            .any(|path| has_pathspec_wildcard(path))
    {
        return git_bytes(root, &IGNORED_LISTING);
    }
    let exclude = format!(":(exclude){build_output}/");
    let mut records = BTreeSet::new();
    let mut listing = IGNORED_LISTING.to_vec();
    listing.extend(["--", ".", exclude.as_str()]);
    collect_nul_records(&git_bytes(root, &listing)?, &mut records);
    for path in observed_rules {
        let mut listing = IGNORED_LISTING.to_vec();
        listing.extend(["--", path]);
        collect_nul_records(&git_bytes(root, &listing)?, &mut records);
    }
    let mut bytes = Vec::new();
    for record in records {
        bytes.extend_from_slice(&record);
        bytes.push(0);
    }
    Ok(bytes)
}

fn policy_rules(policy: &EditCagePolicy) -> impl Iterator<Item = &CagePathRule> {
    std::iter::once(&policy.selected_target)
        .chain(&policy.allowed_edit_surface)
        .chain(&policy.forbidden_paths)
        .chain(&policy.expected_operational_writes)
}

fn has_pathspec_wildcard(path: &str) -> bool {
    path.contains(['*', '?', '[', '\\'])
}

fn collect_nul_records(bytes: &[u8], records: &mut BTreeSet<Vec<u8>>) {
    records.extend(
        bytes
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
            .map(<[u8]>::to_vec),
    );
}

/// Whether `path` is interpreter or test-runner cache output that running the
/// project's Python tests writes: compiled bytecode under a `__pycache__`
/// directory, files inside the pytest, mypy, ruff, hypothesis and htmlcov
/// cache directories that are neither source, bytecode nor importable
/// extensions (`.so`, `.pyd`, `.pth`), and coverage data at the repository
/// root (`.coverage*`, `coverage.xml`). Matching is by path shape only;
/// callers must keep tracked paths observed, so a tracked file with a
/// cache-like name is never exempted. Importable source never matches: a
/// `.py`/`.pyi` file anywhere (including inside a cache directory), and a
/// sourceless `.pyc` outside `__pycache__` (Python imports it directly).
///
/// Accepted residual (#10801): a hash-based pyc is loaded when its source hash
/// matches (checked-hash) or with no source check (unchecked-hash), so an agent
/// could compile modified production source into `__pycache__` and leave the
/// `.py` untouched, invisible to the cage.
fn is_python_tool_cache(path: &str) -> bool {
    const TOOL_CACHE_DIRS: [&str; 5] = [
        ".pytest_cache",
        ".mypy_cache",
        ".ruff_cache",
        ".hypothesis",
        "htmlcov",
    ];
    let components = path.split('/').collect::<Vec<_>>();
    let Some((file, parents)) = components.split_last() else {
        return false;
    };
    if file.ends_with(".pyc") || file.ends_with(".pyo") {
        return parents.last() == Some(&"__pycache__");
    }
    if parents.iter().any(|dir| TOOL_CACHE_DIRS.contains(dir)) {
        const IMPORTABLE: [&str; 5] = [".py", ".pyi", ".so", ".pyd", ".pth"];
        return !IMPORTABLE.iter().any(|ext| file.ends_with(ext));
    }
    parents.is_empty()
        && (*file == ".coverage" || file.starts_with(".coverage.") || *file == "coverage.xml")
}

/// Whether `path` is inside a Vitest cache directory under a `node_modules`
/// directory: `node_modules/.vite/**` (run-order results) or
/// `node_modules/.vitest-cache/**` (transformed-module cache), at the
/// repository root or any package below it.
///
/// This exemption applies only to the post-verdict currentness recompute,
/// never to the live edit cage: a cache written before the after phase is still
/// refused, because the transformed-module cache is executable data. A cache
/// written after the verdict cannot change the static evidence the receipt
/// describes, which reads committed sources and tests.
fn is_typescript_test_runner_cache(path: &str) -> bool {
    let components = path.split('/').collect::<Vec<_>>();
    components.windows(2).enumerate().any(|(index, pair)| {
        pair[0] == "node_modules"
            && matches!(pair[1], ".vite" | ".vitest-cache")
            && index + 2 < components.len()
    })
}

fn inventory_paths(
    tracked: &[u8],
    untracked: &[u8],
    ignored: &[u8],
    max_paths: usize,
    mut exempt_untracked_or_ignored: impl FnMut(&str) -> bool,
) -> Result<(BTreeMap<String, bool>, bool), String> {
    let mut inventory = BTreeMap::new();
    let mut case_keys = BTreeSet::new();
    let mut ambiguous = false;
    let mut captured_paths = 0usize;
    for (raw_path, ignored_path, from_tracked) in nul_records(tracked)
        .map(|path| (path, false, true))
        .chain(nul_records(untracked).map(|path| (path, false, false)))
        .chain(nul_records(ignored).map(|path| (path, true, false)))
    {
        let raw_path = raw_path?;
        let path = normalize_repo_relative_path(Path::new(&raw_path))?;
        if !from_tracked && exempt_untracked_or_ignored(&path) {
            continue;
        }
        if captured_paths >= max_paths {
            ambiguous = true;
            break;
        }
        captured_paths += 1;
        if !case_keys.insert(crate::output::path::path_identity_key_on(
            Path::new(&path),
            false,
            true,
        )) {
            ambiguous = true;
        }
        if inventory.insert(path, ignored_path).is_some() {
            ambiguous = true;
        }
    }
    Ok((inventory, ambiguous))
}

fn apply_index_records(
    paths: &mut BTreeMap<String, RepositoryPathState>,
    ambiguous: &mut bool,
    index: &[u8],
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for (record_index, record) in nul_records(index).enumerate() {
        if record_index >= MAX_CAPTURE_PATHS {
            *ambiguous = true;
            break;
        }
        let record = record?;
        let Some((metadata, raw_path)) = record.split_once('\t') else {
            return Err(format!(
                "git ls-files emitted malformed index record `{record}`"
            ));
        };
        let path = normalize_repo_relative_path(Path::new(raw_path))?;
        let mut fields = metadata.split_ascii_whitespace();
        let mode = fields.next();
        let object = fields.next();
        let stage = fields.next();
        if mode.is_none() || object.is_none() || stage.is_none() || fields.next().is_some() {
            return Err(format!(
                "git ls-files emitted malformed stage metadata `{metadata}`"
            ));
        }
        if stage != Some("0") || !seen.insert(path.clone()) {
            *ambiguous = true;
        }
        let entry = paths.entry(path).or_insert(RepositoryPathState {
            index_entry: None,
            worktree_identity: WorktreeIdentity::Missing,
        });
        if mode == Some("120000")
            && !matches!(&entry.worktree_identity, WorktreeIdentity::Symlink(_))
        {
            *ambiguous = true;
        }
        entry.index_entry = Some(metadata.to_string());
    }
    Ok(())
}

/// Whether two captured states of one path differ only in line-ending
/// style: the exact digests differ but the CRLF-normalized digests match,
/// with the index entry and executable bit unchanged (#7377). Either side
/// may carry the normalized digest or not — a flip in either direction
/// (LF->CRLF or CRLF->LF) normalizes both sides to the same digest.
fn eol_only_line_ending_flip(old: &RepositoryPathState, new: &RepositoryPathState) -> bool {
    if old.index_entry != new.index_entry {
        return false;
    }
    let (
        WorktreeIdentity::File {
            digest: old_digest,
            executable: old_executable,
            eol_normalized_digest: old_normalized,
        },
        WorktreeIdentity::File {
            digest: new_digest,
            executable: new_executable,
            eol_normalized_digest: new_normalized,
        },
    ) = (&old.worktree_identity, &new.worktree_identity)
    else {
        return false;
    };
    old_executable == new_executable
        && old_digest != new_digest
        && old_normalized.as_deref().unwrap_or(old_digest.as_str())
            == new_normalized.as_deref().unwrap_or(new_digest.as_str())
}

/// Whether Git itself would EOL-normalize `path` in `root`'s repository: the
/// `text` attribute decides when set or unset (`-text`), and `core.autocrlf`
/// decides when the attribute is unspecified (#7377 review). The EOL-only
/// skip in [`delta_from_repository_states_with_overrides`] is only sound for paths Git
/// rewrites: for every other path a byte flip stays visible to `git status`
/// and must keep naming an author in the delta. A probe failure fails
/// closed — the change stays in the delta.
fn git_applies_eol_normalization(root: &Path, path: &str) -> bool {
    // `git check-attr` prints `<path>: text: set|unset|auto|unspecified`;
    // taking the segment after the final colon keeps a colon in the path
    // from spoofing the attribute value.
    let Ok(attrs) = git_text(root, &["check-attr", "text", "--", path]) else {
        return false;
    };
    // `automatic` marks decisions where Git sniffs content before
    // converting: `text=auto` and `core.autocrlf` both leave files Git
    // classifies as binary untouched. A forced `text` attribute rewrites
    // line endings regardless of content, so the NUL gate must not apply
    // there (#7537 review).
    let state = attrs.rsplit(':').next().map(str::trim).unwrap_or_default();
    let (configured, automatic) = match state {
        // `text` rewrites line endings regardless of content or config.
        "set" => (true, false),
        // `-text` never rewrites.
        "unset" => return false,
        // `text=auto` rewrites text content even when `core.autocrlf` is
        // false: the attribute alone opts the file into normalization.
        "auto" => (true, true),
        _ => {
            // Unspecified: `core.autocrlf` decides.
            let Ok(autocrlf) = git_text(root, &["config", "--get", "core.autocrlf"]) else {
                return false;
            };
            (
                !matches!(
                    autocrlf.to_ascii_lowercase().as_str(),
                    "" | "false" | "no" | "off" | "0"
                ),
                true,
            )
        }
    };
    if !configured {
        return false;
    }
    if !automatic {
        return true;
    }
    // Git's automatic conversion is content-gated: files it sniffs as
    // binary (a NUL in the first 8000 bytes, convert.c FIRST_FEW_BYTES)
    // are never rewritten. A CRLF-only change in such a file stays
    // git-visible and must keep naming an author; an unreadable file
    // fails closed the same way (#7377 review).
    let Ok(mut file) = std::fs::File::open(root.join(path)) else {
        return false;
    };
    use std::io::Read as _;
    let mut head = [0u8; 8000];
    let Ok(read) = file.read(&mut head) else {
        return false;
    };
    !head[..read].contains(&0)
}

/// `committed` is the tree diff from the baseline head to the after head
/// when that movement is admitted (empty when HEAD did not move), and `None`
/// when HEAD movement makes the delta incomparable.
fn delta_from_repository_states_with_overrides(
    before: &AttemptBaseline,
    after: &AttemptBaseline,
    committed: Option<&[AttemptPathChange]>,
    overrides: &BTreeMap<String, RepositoryPathState>,
) -> AttemptDelta {
    delta_and_line_ending_only_paths(before, after, committed, overrides).0
}

/// The attempt delta, plus the paths it leaves out as git-invisible
/// line-ending flips (#13833). The list stays outside the delta so the bound
/// delta digest and every receipt binding are unchanged by reporting it.
fn delta_and_line_ending_only_paths(
    before: &AttemptBaseline,
    after: &AttemptBaseline,
    committed: Option<&[AttemptPathChange]>,
    overrides: &BTreeMap<String, RepositoryPathState>,
) -> (AttemptDelta, Vec<String>) {
    let mut changes = Vec::new();
    let mut line_ending_only_paths = Vec::new();
    let paths = before
        .paths
        .keys()
        .chain(after.paths.keys())
        .chain(overrides.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut changed_symlink = false;
    for path in paths {
        // A retained `Missing` identity with no index entry (an absent external
        // test target kept in the capture) is absence, so a file created there
        // reads as Added, not Modified.
        let is_present = |state: &&RepositoryPathState| {
            state.index_entry.is_some()
                || !matches!(state.worktree_identity, WorktreeIdentity::Missing)
        };
        let old = before.paths.get(&path).filter(is_present);
        let new = overrides
            .get(&path)
            .or_else(|| after.paths.get(&path))
            .filter(is_present);
        if old == new {
            continue;
        }
        // A git-invisible line-ending flip (#7377): with `core.autocrlf` a
        // mid-loop checkout or stash pop can rewrite a tracked file's CRLF
        // sequences while `git status` stays clean, so the byte change names
        // no author. Equal normalized digests prove no content moved — but
        // only a path Git itself would normalize can be invisible that way,
        // so the skip is gated on `git check-attr text`/`core.autocrlf`:
        // where Git would not rewrite the path, a deliberate flip is
        // git-visible and must keep naming an author, and a probe failure
        // fails closed the same way. Counting a git-invisible flip as an
        // edit would terminally refuse a production file the agent never
        // touched, and the narrated recovery (`git stash`, undo) cannot
        // address a change Git itself cannot see. A real edit survives
        // normalization and still enters the delta.
        if let (Some(old), Some(new)) = (old, new)
            && eol_only_line_ending_flip(old, new)
            && git_applies_eol_normalization(&before.root, &path)
        {
            line_ending_only_paths.push(path);
            continue;
        }
        let untracked = |state: Option<&RepositoryPathState>| {
            state.is_none_or(|state| state.index_entry.is_none())
        };
        if untracked(old)
            && untracked(new)
            && before
                .policy
                .untracked_build_lockfile
                .as_ref()
                .is_some_and(|rule| rule.matches(&path))
        {
            continue;
        }
        // A baseline saved before the Python cache exemption (#10699) still
        // lists untracked cache files that the filtered after-capture omits,
        // so they would read as deletions. Apply the same exemption to both
        // sides; a tracked path is never exempt.
        if untracked(old)
            && untracked(new)
            && before.policy.expects_python_tool_caches()
            && is_python_tool_cache(&path)
        {
            continue;
        }
        changed_symlink |= old
            .map(|state| matches!(state.worktree_identity, WorktreeIdentity::Symlink(_)))
            .unwrap_or(false)
            || new
                .map(|state| matches!(state.worktree_identity, WorktreeIdentity::Symlink(_)))
                .unwrap_or(false);
        changes.push(match (old, new) {
            (None, Some(_)) => AttemptPathChange::added(path),
            (Some(_), None) => AttemptPathChange::deleted(path),
            (Some(_), Some(_)) => AttemptPathChange::modified(path),
            (None, None) => continue,
        });
    }
    let observed = changes
        .iter()
        .map(|change| change.path.clone())
        .collect::<BTreeSet<_>>();
    changes.extend(
        committed
            .unwrap_or_default()
            .iter()
            .filter(|change| !observed.contains(&change.path))
            .cloned(),
    );
    for change in &mut changes {
        if let Ok(path) = normalize_repo_relative_path(&change.path) {
            change.after_state = overrides
                .get(&path)
                .or_else(|| after.paths.get(&path))
                .cloned();
        }
    }
    let delta = AttemptDelta {
        comparable: before.root == after.root
            && committed.is_some()
            && !before.ambiguous
            && !after.ambiguous
            && !changed_symlink,
        changes,
        inline_test_region: None,
        external_test_file_region: None,
    };
    // A committed change to the same path (admitted descendant commits) is
    // still in the delta, so it is not reported as a line-ending-only skip.
    line_ending_only_paths.retain(|path| !delta.changes.iter().any(|change| &change.path == path));
    (delta, line_ending_only_paths)
}

/// The selected attempt manifest contains the delta digest itself, so its
/// pre-finish bytes cannot be part of that digest. Exclude only this exact
/// manifest's identity, not its path/kind or other operational files. A
/// tracked or authored/forbidden manifest path never receives the exception.
pub(crate) fn omit_attempt_manifest_identity(
    delta: &mut AttemptDelta,
    baseline: &AttemptBaseline,
    manifest_path: &Path,
) -> Result<(), String> {
    let path = normalize_repo_relative_path(manifest_path)?;
    let policy = baseline.policy();
    if baseline.index_entry(&path).is_some()
        || policy.selected_target.matches(&path)
        || policy
            .allowed_edit_surface
            .iter()
            .any(|rule| rule.matches(&path))
        || policy
            .forbidden_paths
            .iter()
            .any(|rule| rule.matches(&path))
        || !policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(&path))
    {
        return Ok(());
    }
    for change in &mut delta.changes {
        if normalize_repo_relative_path(&change.path)? == path
            && change
                .after_state
                .as_ref()
                .is_none_or(|state| state.index_entry.is_none())
        {
            change.after_state = None;
        }
    }
    Ok(())
}

/// Omit only backup files this invocation exclusively created, and only when
/// their captured regular-file bytes still match that invocation's copy. A
/// baseline file, tracked path, authored surface or forbidden path is never
/// eligible. The later cleanup of such a temporary copy must not stale the
/// verdict which was measured while it existed.
pub(crate) fn omit_owned_workflow_backups(
    delta: &mut AttemptDelta,
    baseline: &AttemptBaseline,
    backups: &[(PathBuf, String, bool)],
) -> Result<(), String> {
    for (path, digest, executable) in backups {
        let path = normalize_repo_relative_path(path)?;
        let policy = baseline.policy();
        if baseline.paths.contains_key(&path)
            || policy.selected_target.matches(&path)
            || policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(&path))
            || policy
                .forbidden_paths
                .iter()
                .any(|rule| rule.matches(&path))
            || !policy
                .expected_operational_writes
                .iter()
                .any(|rule| rule.matches(&path))
        {
            continue;
        }
        delta.changes.retain(|change| {
            let owned = normalize_repo_relative_path(&change.path).is_ok_and(|name| name == path)
                && change.kind == AttemptPathChangeKind::Added
                && change.after_state.as_ref().is_some_and(|state| {
                    state.index_entry.is_none()
                        && matches!(&state.worktree_identity, WorktreeIdentity::File { digest: observed, executable: observed_executable, .. } if observed == digest && observed_executable == executable)
                });
            !owned
        });
    }
    Ok(())
}

/// The module-tree scan bundle is the one fixed-name analysis cache file:
/// every Rust check, the after phase included, rewrites it in place with
/// derived data. Binding its bytes would make an ordinary re-check after a
/// finished repair read as drift (#15060). Content-keyed cache entries get
/// new names, so the later-write filter already drops them; this exception is
/// that single file, not the cache directory. It never applies to a tracked,
/// selected, authored or forbidden path, nor to a staged copy, so staging the
/// bundle after the finish still moves the recomputed delta. With
/// `RIPR_CACHE_DIR` set, checks write the bundle elsewhere, so the default
/// path is an ordinary file and keeps its binding.
pub(crate) fn derived_cache_bundle_path(baseline: &AttemptBaseline) -> Option<String> {
    derived_cache_bundle_path_with(
        baseline,
        crate::analysis::seam_cache::cache_base_is_relocated(),
    )
}

fn derived_cache_bundle_path_with(baseline: &AttemptBaseline, relocated: bool) -> Option<String> {
    if relocated {
        return None;
    }
    let path = crate::analysis::seam_cache::module_tree_scan_bundle_default_relative_path();
    let policy = baseline.policy();
    if baseline.index_entry(&path).is_some()
        || policy.selected_target.matches(&path)
        || policy
            .allowed_edit_surface
            .iter()
            .any(|rule| rule.matches(&path))
        || policy
            .forbidden_paths
            .iter()
            .any(|rule| rule.matches(&path))
        || !policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(&path))
    {
        return None;
    }
    Some(path)
}

/// Remove the unstaged derived cache bundle change (see
/// [`derived_cache_bundle_path`]) from `delta`. A staged or renamed change of
/// that path stays, so it still breaks the binding.
pub(crate) fn omit_derived_cache_bundle(delta: &mut AttemptDelta, baseline: &AttemptBaseline) {
    if let Some(path) = derived_cache_bundle_path(baseline) {
        omit_unstaged_change_at(delta, &path);
    }
}

fn omit_unstaged_change_at(delta: &mut AttemptDelta, path: &str) {
    delta.changes.retain(|change| {
        let derived = change.kind != AttemptPathChangeKind::Renamed
            && change.previous_path.is_none()
            && normalize_repo_relative_path(&change.path).is_ok_and(|name| name == path)
            && change
                .after_state
                .as_ref()
                .is_none_or(|state| state.index_entry.is_none());
        !derived
    });
}

/// The compatibility receipt is a single fixed producer output, not a
/// directory exemption. Only an already-bound regular-file change can carry
/// a predecessor witness; all authored, tracked and forbidden paths stay bound.
const RECEIPT_PROJECTION: &str = "target/ripr/reports/agent-receipt.json";

fn eligible_receipt_projection_change<'a>(
    delta: &'a AttemptDelta,
    baseline: &AttemptBaseline,
) -> Option<&'a AttemptPathChange> {
    let policy = baseline.policy();
    if !delta.comparable
        || baseline.index_entry(RECEIPT_PROJECTION).is_some()
        || policy.selected_target.matches(RECEIPT_PROJECTION)
        || policy
            .allowed_edit_surface
            .iter()
            .any(|rule| rule.matches(RECEIPT_PROJECTION))
        || policy
            .forbidden_paths
            .iter()
            .any(|rule| rule.matches(RECEIPT_PROJECTION))
        || !policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(RECEIPT_PROJECTION))
        || !writable_path_components_are_safe(baseline.root(), RECEIPT_PROJECTION).ok()?
    {
        return None;
    }
    let change = delta
        .changes
        .iter()
        .find(|change| change.path == Path::new(RECEIPT_PROJECTION))?;
    if !matches!(
        change.kind,
        AttemptPathChangeKind::Added | AttemptPathChangeKind::Modified
    ) || change.after_state.as_ref()?.index_entry.is_some()
    {
        return None;
    }
    Some(change)
}

/// Match producer-validated receipt bytes against the real captured slot.
/// The caller, not the pathname, must establish the retained receipt's custody.
pub(crate) fn receipt_projection_identity(
    delta: &AttemptDelta,
    baseline: &AttemptBaseline,
    bytes: &[u8],
) -> Option<(AttemptPathChangeKind, bool)> {
    if bytes.len() as u64 > MAX_CAPTURE_FILE_BYTES {
        return None;
    }
    let change = eligible_receipt_projection_change(delta, baseline)?;
    match &change.after_state.as_ref()?.worktree_identity {
        WorktreeIdentity::File {
            digest,
            executable,
            eol_normalized_digest,
        } if *digest == format!("{:x}", Sha256::digest(bytes))
            && *eol_normalized_digest == eol_normalized_file_digest(bytes) =>
        {
            Some((change.kind, *executable))
        }
        _ => None,
    }
}

/// Reconstruct only a bound A-to-B issued receipt replacement. Both receipts
/// must already be validated by the caller. Keep shape, mode, every neighbor,
/// and the original whole-delta digest authoritative; never edit the worktree.
pub(crate) fn reconstruct_receipt_projection(
    delta: &mut AttemptDelta,
    baseline: &AttemptBaseline,
    kind: AttemptPathChangeKind,
    executable: bool,
    predecessor: &[u8],
    issued: &[u8],
) -> bool {
    if predecessor.len() as u64 > MAX_CAPTURE_FILE_BYTES
        || receipt_projection_identity(delta, baseline, issued) != Some((kind, executable))
    {
        return false;
    }
    let Some(change) = delta
        .changes
        .iter_mut()
        .find(|change| change.path == Path::new(RECEIPT_PROJECTION))
    else {
        return false;
    };
    change.after_state = Some(RepositoryPathState {
        index_entry: None,
        worktree_identity: WorktreeIdentity::File {
            digest: format!("{:x}", Sha256::digest(predecessor)),
            executable,
            eol_normalized_digest: eol_normalized_file_digest(predecessor),
        },
    });
    true
}

/// Removes from a recomputed `delta` the command-owned output that appeared
/// only after a verdict was bound: a change whose path is an expected
/// operational write (the `target/ripr` reports, workflow, and cache files a
/// later `ripr` command writes) and nothing else, and that the bound verdict
/// did not list. Such a path can never satisfy or violate the cage: it is not
/// the selected target, not an authored edit surface, and not a forbidden
/// path, so it only adds a `changed_paths` entry. Every other change is kept,
/// so an edit to a source, test, forbidden, or authored path after the bind,
/// or the disappearance of a bound change, still moves the recomputed delta.
#[cfg(test)]
pub(crate) fn without_later_operational_writes(
    policy: &EditCagePolicy,
    delta: &AttemptDelta,
    bound_changed_paths: &[String],
) -> AttemptDelta {
    without_later_operational_writes_protecting(policy, delta, bound_changed_paths, &[])
}

pub(crate) fn without_later_operational_writes_protecting(
    policy: &EditCagePolicy,
    delta: &AttemptDelta,
    bound_changed_paths: &[String],
    protected_paths: &[&str],
) -> AttemptDelta {
    let operational_only = |path: &str| {
        policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(path))
            && !policy.selected_target.matches(path)
            && !policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(path))
            && !policy.forbidden_paths.iter().any(|rule| rule.matches(path))
    };
    let expects_ts_caches = policy.expects_typescript_test_runner_caches();
    AttemptDelta {
        comparable: delta.comparable,
        inline_test_region: delta.inline_test_region.clone(),
        external_test_file_region: delta.external_test_file_region.clone(),
        changes: delta
            .changes
            .iter()
            .filter(|change| {
                let later_output = change.kind != AttemptPathChangeKind::Renamed
                    && normalize_repo_relative_path(&change.path).is_ok_and(|path| {
                        (operational_only(&path)
                            || (expects_ts_caches && is_typescript_test_runner_cache(&path)))
                            && !bound_changed_paths.contains(&path)
                            && !protected_paths.contains(&path.as_str())
                    });
                !later_output
            })
            .cloned()
            .collect(),
    }
}

fn canonical_repository_root(root: &Path) -> Result<PathBuf, String> {
    let requested = fs::canonicalize(root)
        .map_err(|err| format!("canonicalize repository root {}: {err}", root.display()))?;
    let top = git_text(&requested, &["rev-parse", "--show-toplevel"])?;
    let top =
        fs::canonicalize(&top).map_err(|err| format!("canonicalize Git top-level {top}: {err}"))?;
    if requested != top {
        return Err(not_exact_top_level_message(&requested, &top));
    }
    Ok(requested)
}

fn not_exact_top_level_message(requested: &Path, top: &Path) -> String {
    format!(
        "attempt root {} is not the exact Git top-level {}; repair attempts run from the top-level, so rerun `ripr check --root {}` and use the repair command it prints",
        requested.display(),
        top.display(),
        crate::agent::loop_commands::shell_arg(&top.display().to_string())
    )
}

/// The Git top-level a repair attempt would need when `root` is a proper
/// subdirectory of its work tree, `None` for the exact top-level, for a root
/// that is its own Cargo project outside the enclosing workspace, or when Git
/// cannot say (those cases keep the attempt's own refusals). The before-phase
/// entry uses it to refuse a subdirectory `--root` before writing anything;
/// surfaces that print a repair start should share it too (#15488). It asks Git exactly as
/// [`canonical_repository_root`] does (same command, environment and deadline),
/// so check never withholds a start the cage would accept, for example under
/// an exported `GIT_DIR`.
pub(crate) fn enclosing_git_top_level_above(root: &Path) -> Option<PathBuf> {
    let top = exact_git_top_level_above(root)?;
    let requested = fs::canonicalize(root).ok()?;
    // A root that is its own Cargo project nested inside another Cargo
    // project is a standalone repository for repair-start purposes, not a
    // subdirectory of the enclosing work tree (#15488). Requiring the
    // enclosing top-level to be a Cargo project too keeps a bare Git repo's
    // `crate/` subdirectory (no root Cargo.toml) refused, and the monorepo
    // Python `backend/` (no Cargo.toml) refused, while a fixture `input/`
    // keeps its start without the harness faking a Git top-level.
    //
    // A workspace member is the exception: the enclosing workspace claims it,
    // so it is still a subdirectory of the work tree the attempt refuses, and
    // printing its start would offer a command that refuses at the before
    // phase. Only a project the enclosing workspace does not claim is its own
    // root.
    if requested.join("Cargo.toml").is_file()
        && top.join("Cargo.toml").is_file()
        && !enclosing_workspace_claims(&top, &requested)
    {
        return None;
    }
    Some(top)
}

/// The Git top-level above `root` when `root` is not exactly it, asked as
/// [`canonical_repository_root`] asks (the attempt's own refusal, with no
/// standalone-Cargo-project exception). `None` at the top-level, or when Git
/// cannot say.
pub(crate) fn exact_git_top_level_above(root: &Path) -> Option<PathBuf> {
    let requested = fs::canonicalize(root).ok()?;
    let top = git_text(&requested, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = fs::canonicalize(&top).ok()?;
    (requested != top).then_some(top)
}

/// Whether the Cargo workspace rooted at `top` claims `root` as one of its
/// packages. A nested Cargo project the enclosing workspace does not claim is
/// a standalone project; one it claims is a member, and a member root is still
/// a subdirectory of the work tree the attempt refuses (#15488).
///
/// Fails closed (`true`) whenever the answer is not positively established: an
/// unreadable or unparsable manifest, a root outside `top`, or a member
/// pattern this matcher cannot decide keeps the root a subdirectory root, so
/// no start is printed that the attempt would refuse.
fn enclosing_workspace_claims(top: &Path, root: &Path) -> bool {
    let Ok(manifest) = fs::read_to_string(top.join("Cargo.toml")) else {
        return true;
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&manifest) else {
        return true;
    };
    let Some(workspace) = parsed.get("workspace") else {
        // No `[workspace]` table: the enclosing manifest is a single package,
        // so a nested Cargo project is not part of it.
        return false;
    };
    // A package that names this workspace explicitly joins it even when no
    // member pattern matches.
    if let Ok(package) = fs::read_to_string(root.join("Cargo.toml"))
        && let Ok(package) = toml::from_str::<toml::Value>(&package)
        && package
            .get("package")
            .and_then(|package| package.get("workspace"))
            .is_some()
    {
        return true;
    }
    let Ok(relative) = root.strip_prefix(top) else {
        return true;
    };
    let relative = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let patterns = |key: &str| -> Vec<String> {
        workspace
            .get(key)
            .and_then(|value| value.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    if patterns("exclude")
        .iter()
        .any(|pattern| member_pattern_covers(pattern, &relative))
    {
        return false;
    }
    patterns("members")
        .iter()
        .any(|pattern| member_pattern_covers(pattern, &relative))
}

/// Whether a Cargo `[workspace] members`/`exclude` pattern covers the
/// workspace-relative `relative` path. Cargo patterns are globs; this matcher
/// decides the literal and single-trailing-glob shapes the repository uses and
/// treats any other glob as covering, so an undecidable pattern keeps the root
/// a subdirectory root rather than printing a start the attempt would refuse.
fn member_pattern_covers(pattern: &str, relative: &str) -> bool {
    let pattern = pattern.trim_end_matches('/');
    if let Some(prefix) = pattern
        .strip_suffix("/**")
        .or_else(|| pattern.strip_suffix("/*"))
    {
        return relative == prefix || relative.starts_with(&format!("{prefix}/"));
    }
    if pattern.contains(['*', '?', '[']) {
        return true;
    }
    relative == pattern
}

/// The cage's refusal text for a non-top-level attempt root, produced before
/// any attempt state is written.
pub(crate) fn subdirectory_attempt_root_refusal(root: &Path) -> Option<String> {
    let top = enclosing_git_top_level_above(root)?;
    let requested = fs::canonicalize(root).ok()?;
    Some(not_exact_top_level_message(&requested, &top))
}

/// Repository-relative prefix of the repair-attempt store, the only place
/// `write_bytes_atomic` publishes by hard link and so the only place a staged
/// publication pair can legitimately appear.
const ATTEMPT_STORE_PREFIX: &str = "target/ripr/repair-attempts/";

fn writable_path_components_are_safe(root: &Path, relative: &str) -> Result<bool, String> {
    writable_path_components_are_safe_in(root, relative, &[])
}

/// The explicit attempt store's retained subtree, when the policy carries one.
/// The only operational write the product declares besides the `target/ripr`
/// subtree is an explicit `--store` outside `target/ripr`
/// (`include_explicit_store_operational_write`), so a subtree operational rule
/// outside `target/ripr` is that store's `<store>/<attempt>` directory. Exact
/// rules and anything under `target/ripr` never qualify (#13553).
fn explicit_store_pair_scopes(policy: &EditCagePolicy) -> Vec<&CagePathRule> {
    policy
        .expected_operational_writes
        .iter()
        .filter(|rule| {
            rule.scope == CagePathScope::Subtree
                && rule.path != "target/ripr"
                && !rule.path.starts_with("target/ripr/")
        })
        .collect()
}

fn writable_path_components_are_safe_in(
    root: &Path,
    relative: &str,
    explicit_store_scopes: &[&CagePathRule],
) -> Result<bool, String> {
    let mut current = root.to_path_buf();
    for component in relative.split('/') {
        current.push(component);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            Err(err) => {
                return Err(format!(
                    "inspect writable path {}: {err}",
                    current.display()
                ));
            }
        };
        if metadata.file_type().is_symlink() || is_windows_reparse_point(&metadata) {
            return Ok(false);
        }
        // Only the Unix hard-link check below reads the explicit store scopes.
        #[cfg(not(unix))]
        let _ = explicit_store_scopes;
        #[cfg(unix)]
        if metadata.is_file() {
            use std::os::unix::fs::MetadataExt as _;
            // The staged-pair exemption exists for the attempt store's exclusive
            // publisher only. A source or any other writable path with a
            // `<stem>.tmp-<digits>-<digits>` twin is an unaccounted second name
            // and stays refused (#12847).
            if metadata.nlink() != 1
                && !((relative.starts_with(ATTEMPT_STORE_PREFIX)
                    || explicit_store_scopes
                        .iter()
                        .any(|rule| rule.matches(relative)))
                    && links_are_staged_publication_pair(&current, &metadata)?)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// True when every hard link of `metadata`'s file lives in its own directory
/// and is the immutable destination plus the `<stem>.tmp-<pid>-<nonce>` staging
/// name that `write_bytes_atomic` links into place before removing. A process
/// stopped or terminated between the link and the removal leaves exactly this pair
/// behind, and it aliases nothing outside the governed directory. Any other
/// link (another directory, another name, an extra count) stays refused. When
/// the listing shows a single name for the inode (a publisher finished after the
/// caller read the link count), a fresh stat of the path decides: one link, same
/// device and inode, is safe; anything else stays refused (#12848).
#[cfg(unix)]
fn links_are_staged_publication_pair(path: &Path, metadata: &fs::Metadata) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt as _;
    let Some(parent) = path.parent() else {
        return Ok(false);
    };
    let mut names = Vec::new();
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(_) => return Ok(false),
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return Ok(false);
        };
        let Ok(candidate) = fs::symlink_metadata(entry.path()) else {
            // Removed between listing and inspection: the pair is changing.
            continue;
        };
        if candidate.is_file()
            && candidate.dev() == metadata.dev()
            && candidate.ino() == metadata.ino()
        {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                return Ok(false);
            };
            names.push(name);
        }
    }
    // A concurrently completing publisher unlinks its staging name after the
    // caller read `nlink`. Re-read it after the listing: when the listing and
    // the fresh count agree on a single remaining name, the pair is gone and
    // the path has one link, which is safe; any other disagreement stays
    // ambiguous and refused (#12848).
    if names.len() == 1 {
        let Ok(fresh) = fs::symlink_metadata(path) else {
            return Ok(false);
        };
        return Ok(fresh.is_file()
            && fresh.dev() == metadata.dev()
            && fresh.ino() == metadata.ino()
            && fresh.nlink() == 1);
    }
    if u64::try_from(names.len()).ok() != Some(metadata.nlink()) || names.len() != 2 {
        return Ok(false);
    }
    let (Some(destination), Some(staging)) = (
        names.iter().find(|name| !is_staging_name(name)),
        names.iter().find(|name| is_staging_name(name)),
    ) else {
        return Ok(false);
    };
    let stem = Path::new(destination)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(destination);
    Ok(staging.strip_prefix(stem).is_some_and(is_staging_suffix))
}

/// True when `directory` holds a `<name>.tmp-<pid>-<nonce>` staging name, the
/// residue of a publication stopped between its link and its removal. A
/// directory that cannot be read counts as having residue: currentness fails
/// closed.
pub(crate) fn directory_has_staged_publication_residue(directory: &Path) -> bool {
    match fs::read_dir(directory) {
        Ok(entries) => entries.into_iter().any(|entry| match entry {
            Ok(entry) => entry.file_name().to_str().is_none_or(is_staging_name),
            Err(_) => true,
        }),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// The `<name>.tmp-<pid>-<nonce>` staging names in `directory`, sorted, so a
/// refusal can name the file whose removal restores currentness. A directory
/// that cannot be read yields none: the caller already failed closed on it.
pub(crate) fn staged_publication_residue_names(directory: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| is_staging_name(name))
        .collect();
    names.sort();
    names
}

fn is_staging_name(name: &str) -> bool {
    name.rsplit_once(".tmp-")
        .is_some_and(|(_, tail)| is_staging_suffix(&format!(".tmp-{tail}")))
}

/// `.tmp-<pid>-<nonce>` with decimal digits only.
fn is_staging_suffix(rest: &str) -> bool {
    rest.strip_prefix(".tmp-")
        .and_then(|tail| tail.split_once('-'))
        .is_some_and(|(pid, nonce)| {
            !pid.is_empty()
                && !nonce.is_empty()
                && pid.bytes().all(|byte| byte.is_ascii_digit())
                && nonce.bytes().all(|byte| byte.is_ascii_digit())
        })
}

pub(crate) fn workflow_path_components_are_safe(
    root: &Path,
    relative: &Path,
) -> Result<bool, String> {
    writable_path_components_are_safe(root, &normalize_repo_relative_path(relative)?)
}

#[cfg(windows)]
fn is_windows_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_windows_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn writable_regular_file_authority(
    path: &Path,
) -> Result<Option<winsafe::guard::CloseHandleGuard<winsafe::HFILE>>, String> {
    use winsafe::{HFILE, co};

    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("inspect writable path {}: {err}", path.display())),
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || is_windows_reparse_point(&metadata)
    {
        return Err(format!(
            "writable path {} is not a regular non-reparse file",
            path.display()
        ));
    }
    let path = path
        .to_str()
        .ok_or_else(|| "writable Windows path is not valid UTF-8".to_string())?;
    let (handle, _) = HFILE::CreateFile(
        path,
        co::GENERIC::READ,
        Some(co::FILE_SHARE::READ | co::FILE_SHARE::WRITE),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map_err(|err| format!("open writable file authority {path}: {err}"))?;
    let information = handle
        .GetFileInformationByHandle()
        .map_err(|err| format!("inspect writable file authority {path}: {err}"))?;
    if information.nNumberOfLinks != 1 {
        return Err(format!(
            "writable path {path} has {} hard links",
            information.nNumberOfLinks
        ));
    }
    Ok(Some(handle))
}

fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    let bytes = git_bytes(root, args)?;
    String::from_utf8(bytes)
        .map(|value| value.trim().to_string())
        .map_err(|err| format!("git {args:?} emitted non-UTF-8 output: {err}"))
}

/// Name the likely cause of an ambiguous baseline when untracked files that
/// `.gitignore` does not cover exceed the exact-capture budget (#15902).
///
/// The cage snapshots untracked, unignored files exactly, bounded by
/// [`MAX_CAPTURE_FILE_BYTES`] per file and [`MAX_CAPTURE_TOTAL_FILE_BYTES`] in
/// total. An installed dependency tree such as `node_modules/` that the
/// repository forgot to ignore runs past that budget, and the attempt can then
/// never be scored. This is diagnostic text only: it reads sizes after the
/// baseline was captured, changes no verdict, and returns `None` whenever the
/// untracked files alone do not explain the ambiguity or Git cannot answer.
pub(crate) fn oversized_untracked_cause(root: &Path) -> Option<String> {
    let untracked = git_bytes(root, &["ls-files", "--others", "--exclude-standard", "-z"]).ok()?;
    let mut total_bytes = 0u64;
    let mut files = 0usize;
    // Top-level entry (`dir/` or a root-level file) -> (bytes, largest file).
    let mut by_entry: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for record in nul_records(&untracked).take(MAX_CAPTURE_PATHS) {
        let path = record.ok()?;
        let Ok(metadata) = std::fs::symlink_metadata(root.join(path)) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        files += 1;
        total_bytes = total_bytes.saturating_add(metadata.len());
        let entry = match path.split_once('/') {
            Some((directory, _)) => format!("{directory}/"),
            None => path.to_string(),
        };
        let (bytes, largest_file) = by_entry.entry(entry).or_default();
        *bytes = bytes.saturating_add(metadata.len());
        *largest_file = (*largest_file).max(metadata.len());
    }
    // Over the total budget, the entry holding the most bytes is the one to
    // ignore. Within it, only a single file past the per-file limit can be
    // the cause, so name the entry that holds that file: ignoring a larger
    // but harmless directory would leave the baseline ambiguous.
    let over_total = total_bytes > MAX_CAPTURE_TOTAL_FILE_BYTES;
    let (entry, _) = by_entry
        .into_iter()
        .map(|(entry, (bytes, largest_file))| {
            (entry, if over_total { bytes } else { largest_file })
        })
        .filter(|(_, weight)| over_total || *weight > MAX_CAPTURE_FILE_BYTES)
        .max_by(|left, right| left.1.cmp(&right.1).then_with(|| right.0.cmp(&left.0)))?;
    const MIB: u64 = 1024 * 1024;
    let size = format!("{} MiB", total_bytes.div_ceil(MIB));
    let budget = MAX_CAPTURE_TOTAL_FILE_BYTES / MIB;
    let per_file = MAX_CAPTURE_FILE_BYTES / MIB;
    let place = if over_total {
        format!(", the largest share under `{entry}`")
    } else {
        format!(", and `{entry}` holds a file over the per-file limit")
    };
    Some(format!(
        "likely cause of the ambiguous baseline: {files} untracked file(s) that .gitignore does not cover hold {size}{place}. ripr snapshots tracked and untracked files exactly, up to {budget} MiB in total and {per_file} MiB per file, so committing them does not help. To get a scorable attempt, make Git ignore `{entry}`: add it to .git/info/exclude, or commit a .gitignore rule for it (an uncommitted .gitignore edit would itself be refused as a change outside the test). Then run the same --phase before command again."
    ))
}

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        args,
        Duration::from_secs(10),
        4 * 1024 * 1024,
    )?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(format!(
        "git {args:?} failed in {}: {}",
        root.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

fn nul_records(bytes: &[u8]) -> impl Iterator<Item = Result<&str, String>> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            std::str::from_utf8(record)
                .map_err(|err| format!("Git path record is not UTF-8: {err}"))
        })
}

/// Digest of the CRLF-normalized bytes, or `None` when the file carries no
/// CRLF sequence (normalization would be the identity, so the exact digest
/// already proves content identity). Only CRLF pairs move: a lone `\r` is
/// content, matching Git's `core.autocrlf` semantics (#7377).
fn eol_normalized_file_digest(bytes: &[u8]) -> Option<String> {
    if !bytes.windows(2).any(|pair| pair == b"\r\n") {
        return None;
    }
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(position) = rest.windows(2).position(|pair| pair == b"\r\n") {
        normalized.extend_from_slice(&rest[..position]);
        normalized.push(b'\n');
        rest = &rest[position + 2..];
    }
    normalized.extend_from_slice(rest);
    Some(format!("{:x}", Sha256::digest(&normalized)))
}

/// Largest retained attempt-store file still hashed exactly. Manifests,
/// receipts and packets stay under it; sibling attempts bind their exact bytes.
const ATTEMPT_STORE_EXACT_MAX_BYTES: u64 = 1024 * 1024;

/// A large retained repair-attempt artifact (`target/ripr/repair-attempts/**`,
/// such as a `before.repo-exposure.json` snapshot). Each attempt retains about
/// 9 MB of these on a ~1000-seam repository; hashing every retained byte
/// exactly spent the shared capture budget, so after a handful of attempts
/// every new baseline came back ambiguous and the attempt could not be scored.
/// They get the same bounded identity as other ignored files. The rule reads
/// only the path and the file length, so baseline and after captures treat
/// an unchanged file identically; a file crossing the size threshold between
/// captures changes identity and fails closed.
fn is_bulk_attempt_artifact(root: &Path, path: &str) -> bool {
    path.starts_with(ATTEMPT_STORE_PREFIX)
        && fs::symlink_metadata(root.join(path)).is_ok_and(|metadata| {
            metadata.is_file() && metadata.len() > ATTEMPT_STORE_EXACT_MAX_BYTES
        })
}

fn worktree_identity(
    root: &Path,
    relative: &str,
    remaining_file_bytes: &mut u64,
    remaining_work_bytes: &mut u64,
    ignored_path: bool,
    exact_ignored_path: bool,
) -> Result<WorktreeIdentity, String> {
    let path = root.join(relative);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WorktreeIdentity::Missing);
        }
        Err(err) => return Err(format!("inspect {}: {err}", path.display())),
    };
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(&path)
            .map_err(|err| format!("read symlink {}: {err}", path.display()))?;
        return Ok(WorktreeIdentity::Symlink(target));
    }
    if metadata.is_file() {
        if ignored_path && !exact_ignored_path {
            return bounded_ignored_file_identity(&path, &metadata, remaining_work_bytes);
        }
        if metadata.len() > MAX_CAPTURE_FILE_BYTES
            || metadata.len() > *remaining_file_bytes
            || metadata.len() > *remaining_work_bytes
        {
            return Ok(WorktreeIdentity::Other);
        }
        let file = match open_regular_file_no_follow(&path) {
            Ok(file) => file,
            Err(_) => return Ok(WorktreeIdentity::Other),
        };
        let opened_metadata = file
            .metadata()
            .map_err(|err| format!("inspect opened file {}: {err}", path.display()))?;
        if !opened_metadata.is_file()
            || opened_metadata.len() > MAX_CAPTURE_FILE_BYTES
            || !same_file_object(&metadata, &opened_metadata)
        {
            return Ok(WorktreeIdentity::Other);
        }
        let mut bytes = Vec::new();
        file.take(MAX_CAPTURE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| format!("read bounded content from {}: {err}", path.display()))?;
        if bytes.len() as u64 > MAX_CAPTURE_FILE_BYTES {
            return Ok(WorktreeIdentity::Other);
        }
        *remaining_file_bytes = remaining_file_bytes.saturating_sub(bytes.len() as u64);
        *remaining_work_bytes = remaining_work_bytes.saturating_sub(bytes.len() as u64);
        let rechecked = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => return Ok(WorktreeIdentity::Other),
        };
        if !rechecked.is_file() || !same_file_object(&opened_metadata, &rechecked) {
            return Ok(WorktreeIdentity::Other);
        }
        return Ok(WorktreeIdentity::File {
            digest: format!("{:x}", Sha256::digest(&bytes)),
            executable: is_executable(&opened_metadata),
            eol_normalized_digest: eol_normalized_file_digest(&bytes),
        });
    }
    Ok(WorktreeIdentity::Other)
}

fn bounded_ignored_file_identity(
    path: &Path,
    initial_metadata: &fs::Metadata,
    remaining_work_bytes: &mut u64,
) -> Result<WorktreeIdentity, String> {
    let mut file = match open_regular_file_no_follow(path) {
        Ok(file) => file,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    let opened_metadata = file
        .metadata()
        .map_err(|err| format!("inspect opened ignored file {}: {err}", path.display()))?;
    let initial_snapshot = match bounded_file_snapshot(initial_metadata) {
        Ok(snapshot) => snapshot,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    let opened_snapshot = match bounded_file_snapshot(&opened_metadata) {
        Ok(snapshot) => snapshot,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    if !opened_metadata.is_file()
        || !same_file_object(initial_metadata, &opened_metadata)
        || opened_snapshot != initial_snapshot
    {
        return Ok(WorktreeIdentity::Other);
    }

    let len = opened_snapshot.len;
    let mut sample_offsets = BTreeSet::new();
    sample_offsets.insert(0);
    sample_offsets.insert(len / 4);
    sample_offsets.insert(len / 2);
    sample_offsets.insert(len.saturating_mul(3) / 4);
    sample_offsets.insert(len.saturating_sub(IGNORED_FILE_SAMPLE_BYTES));
    let sample_work = sample_offsets
        .iter()
        .map(|offset| IGNORED_FILE_SAMPLE_BYTES.min(len.saturating_sub(*offset)))
        .sum::<u64>();
    if sample_work > *remaining_work_bytes {
        return Ok(WorktreeIdentity::Other);
    }
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());
    for offset in sample_offsets {
        let sample_len = IGNORED_FILE_SAMPLE_BYTES.min(len.saturating_sub(offset));
        hasher.update(offset.to_le_bytes());
        hasher.update(sample_len.to_le_bytes());
        if sample_len == 0 {
            continue;
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|err| format!("seek bounded ignored file {}: {err}", path.display()))?;
        let mut sample = vec![0_u8; sample_len as usize];
        file.read_exact(&mut sample)
            .map_err(|err| format!("read bounded ignored file {}: {err}", path.display()))?;
        hasher.update(sample);
    }
    *remaining_work_bytes = remaining_work_bytes.saturating_sub(sample_work);

    let final_handle_metadata = file
        .metadata()
        .map_err(|err| format!("reinspect opened ignored file {}: {err}", path.display()))?;
    let final_path_metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    let final_handle_snapshot = match bounded_file_snapshot(&final_handle_metadata) {
        Ok(snapshot) => snapshot,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    let final_path_snapshot = match bounded_file_snapshot(&final_path_metadata) {
        Ok(snapshot) => snapshot,
        Err(_) => return Ok(WorktreeIdentity::Other),
    };
    if !final_path_metadata.is_file()
        || !same_file_object(&opened_metadata, &final_handle_metadata)
        || !same_file_object(&opened_metadata, &final_path_metadata)
        || final_handle_snapshot != opened_snapshot
        || final_path_snapshot != opened_snapshot
    {
        return Ok(WorktreeIdentity::Other);
    }

    Ok(WorktreeIdentity::IgnoredFileProbe {
        sample_digest: format!("{:x}", hasher.finalize()),
        snapshot: opened_snapshot,
    })
}

fn bounded_file_snapshot(metadata: &fs::Metadata) -> Result<BoundedFileSnapshot, String> {
    let modified = metadata
        .modified()
        .map_err(|err| format!("read file modification time: {err}"))?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("file modification time predates UNIX epoch: {err}"))?;
    Ok(BoundedFileSnapshot {
        len: metadata.len(),
        modified,
        executable: is_executable(metadata),
        #[cfg(unix)]
        change_seconds: {
            use std::os::unix::fs::MetadataExt as _;
            metadata.ctime()
        },
        #[cfg(unix)]
        change_nanoseconds: {
            use std::os::unix::fs::MetadataExt as _;
            metadata.ctime_nsec()
        },
        #[cfg(windows)]
        creation_time: {
            use std::os::windows::fs::MetadataExt as _;
            metadata.creation_time()
        },
        #[cfg(windows)]
        file_attributes: {
            use std::os::windows::fs::MetadataExt as _;
            metadata.file_attributes()
        },
    })
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    false
}

fn open_regular_file_no_follow(path: &Path) -> Result<fs::File, std::io::Error> {
    open_regular_file_no_follow_with_write_sharing(path, true)
}

fn open_regular_file_no_follow_with_write_sharing(
    path: &Path,
    share_write: bool,
) -> Result<fs::File, std::io::Error> {
    #[cfg(not(windows))]
    let _ = share_write;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // Linux O_NOFOLLOW | O_NONBLOCK. The nonblocking bit prevents FIFO or
        // device replacement from stalling capture before handle validation.
        options.custom_flags(0x0002_0000 | 0x0000_0800);
    }
    #[cfg(all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // Darwin O_NOFOLLOW | O_NONBLOCK.
        options.custom_flags(0x0000_0100 | 0x0000_0004);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_FLAG_OPEN_REPARSE_POINT keeps a replacement symlink from being
        // followed; opened-handle metadata below then rejects the reparse point.
        // Sharing read/write but not delete prevents rename/replacement while
        // the capture handle is alive.
        let share_mode = if share_write {
            0x0000_0001 | 0x0000_0002
        } else {
            0x0000_0001
        };
        options.custom_flags(0x0020_0000).share_mode(share_mode);
    }
    #[cfg(not(any(
        windows,
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )))]
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "safe no-follow capture is unsupported on this target",
        ));
    }
    options.open(path)
}

#[cfg(unix)]
pub(crate) fn same_file_object(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(windows)]
pub(crate) fn same_file_object(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    // Stable Rust does not expose Windows file IDs. OPEN_REPARSE_POINT keeps
    // link replacement from being followed; compare the strongest stable
    // handle/path snapshot fields before and after the bounded read.
    left.file_attributes() == right.file_attributes()
        && left.creation_time() == right.creation_time()
        && left.last_write_time() == right.last_write_time()
        && left.file_size() == right.file_size()
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn same_file_object(_left: &fs::Metadata, _right: &fs::Metadata) -> bool {
    false
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CagePathScope {
    Exact,
    Subtree,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CagePathRuleWire")]
pub(crate) struct CagePathRule {
    path: String,
    scope: CagePathScope,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CagePathRuleWire {
    path: String,
    scope: CagePathScope,
}

impl TryFrom<CagePathRuleWire> for CagePathRule {
    type Error = String;

    fn try_from(wire: CagePathRuleWire) -> Result<Self, Self::Error> {
        Self::new(Path::new(&wire.path), wire.scope)
    }
}

impl CagePathRule {
    pub(crate) fn exact(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::new(path.as_ref(), CagePathScope::Exact)
    }

    pub(crate) fn subtree(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::new(path.as_ref(), CagePathScope::Subtree)
    }

    fn new(path: &Path, scope: CagePathScope) -> Result<Self, String> {
        Ok(Self {
            path: normalize_repo_relative_path(path)?,
            scope,
        })
    }

    /// The normalized repository-relative rule path, for consumers that
    /// restate the retained edit surface in binding records.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn matches(&self, candidate: &str) -> bool {
        match self.scope {
            CagePathScope::Exact => candidate == self.path,
            CagePathScope::Subtree => {
                candidate == self.path
                    || candidate
                        .strip_prefix(&self.path)
                        .is_some_and(|tail| tail.starts_with('/'))
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct EditCagePolicy {
    pub(crate) selected_target: CagePathRule,
    pub(crate) allowed_edit_surface: Vec<CagePathRule>,
    pub(crate) forbidden_paths: Vec<CagePathRule>,
    /// Command-declared generated or receipt writes that may occur alongside
    /// the authored test edit. They never satisfy `selected_target` movement.
    pub(crate) expected_operational_writes: Vec<CagePathRule>,
    /// Toolchain build-output subtree (Cargo's `target` for a Rust repair)
    /// whose git-ignored contents are expected build output rather than
    /// edits. Only the ignored listing is narrowed; see `ignored_inventory`.
    /// Absent in baselines captured before this field existed, which keep
    /// observing every ignored path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ignored_build_output: Option<CagePathRule>,
    /// Toolchain lockfile (Cargo's workspace-root `Cargo.lock` for a Rust
    /// repair) that the build writes when it resolves dependencies. While Git
    /// does not track it, before and after, creating or rewriting it is build
    /// state rather than an edit and is left out of the delta; a tracked,
    /// staged, or committed lockfile change stays observed in full. Absent in
    /// baselines captured before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) untracked_build_lockfile: Option<CagePathRule>,
    /// The selected target is a production Rust file whose authored edit is
    /// confined to its one governed inline `#[cfg(test)]` module (#5210).
    /// The before phase refuses unless that module is captured, and the
    /// verdict is compliant only when the inline region validator admits the
    /// edit as a pure insertion of test functions. Absent (false) in every
    /// other policy, which keeps their serialized form unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) inline_test_module_target: bool,
    /// The selected target is an external Rust test-surface file whose authored
    /// edit must be a pure insertion of new test functions (#8710).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) external_test_file_target: bool,
    /// The external test-file target is the entry file of a Cargo `[[test]]`
    /// target the package manifest declares outside the test layouts
    /// (`[[test]] path = "spec/pricing.rs"`, #15910). The policy constructor
    /// read the manifest; the baseline capture reads it again. Only ever set
    /// together with `external_test_file_target`. Absent (false) in every
    /// other policy, which keeps their serialized form unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) declared_cargo_test_target: bool,
    /// The producer-owned new-test proposal this attempt follows (#13203),
    /// recorded in the retained baseline policy. Absent for an existing-test
    /// repair, which keeps every other policy's serialized form unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) new_test_proposal: Option<FollowedNewTestProposal>,
}

/// The proposal an attempt follows: its kind and the one file it names. The
/// file is always the policy's selected target; the baseline refuses a policy
/// where they differ.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct FollowedNewTestProposal {
    pub(crate) kind: crate::analysis::new_test_target::NewTestKind,
    pub(crate) file: String,
}

impl EditCagePolicy {
    /// A Python repair runs pytest between the test edit and the next ripr
    /// command, which writes interpreter and test-runner caches. Those are
    /// expected output, as Cargo's build directory is for a Rust repair
    /// (#10699). Derived from the selected target so the serialized policy
    /// and older baselines keep their shape; only untracked or git-ignored
    /// cache-shaped paths are exempt, never a tracked file.
    pub(crate) fn expects_python_tool_caches(&self) -> bool {
        matches!(
            Path::new(self.selected_target.path())
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("py" | "pyi")
        )
    }

    /// A TypeScript or JavaScript repair is followed by the project's test run,
    /// which writes Vitest caches. Only the post-verdict currentness reading
    /// excludes them (see [`is_typescript_test_runner_cache`]).
    pub(crate) fn expects_typescript_test_runner_caches(&self) -> bool {
        matches!(
            Path::new(self.selected_target.path())
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
        )
    }

    pub(crate) fn allows_path(&self, path: &str) -> bool {
        self.allowed_edit_surface
            .iter()
            .any(|rule| rule.matches(path))
            || self
                .expected_operational_writes
                .iter()
                .any(|rule| rule.matches(path))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditCageVerdictStatus {
    Compliant,
    Violated,
    Incomparable,
}

impl EditCageVerdictStatus {
    /// The serialized spelling of the verdict status, for refusals that must
    /// use the same vocabulary the manifest and cage records serialize
    /// (#4332). One owner beside the enum so the serde rename and this label
    /// cannot drift.
    pub(crate) fn as_label(self) -> &'static str {
        match self {
            EditCageVerdictStatus::Compliant => "compliant",
            EditCageVerdictStatus::Violated => "violated",
            EditCageVerdictStatus::Incomparable => "incomparable",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditCageViolationKind {
    InvalidOrEscapingPath,
    InvalidDelta,
    InvalidPolicy,
    ForbiddenPath,
    OutsideAllowedSurface,
    SelectedTargetNotChanged,
    UnexpectedDeletionOrRename,
    OutsideInlineTestRegion,
    /// The followed new-test proposal no longer describes the repository: an
    /// integration file that already existed, or an inline target created
    /// rather than edited (#13203).
    StaleNewTestProposal,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub(crate) struct EditCageViolation {
    pub(crate) kind: EditCageViolationKind,
    pub(crate) path: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct EditCageVerdict {
    pub(crate) status: EditCageVerdictStatus,
    pub(crate) changed_paths: Vec<String>,
    pub(crate) violations: Vec<EditCageViolation>,
}

pub(crate) fn evaluate_edit_cage(policy: &EditCagePolicy, delta: &AttemptDelta) -> EditCageVerdict {
    let delta_violations = validate_delta(delta);
    if !delta.comparable || !delta_violations.is_empty() {
        let (changed_paths, mut violations) = normalized_audit_paths(delta);
        violations.extend(delta_violations);
        violations.extend(validate_policy(policy));
        violations.sort();
        violations.dedup();
        return EditCageVerdict {
            status: EditCageVerdictStatus::Incomparable,
            changed_paths,
            violations,
        };
    }

    let policy_violations = validate_policy(policy);
    if !policy_violations.is_empty() {
        let (changed_paths, mut violations) = normalized_audit_paths(delta);
        violations.extend(policy_violations);
        violations.sort();
        violations.dedup();
        return EditCageVerdict {
            status: EditCageVerdictStatus::Incomparable,
            changed_paths,
            violations,
        };
    }

    let mut changed_paths = Vec::new();
    let mut violations = Vec::new();
    let mut selected_target_changed = false;

    for change in &delta.changes {
        evaluate_change(
            policy,
            change,
            &mut selected_target_changed,
            &mut changed_paths,
            &mut violations,
        );
    }

    if !selected_target_changed {
        violations.push(EditCageViolation {
            kind: EditCageViolationKind::SelectedTargetNotChanged,
            path: policy.selected_target.path.clone(),
            reason: "the attempt did not change its selected test target".to_string(),
        });
    } else if policy.inline_test_module_target {
        // A production file is the target only through its inline test
        // module: the change is compliant only with an admitted observation
        // of exactly that file. A missing observation fails closed.
        let admitted = delta
            .inline_test_region
            .as_ref()
            .is_some_and(|observation| {
                observation.admitted && observation.path == policy.selected_target.path
            });
        if !admitted {
            let detail = delta
                .inline_test_region
                .as_ref()
                .map(|observation| {
                    format!(
                        "`mod {}`: {}",
                        observation.module,
                        observation.reason.as_deref().unwrap_or("not admitted")
                    )
                })
                .unwrap_or_else(|| "the inline test region was not observed".to_string());
            violations.push(EditCageViolation {
                kind: EditCageViolationKind::OutsideInlineTestRegion,
                path: policy.selected_target.path.clone(),
                reason: format!(
                    "the edit is not a pure insertion of test functions into the selected file's inline test module ({detail}); production code, the module declaration, and existing tests must stay byte-identical"
                ),
            });
        }
    } else if policy.external_test_file_target {
        let admitted = delta
            .external_test_file_region
            .as_ref()
            .is_some_and(|observation| {
                observation.admitted && observation.path == policy.selected_target.path
            });
        if !admitted {
            let detail = delta
                .external_test_file_region
                .as_ref()
                .map(|observation| {
                    observation
                        .reason
                        .as_deref()
                        .unwrap_or("not admitted")
                        .to_string()
                })
                .unwrap_or_else(|| "the external test file was not observed".to_string());
            violations.push(EditCageViolation {
                kind: EditCageViolationKind::OutsideInlineTestRegion,
                path: policy.selected_target.path.clone(),
                reason: format!(
                    "the edit is not a pure insertion of test functions into the selected external test file ({detail}); existing tests must stay byte-identical"
                ),
            });
        }
    }

    if let Some(proposal) = &policy.new_test_proposal {
        violations.extend(proposal_violations(policy, proposal, delta));
    }

    changed_paths.sort();
    changed_paths.dedup();
    violations.sort();
    violations.dedup();

    EditCageVerdict {
        status: if violations.is_empty() {
            EditCageVerdictStatus::Compliant
        } else {
            EditCageVerdictStatus::Violated
        },
        changed_paths,
        violations,
    }
}

/// Verdict-time check of the followed proposal against the observed delta: an
/// integration proposal is realized only by a file the attempt created, and an
/// inline proposal only by editing an existing file. Anything else leaves the
/// proposal stale, so the attempt is refused rather than credited.
fn proposal_violations(
    policy: &EditCagePolicy,
    proposal: &FollowedNewTestProposal,
    delta: &AttemptDelta,
) -> Vec<EditCageViolation> {
    use crate::analysis::new_test_target::NewTestKind;
    delta
        .changes
        .iter()
        .filter(|change| {
            policy.selected_target.matches(&change.path.to_string_lossy())
                && matches!(
                    (proposal.kind, change.kind),
                    (NewTestKind::Integration, AttemptPathChangeKind::Modified)
                        | (NewTestKind::InlineUnit, AttemptPathChangeKind::Added)
                )
        })
        .map(|change| EditCageViolation {
            kind: EditCageViolationKind::StaleNewTestProposal,
            path: change.path.to_string_lossy().to_string(),
            reason: match proposal.kind {
                NewTestKind::Integration => "the proposal named a new integration test file, but the path already existed before the attempt".to_string(),
                NewTestKind::InlineUnit => "the proposal named an existing file's inline test module, but the attempt created the file".to_string(),
            },
        })
        .collect()
}

/// True when an `OutsideInlineTestRegion` refusal reports that the selected
/// file does not parse after the attempt's edit: the region-observation
/// detail embedded the `unparseable` label (#8991). The observation parses the
/// whole file, so the label cannot say whether the syntax error is in the
/// newly written test or in production code beside it; the renderer names the
/// file and leads with the plain fix-the-syntax-error statement on this case
/// only, and every other refusal keeps its existing narration. The label
/// vocabulary is owned by `inline_test_region`'s `reason_label`; the
/// `` `mod <name>`: <label> `` detail spelling is owned by `evaluate_edit_cage`
/// above, so a module name (a Rust identifier) can never smuggle the marker in.
pub(crate) fn refusal_is_unparseable_selected_file(violation: &EditCageViolation) -> bool {
    violation.kind == EditCageViolationKind::OutsideInlineTestRegion
        && violation.reason.contains("`: unparseable)")
}

fn validate_delta(delta: &AttemptDelta) -> Vec<EditCageViolation> {
    delta
        .changes
        .iter()
        .filter_map(|change| {
            let shape_is_valid = matches!(
                (change.kind, change.previous_path.is_some()),
                (AttemptPathChangeKind::Renamed, true)
                    | (
                        AttemptPathChangeKind::Added
                            | AttemptPathChangeKind::Modified
                            | AttemptPathChangeKind::Deleted,
                        false
                    )
            );
            (!shape_is_valid).then(|| EditCageViolation {
                kind: EditCageViolationKind::InvalidDelta,
                path: change.path.to_string_lossy().to_string(),
                reason: if change.kind == AttemptPathChangeKind::Renamed {
                    "a renamed path change requires previous_path".to_string()
                } else {
                    format!(
                        "a {} path change must not carry previous_path",
                        path_change_kind_name(change.kind)
                    )
                },
            })
        })
        .collect()
}

fn evaluate_change(
    policy: &EditCagePolicy,
    change: &AttemptPathChange,
    selected_target_changed: &mut bool,
    changed_paths: &mut Vec<String>,
    violations: &mut Vec<EditCageViolation>,
) {
    let paths = change
        .previous_path
        .iter()
        .map(|path| {
            (
                path.as_path(),
                change.kind == AttemptPathChangeKind::Renamed,
                change.kind == AttemptPathChangeKind::Renamed,
            )
        })
        .chain(std::iter::once((
            change.path.as_path(),
            change.kind == AttemptPathChangeKind::Deleted,
            change.kind != AttemptPathChangeKind::Renamed,
        )));
    for (raw_path, is_removed_side, is_target_movement) in paths {
        let path = match normalize_repo_relative_path(raw_path) {
            Ok(path) => path,
            Err(reason) => {
                violations.push(EditCageViolation {
                    kind: EditCageViolationKind::InvalidOrEscapingPath,
                    path: raw_path.to_string_lossy().to_string(),
                    reason,
                });
                continue;
            }
        };
        changed_paths.push(path.clone());
        evaluate_normalized_path(
            policy,
            path,
            is_removed_side,
            is_target_movement,
            selected_target_changed,
            violations,
        );
    }
}

fn evaluate_normalized_path(
    policy: &EditCagePolicy,
    path: String,
    is_removed_side: bool,
    is_target_movement: bool,
    selected_target_changed: &mut bool,
    violations: &mut Vec<EditCageViolation>,
) {
    if policy.selected_target.matches(&path) {
        *selected_target_changed |= is_target_movement;
        if is_removed_side {
            violations.push(EditCageViolation {
                kind: EditCageViolationKind::UnexpectedDeletionOrRename,
                path: path.clone(),
                reason: "the selected repair target was deleted or renamed".to_string(),
            });
        }
    }

    if policy
        .forbidden_paths
        .iter()
        .any(|rule| rule.matches(&path))
    {
        violations.push(EditCageViolation {
            kind: EditCageViolationKind::ForbiddenPath,
            path,
            reason: "the changed path matches an explicit forbidden rule".to_string(),
        });
        return;
    }

    let authored_edit_allowed = policy
        .allowed_edit_surface
        .iter()
        .any(|rule| rule.matches(&path));
    let operational_write_allowed = policy
        .expected_operational_writes
        .iter()
        .any(|rule| rule.matches(&path));
    if !authored_edit_allowed && !operational_write_allowed {
        violations.push(EditCageViolation {
            kind: EditCageViolationKind::OutsideAllowedSurface,
            path,
            reason: "the changed path is outside the allowed edit surface and expected operational writes"
                .to_string(),
        });
    }
}

fn validate_policy(policy: &EditCagePolicy) -> Vec<EditCageViolation> {
    let mut violations = Vec::new();
    let selected_path = policy.selected_target.path.clone();
    if policy.selected_target.scope != CagePathScope::Exact {
        violations.push(invalid_policy_violation(
            &selected_path,
            "the selected target must be one exact repository-relative path",
        ));
    }
    if !policy
        .allowed_edit_surface
        .iter()
        .any(|rule| rule.matches(&selected_path))
    {
        violations.push(invalid_policy_violation(
            &selected_path,
            "the selected target is outside the authored edit surface",
        ));
    }
    if policy
        .expected_operational_writes
        .iter()
        .any(|rule| rule.matches(&selected_path))
    {
        violations.push(invalid_policy_violation(
            &selected_path,
            "the selected target overlaps an expected operational write",
        ));
    }
    if policy
        .forbidden_paths
        .iter()
        .any(|rule| rule.matches(&selected_path))
    {
        violations.push(invalid_policy_violation(
            &selected_path,
            "the selected target overlaps an explicit forbidden path",
        ));
    }
    if let Some(proposal) = &policy.new_test_proposal {
        use crate::analysis::new_test_target::NewTestKind;
        if proposal.file != selected_path {
            violations.push(invalid_policy_violation(
                &selected_path,
                "the followed new-test proposal names a file other than the selected target",
            ));
        }
        if (proposal.kind == NewTestKind::InlineUnit) != policy.inline_test_module_target {
            violations.push(invalid_policy_violation(
                &selected_path,
                "the followed new-test proposal kind disagrees with the selected target's inline-module confinement",
            ));
        }
    }
    if policy.inline_test_module_target
        && Path::new(&selected_path).extension() != Some(std::ffi::OsStr::new("rs"))
    {
        violations.push(invalid_policy_violation(
            &selected_path,
            "an inline test-module target must be a Rust source file",
        ));
    }
    if policy.declared_cargo_test_target
        && (!policy.external_test_file_target
            || crate::analysis::is_test_surface_path(&selected_path))
    {
        violations.push(invalid_policy_violation(
            &selected_path,
            "a manifest-declared test target must be an external test file outside the test layouts",
        ));
    }
    if policy.external_test_file_target {
        if !crate::analysis::is_test_surface_path(&selected_path)
            && !policy.declared_cargo_test_target
        {
            violations.push(invalid_policy_violation(
                &selected_path,
                "an external test-file target must be a test-surface path",
            ));
        }
        if Path::new(&selected_path).extension() != Some(std::ffi::OsStr::new("rs")) {
            violations.push(invalid_policy_violation(
                &selected_path,
                "an external test-file target must be a Rust source file",
            ));
        }
        if policy.inline_test_module_target {
            violations.push(invalid_policy_violation(
                &selected_path,
                "a target cannot be both an inline test-module file and an external test file",
            ));
        }
    }
    if let Some(build_output) = &policy.ignored_build_output {
        if build_output.scope != CagePathScope::Subtree {
            violations.push(invalid_policy_violation(
                &build_output.path,
                "the ignored build output must be a subtree rule",
            ));
        }
        if build_output.matches(&selected_path) {
            violations.push(invalid_policy_violation(
                &selected_path,
                "the selected target lies inside the ignored build output",
            ));
        }
    }
    if let Some(lockfile) = &policy.untracked_build_lockfile {
        if lockfile.scope != CagePathScope::Exact {
            violations.push(invalid_policy_violation(
                &lockfile.path,
                "the untracked build lockfile must be one exact repository-relative path",
            ));
        }
        if lockfile.matches(&selected_path) {
            violations.push(invalid_policy_violation(
                &selected_path,
                "the selected target is the untracked build lockfile",
            ));
        }
    }
    violations
}

fn invalid_policy_violation(path: &str, reason: &str) -> EditCageViolation {
    EditCageViolation {
        kind: EditCageViolationKind::InvalidPolicy,
        path: path.to_string(),
        reason: reason.to_string(),
    }
}

fn normalized_audit_paths(delta: &AttemptDelta) -> (Vec<String>, Vec<EditCageViolation>) {
    let mut changed_paths = Vec::new();
    let mut violations = Vec::new();
    for raw_path in delta.changes.iter().flat_map(|change| {
        change
            .previous_path
            .iter()
            .map(PathBuf::as_path)
            .chain(std::iter::once(change.path.as_path()))
    }) {
        match normalize_repo_relative_path(raw_path) {
            Ok(path) => changed_paths.push(path),
            Err(reason) => violations.push(EditCageViolation {
                kind: EditCageViolationKind::InvalidOrEscapingPath,
                path: raw_path.to_string_lossy().to_string(),
                reason,
            }),
        }
    }
    changed_paths.sort();
    changed_paths.dedup();
    violations.sort();
    violations.dedup();
    (changed_paths, violations)
}

fn path_change_kind_name(kind: AttemptPathChangeKind) -> &'static str {
    match kind {
        AttemptPathChangeKind::Added => "added",
        AttemptPathChangeKind::Modified => "modified",
        AttemptPathChangeKind::Deleted => "deleted",
        AttemptPathChangeKind::Renamed => "renamed",
    }
}

/// The repository-relative spelling the cage compares. A backslash is a
/// separator only where the platform reads it as one: on Unix it is a
/// file-name byte, and folding it to `/` made the capture look for
/// `src/a/b.rs` when Git tracked `src/a\b.rs`, so an edit to that file was
/// never observed (#15908).
fn normalize_repo_relative_path(path: &Path) -> Result<String, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| "path is not valid UTF-8".to_string())?;
    #[cfg(not(unix))]
    let raw = raw.replace('\\', "/");
    if raw.trim().is_empty() {
        return Err("path is empty".to_string());
    }
    // Fail closed on Windows-shaped roots and traversal on every host: a
    // name like `\\server\share\x.rs` or `..\x.rs` is a legal Unix file
    // name, but no repair needs one, and admitting it would let the same
    // text escape the repository on Windows.
    if raw.split(['/', '\\']).any(|segment| segment == "..") {
        return Err("path contains parent traversal".to_string());
    }
    if raw.starts_with(['/', '\\'])
        || raw
            .as_bytes()
            .get(1)
            .is_some_and(|separator| *separator == b':')
    {
        return Err("path is rooted or carries a drive/UNC prefix".to_string());
    }

    let mut parts = Vec::new();
    for component in Path::new(&raw).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                let part = part
                    .to_str()
                    .ok_or_else(|| "path component is not valid UTF-8".to_string())?;
                if !part.is_empty() {
                    parts.push(part.to_string());
                }
            }
            Component::ParentDir => return Err("path contains parent traversal".to_string()),
            Component::RootDir | Component::Prefix(_) => {
                return Err("path is not repository-relative".to_string());
            }
        }
    }
    if parts.is_empty() {
        return Err("path contains no repository-relative component".to_string());
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {

    #[test]
    fn operation_markers_decide_the_path_commit_operation() {
        // #16440: Git's own order. A merge blocks first, then a pick (a
        // rebase pick only under `rebase-merge` with an equal `REBASE_HEAD`),
        // then a revert; a plain rebase stop allows a path commit; any other
        // answer shape is an error the callers treat as unverified.
        let answer = ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD\n.git/reftable";
        let heads = |cherry: &'static str, rebase: &'static str| {
            move |path: &str| -> Result<String, String> {
                if path.ends_with("CHERRY_PICK_HEAD") {
                    Ok(format!("{cherry}\n"))
                } else if path.ends_with("REBASE_HEAD") {
                    Ok(rebase.to_string())
                } else {
                    Err(format!("unexpected read of {path}"))
                }
            }
        };
        let decide = |present: &'static [&'static str], cherry, rebase| {
            operation_from_markers(
                answer,
                move |path| Ok(present.iter().any(|marker| path.ends_with(marker))),
                heads(cherry, rebase),
            )
        };
        let with = |present| decide(present, "c1", "r1");
        assert_eq!(with(&[]), Ok(None));
        assert_eq!(with(&["MERGE_HEAD"]), Ok(Some(PathCommitOperation::Merge)));
        assert_eq!(
            with(&["CHERRY_PICK_HEAD"]),
            Ok(Some(PathCommitOperation::CherryPick))
        );
        assert_eq!(
            with(&["REVERT_HEAD"]),
            Ok(Some(PathCommitOperation::Revert))
        );
        // A rebase stop with no merge or pick marker keeps the commit.
        assert_eq!(with(&["rebase-merge", "REBASE_HEAD"]), Ok(None));
        assert_eq!(with(&["rebase-apply"]), Ok(None));
        // A merge beside a rebase state (`git rebase -r` stopped on a
        // conflicted merge) blocks first, as Git checks it first.
        assert_eq!(
            with(&[
                "rebase-merge",
                "MERGE_HEAD",
                "CHERRY_PICK_HEAD",
                "REBASE_HEAD"
            ]),
            Ok(Some(PathCommitOperation::Merge))
        );
        assert_eq!(
            with(&["rebase-apply", "MERGE_HEAD"]),
            Ok(Some(PathCommitOperation::Merge))
        );
        // A revert begun at a rebase stop still blocks.
        assert_eq!(
            with(&["rebase-merge", "REVERT_HEAD", "REBASE_HEAD"]),
            Ok(Some(PathCommitOperation::Revert))
        );
        // `CHERRY_PICK_HEAD` beside a rebase state: Git refuses the path
        // commit, naming a rebase only under `rebase-merge` with an equal
        // `REBASE_HEAD`, and a cherry-pick otherwise. The heads are compared
        // without their newline.
        let rebase_pick = &["rebase-merge", "CHERRY_PICK_HEAD", "REBASE_HEAD"];
        assert_eq!(
            decide(rebase_pick, "abc", "abc\n"),
            Ok(Some(PathCommitOperation::RebasePick))
        );
        assert_eq!(
            decide(rebase_pick, "abc", "def\n"),
            Ok(Some(PathCommitOperation::CherryPick))
        );
        assert_eq!(
            decide(
                &["rebase-apply", "CHERRY_PICK_HEAD", "REBASE_HEAD"],
                "abc",
                "abc"
            ),
            Ok(Some(PathCommitOperation::CherryPick))
        );
        // A `break` or `exec` stop leaves no `REBASE_HEAD`: a pick there is a
        // cherry-pick, read without the absent head.
        assert_eq!(
            operation_from_markers(
                answer,
                |path| Ok(path.ends_with("rebase-merge") || path.ends_with("CHERRY_PICK_HEAD")),
                |path| Err(format!("unexpected read of {path}")),
            ),
            Ok(Some(PathCommitOperation::CherryPick))
        );
        // A present head that cannot be read is an error, never "no
        // operation".
        assert_eq!(
            operation_from_markers(
                answer,
                |path| {
                    Ok(path.ends_with("rebase-merge")
                        || path.ends_with("CHERRY_PICK_HEAD")
                        || path.ends_with("REBASE_HEAD"))
                },
                |path| if path.ends_with("REBASE_HEAD") {
                    Err("read .git/REBASE_HEAD: permission denied".to_string())
                } else {
                    Ok("abc".to_string())
                },
            ),
            Err("read .git/REBASE_HEAD: permission denied".to_string())
        );
        let unexpected = |answer: &str| {
            operation_from_markers(answer, |_| Ok(true), |_| Ok(String::new()))
                .map_err(|error| error.starts_with("unexpected git-path answer"))
        };
        assert_eq!(unexpected(".git/MERGE_HEAD"), Err(true));
        assert_eq!(unexpected(""), Err(true));
        // The five-row answer from before `REBASE_HEAD` was asked, and the
        // six-row one from before `reftable` was asked, are refused.
        assert_eq!(
            unexpected(
                ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD"
            ),
            Err(true)
        );
        assert_eq!(
            unexpected(
                ".git/rebase-merge\n.git/rebase-apply\n.git/MERGE_HEAD\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD"
            ),
            Err(true)
        );
        // #16653: under the reftable backend the absence of the pick and
        // revert markers as files establishes nothing, so an answer with no
        // pick or revert file present is an error, before any head is read.
        // `MERGE_HEAD` stays a file there, so a merge is still named.
        assert_eq!(
            with(&["reftable"]).map_err(|error| error.contains("reftable")),
            Err(true)
        );
        assert_eq!(
            with(&["reftable", "rebase-merge"]).map_err(|error| error.contains("reftable")),
            Err(true)
        );
        assert_eq!(
            with(&["reftable", "MERGE_HEAD"]),
            Ok(Some(PathCommitOperation::Merge))
        );
        // A blank row inside the answer, and a presence test that cannot
        // answer, are errors too: neither establishes "no operation".
        let blank = ".git/rebase-merge\n.git/rebase-apply\n\n.git/CHERRY_PICK_HEAD\n.git/REVERT_HEAD\n.git/REBASE_HEAD\n.git/reftable";
        assert_eq!(
            operation_from_markers(blank, |_| Ok(false), |_| Ok(String::new()))
                .map_err(|error| error.starts_with("blank git-path row")),
            Err(true)
        );
        assert_eq!(
            operation_from_markers(
                answer,
                |path| if path.ends_with("MERGE_HEAD") {
                    Err("permission denied".to_string())
                } else {
                    Ok(false)
                },
                |_| Ok(String::new()),
            ),
            Err("permission denied".to_string())
        );
    }
    use super::*;
    use crate::testing::fixture_git::fixture_git_ok as git_ok;
    use serde::de::DeserializeOwned;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn persist_latency_trace_line_keeps_the_phase_spelling() {
        assert_eq!(
            persist_latency_trace_line("baseline_git_inventory", Duration::from_millis(7)),
            "ripr_persist_latency phase=baseline_git_inventory status=ok duration_ms=7"
        );
    }

    #[test]
    fn capture_trace_labels_keep_baseline_and_reevaluate_distinct() {
        // #6917: the after-phase recapture must never aggregate as
        // baseline work. The CLI journey tests pin the emitted lines;
        // this pins the label contract itself.
        assert_eq!(CaptureTraceLabel::Baseline.as_str(), "baseline");
        assert_eq!(CaptureTraceLabel::Reevaluation.as_str(), "reevaluate");
    }

    #[test]
    fn eol_normalized_digest_tracks_crlf_only() -> Result<(), String> {
        // An LF-only file: normalization would be the identity, so no
        // normalized digest is retained and the exact digest already proves
        // content identity.
        if let Some(digest) = eol_normalized_file_digest(b"pub fn price() {}\n") {
            return Err(format!(
                "an LF-only file recorded a normalized digest: {digest}"
            ));
        }
        // A CRLF file: the normalized digest is the digest of the LF bytes,
        // which is what a flip to LF (or from LF) must compare equal to.
        let normalized = eol_normalized_file_digest(b"pub fn price() {}\r\n")
            .ok_or_else(|| "a CRLF file must record a normalized digest".to_string())?;
        let lf_digest = format!("{:x}", Sha256::digest(b"pub fn price() {}\n"));
        if normalized != lf_digest {
            return Err("the normalized digest must equal the LF digest".to_string());
        }
        // A lone `\r` is content, not a line ending: it must not normalize
        // away, or an autocrlf comparison could mask a real byte change.
        if eol_normalized_file_digest(b"pub fn price() {}\r").is_some() {
            return Err("a lone carriage return must not normalize away".to_string());
        }
        Ok(())
    }

    /// #9823: N re-evaluations of one worktree under one policy inside a
    /// scope capture it once, and every reading still sees the same delta.
    /// Negative controls: an edit made after the scope ends is observed by
    /// the next scope (the memo never outlives a status call), a differing
    /// policy recaptures, and with no scope every evaluation captures.
    #[test]
    fn reevaluation_scope_shares_one_capture_without_hiding_later_edits() -> Result<(), String> {
        let fixture = git_fixture("reevaluation-memo")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        let edited = "fn boundary() {}\n\n#[test]\nfn focused() {}\n";
        let changed_paths = |baseline: &AttemptBaseline| -> Result<Vec<String>, String> {
            let (delta, _) = evaluate_repository_edit_cage_with_delta(baseline)?;
            Ok(delta
                .changes
                .iter()
                .map(|change| change.path.display().to_string())
                .collect())
        };
        {
            let scope = ReevaluationMemoScope::begin();
            let first = changed_paths(&baseline)?;
            let second = changed_paths(&baseline)?;
            let third = changed_paths(&baseline)?;
            if scope.captures() != 1 || first != second || second != third {
                return Err(format!(
                    "three same-policy readings must share one capture: {} captures",
                    scope.captures()
                ));
            }
            // A second baseline for the same root and policy shares it too.
            let other = capture_attempt_baseline(&fixture.root, &policy()?)?;
            changed_paths(&other)?;
            if scope.captures() != 1 {
                return Err("an equal-policy baseline must reuse the capture".to_string());
            }
            // A differing policy recaptures.
            let mut wider = policy()?;
            wider
                .allowed_edit_surface
                .push(CagePathRule::exact("tests/extra.rs")?);
            let differing = capture_attempt_baseline(&fixture.root, &wider)?;
            changed_paths(&differing)?;
            if scope.captures() != 2 {
                return Err("a differing policy must recapture".to_string());
            }
        }
        // The edit lands after the scope: the next scope observes it.
        fs::write(fixture.root.join("tests/pricing.rs"), edited)
            .map_err(|err| format!("write focused test edit: {err}"))?;
        {
            let scope = ReevaluationMemoScope::begin();
            let after_edit = changed_paths(&baseline)?;
            if scope.captures() != 1 || !after_edit.iter().any(|path| path == "tests/pricing.rs") {
                return Err(format!(
                    "a new scope must observe the edit, saw {after_edit:?}"
                ));
            }
        }
        // Control: with no scope, every evaluation captures on its own.
        let outside = changed_paths(&baseline)?;
        if !outside.iter().any(|path| path == "tests/pricing.rs") {
            return Err("an unscoped evaluation must observe the edit".to_string());
        }
        Ok(())
    }

    /// #9823: a failed capture is never kept, so a scope cannot turn a
    /// transient capture error into a cached answer.
    #[test]
    fn reevaluation_scope_does_not_cache_a_failed_capture() -> Result<(), String> {
        let fixture = git_fixture("reevaluation-memo-error")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        let scope = ReevaluationMemoScope::begin();
        fs::remove_dir_all(&fixture.root).map_err(|err| format!("remove fixture root: {err}"))?;
        if evaluate_repository_edit_cage_with_delta(&baseline).is_ok() {
            return Err("a capture without a worktree must fail".to_string());
        }
        if scope.captures() != 0 {
            return Err("a failed capture must not be counted or kept".to_string());
        }
        Ok(())
    }

    /// A `core.autocrlf` line-ending flip between the before and after
    /// phases is git-invisible and names no author: the cage compares
    /// CRLF-normalized digests for the changed-path decision, so flipping a
    /// forbidden production file's endings LF->CRLF beside a real test edit
    /// must not enter the delta or refuse the file (#7377), while a real
    /// content change to the same file still does. The skip is only sound
    /// because Git itself rewrites the path here (`core.autocrlf true`): the
    /// fixture shares `autocrlf false`, so this test opts its repository in
    /// before the baseline captures.
    #[test]
    fn eol_only_flip_of_a_forbidden_file_is_not_an_edit() -> Result<(), String> {
        let fixture = git_fixture("eol-flip")?;
        git_ok(&fixture.root, &["config", "core.autocrlf", "true"])?;
        let policy = policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        // The focused test edit the attempt exists for.
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
        )
        .map_err(|err| format!("write focused test edit: {err}"))?;
        // The checkout-rewrite flip: only the production file's endings move.
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
            .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err(format!(
                "the EOL flip entered the delta as an edit: {delta:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Compliant {
            return Err(format!(
                "the EOL flip moved the verdict beside a real test edit: {verdict:?}"
            ));
        }
        // #13833: the skip is reported beside the verdict, naming exactly the
        // flipped file and not the real test edit.
        let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
            &baseline,
            HeadMovement::RequireBaselineHead,
            None,
        )?;
        if line_ending_only != vec!["src/pricing.rs".to_string()] {
            return Err(format!(
                "the EOL flip must be reported as line-ending-only: {line_ending_only:?}"
            ));
        }
        // Control: a real content change to the same file still enters the
        // delta and still refuses as a forbidden path.
        fs::write(
            fixture.root.join("src/pricing.rs"),
            "pub fn price() { /* real change */ }\r\n",
        )
        .map_err(|err| format!("rewrite production file with a real change: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if !delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err("a real edit to the flipped file must enter the delta".to_string());
        }
        let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
            &baseline,
            HeadMovement::RequireBaselineHead,
            None,
        )?;
        if !line_ending_only.is_empty() {
            return Err(format!(
                "a real edit must not be reported as line-ending-only: {line_ending_only:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Violated
            || !verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
        {
            return Err(format!(
                "a real edit must still refuse as a forbidden path: {verdict:?}"
            ));
        }
        Ok(())
    }

    /// Control for the EOL skip gate: when Git would NOT normalize the path
    /// (`core.autocrlf false` and no `text` attribute, the shared fixture's
    /// spelling), a deliberate LF->CRLF flip of a forbidden file stays
    /// visible to `git status` and must keep naming an author: it enters the
    /// delta and refuses as a forbidden path instead of being silently
    /// skipped (#7377 review).
    #[test]
    fn eol_flip_without_git_normalization_remains_an_edit() -> Result<(), String> {
        let fixture = git_fixture("eol-flip-visible")?;
        let policy = policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
            .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if !delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err(format!("a git-visible EOL flip left the delta: {delta:?}"));
        }
        let (_, _, _, line_ending_only) = evaluate_repository_edit_cage_with_captured_digest(
            &baseline,
            HeadMovement::RequireBaselineHead,
            None,
        )?;
        if !line_ending_only.is_empty() {
            return Err(format!(
                "a git-visible EOL flip must not be reported as skipped: {line_ending_only:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Violated
            || !verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
        {
            return Err(format!(
                "a git-visible EOL flip must refuse as a forbidden path: {verdict:?}"
            ));
        }
        Ok(())
    }

    /// `text=auto` opts a file into normalization even when
    /// `core.autocrlf` is false (#7377 review): the attribute alone makes
    /// an LF->CRLF flip of a text file git-invisible, so the skip must
    /// fire and the verdict stays Compliant beside the real test edit.
    #[test]
    fn eol_flip_with_text_auto_is_skipped_even_when_autocrlf_false() -> Result<(), String> {
        let fixture = git_fixture("eol-flip-text-auto")?;
        fs::write(fixture.root.join(".gitattributes"), "*.rs text=auto\n")
            .map_err(|err| format!("write attributes: {err}"))?;
        git_ok(&fixture.root, &["add", ".gitattributes"])?;
        git_ok(&fixture.root, &["commit", "-qm", "attributes"])?;
        let policy = policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        // The focused test edit the attempt exists for.
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
        )
        .map_err(|err| format!("write focused test edit: {err}"))?;
        // The attribute-driven rewrite: only the production file's endings move.
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn price() {}\r\n")
            .map_err(|err| format!("rewrite CRLF production file: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err(format!(
                "the text=auto EOL flip entered the delta as an edit: {delta:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Compliant {
            return Err(format!(
                "the text=auto EOL flip moved the verdict beside a real test edit: {verdict:?}"
            ));
        }
        Ok(())
    }

    /// Git never rewrites content it sniffs as binary (a NUL in the first
    /// 8000 bytes), under `text=auto` and `core.autocrlf` alike (#7377
    /// review): a CRLF-only change in such a forbidden file stays
    /// git-visible, so the skip must NOT fire and the cage must refuse it
    /// as a forbidden path.
    #[test]
    fn eol_flip_of_git_binary_content_remains_an_edit() -> Result<(), String> {
        let fixture = git_fixture("eol-flip-binary")?;
        git_ok(&fixture.root, &["config", "core.autocrlf", "true"])?;
        // Seed the worktree with binary content while the index still
        // holds the fixture's LF blob, so the flip below is CRLF-only.
        fs::write(
            fixture.root.join("src/pricing.rs"),
            b"pub fn price() {}\n\x00\n",
        )
        .map_err(|err| format!("seed binary production file: {err}"))?;
        let policy = policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::write(
            fixture.root.join("src/pricing.rs"),
            b"pub fn price() {}\r\n\x00\r\n",
        )
        .map_err(|err| format!("rewrite CRLF binary production file: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if !delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err(format!(
                "a git-visible binary EOL flip left the delta: {delta:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Violated
            || !verdict
                .violations
                .iter()
                .any(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
        {
            return Err(format!(
                "a git-visible binary EOL flip must refuse as a forbidden path: {verdict:?}"
            ));
        }
        Ok(())
    }

    /// A forced `text` attribute rewrites line endings regardless of
    /// content — Git's binary sniff only gates automatic detection
    /// (`text=auto`, `core.autocrlf`), not an explicit attribute (#7537
    /// review). With the index already holding the NUL-bearing blob, a
    /// CRLF-only flip of such a file stays git-invisible: the skip must
    /// fire even though the content contains NUL.
    #[test]
    fn eol_flip_with_forced_text_is_skipped_even_for_binary_content() -> Result<(), String> {
        let fixture = git_fixture("eol-flip-forced-text")?;
        fs::write(fixture.root.join(".gitattributes"), "src/pricing.rs text\n")
            .map_err(|err| format!("write attributes: {err}"))?;
        git_ok(&fixture.root, &["add", ".gitattributes"])?;
        git_ok(&fixture.root, &["commit", "-qm", "attributes"])?;
        // Let the index hold the NUL-bearing blob so only CRLF moves.
        fs::write(
            fixture.root.join("src/pricing.rs"),
            b"pub fn price() {}\n\x00\n",
        )
        .map_err(|err| format!("seed binary production file: {err}"))?;
        git_ok(&fixture.root, &["add", "src/pricing.rs"])?;
        git_ok(&fixture.root, &["commit", "-qm", "seed binary"])?;
        let policy = policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        // The focused test edit the attempt exists for.
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            "fn boundary() {}\n\n#[test]\nfn focused() {}\n",
        )
        .map_err(|err| format!("write focused test edit: {err}"))?;
        fs::write(
            fixture.root.join("src/pricing.rs"),
            b"pub fn price() {}\r\n\x00\r\n",
        )
        .map_err(|err| format!("rewrite CRLF binary production file: {err}"))?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if delta
            .changes
            .iter()
            .any(|change| change.path.as_path() == std::path::Path::new("src/pricing.rs"))
        {
            return Err(format!(
                "a forced-text EOL flip entered the delta as an edit: {delta:?}"
            ));
        }
        if verdict.status != EditCageVerdictStatus::Compliant {
            return Err(format!(
                "a forced-text EOL flip moved the verdict: {verdict:?}"
            ));
        }
        Ok(())
    }

    struct GitFixture {
        root: PathBuf,
    }

    struct ExternalFixture {
        root: PathBuf,
    }

    impl Drop for GitFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl Drop for ExternalFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn git_fixture(name: &str) -> Result<GitFixture, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-edit-cage-{name}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("tests"))
            .map_err(|err| format!("create fixture tests: {err}"))?;
        fs::create_dir_all(root.join("src")).map_err(|err| format!("create fixture src: {err}"))?;
        fs::write(root.join("tests/pricing.rs"), "fn boundary() {}\n")
            .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
            .map_err(|err| format!("write production file: {err}"))?;
        fs::write(root.join("Cargo.toml"), "[workspace]\n")
            .map_err(|err| format!("write config: {err}"))?;
        git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
        git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
        git_ok(&root, &["config", "user.name", "RIPR Test"])?;
        git_ok(&root, &["config", "commit.gpgSign", "false"])?;
        git_ok(&root, &["config", "core.fileMode", "true"])?;
        git_ok(&root, &["config", "core.autocrlf", "false"])?;
        git_ok(&root, &["config", "core.symlinks", "true"])?;
        git_ok(&root, &["config", "core.hooksPath", ".no-hooks"])?;
        git_ok(&root, &["add", "."])?;
        git_ok(&root, &["commit", "-qm", "baseline"])?;
        Ok(GitFixture { root })
    }

    fn external_fixture(name: &str) -> Result<ExternalFixture, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-edit-cage-external-{name}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&root)
            .map_err(|err| format!("create external fixture {}: {err}", root.display()))?;
        Ok(ExternalFixture { root })
    }

    fn policy() -> Result<EditCagePolicy, String> {
        Ok(EditCagePolicy {
            selected_target: CagePathRule::exact("tests/pricing.rs")?,
            allowed_edit_surface: vec![CagePathRule::exact("tests/pricing.rs")?],
            forbidden_paths: vec![
                CagePathRule::subtree("src")?,
                CagePathRule::exact("Cargo.toml")?,
            ],
            expected_operational_writes: vec![CagePathRule::subtree("target/ripr")?],
            ignored_build_output: None,
            untracked_build_lockfile: None,
            inline_test_module_target: false,
            external_test_file_target: true,
            declared_cargo_test_target: false,
            new_test_proposal: None,
        })
    }

    const SELECTED_TEST_COMPLIANT_EDIT: &str = "fn boundary() {}\n\n#[test]\nfn added() {}\n";

    fn admitted_external_test_observation() -> external_test_file_region::ExternalTestFileObservation
    {
        external_test_file_region::ExternalTestFileObservation {
            path: "tests/pricing.rs".to_string(),
            admitted: true,
            reason: None,
        }
    }

    fn delta_with_admitted_external_test(changes: Vec<AttemptPathChange>) -> AttemptDelta {
        AttemptDelta {
            comparable: true,
            inline_test_region: None,
            external_test_file_region: Some(admitted_external_test_observation()),
            changes,
        }
    }

    fn integration_proposal_policy() -> Result<EditCagePolicy, String> {
        let mut policy = policy()?;
        policy.selected_target = CagePathRule::exact("tests/price.rs")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("tests/price.rs")?];
        policy.new_test_proposal = Some(FollowedNewTestProposal {
            kind: crate::analysis::new_test_target::NewTestKind::Integration,
            file: "tests/price.rs".to_string(),
        });
        Ok(policy)
    }

    /// #13203: a created file at the proposed path is credited; a file at any
    /// other path, even another test surface, is not.
    #[test]
    fn integration_proposal_is_bound_only_by_the_created_proposed_file() -> Result<(), String> {
        let fixture = git_fixture("proposal-bound")?;
        let policy = integration_proposal_policy()?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::write(fixture.root.join("tests/price.rs"), "#[test]\nfn t() {}\n")
            .map_err(|err| format!("create proposed file: {err}"))?;
        let (_, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        if verdict.status != EditCageVerdictStatus::Compliant {
            return Err(format!("the proposed file was not credited: {verdict:?}"));
        }

        let fixture = git_fixture("proposal-other-file")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::write(
            fixture.root.join("tests/elsewhere.rs"),
            "#[test]\nfn t() {}\n",
        )
        .map_err(|err| format!("create out-of-cage file: {err}"))?;
        let (_, verdict) = evaluate_repository_edit_cage_with_delta(&baseline)?;
        let kinds: Vec<_> = verdict.violations.iter().map(|v| v.kind).collect();
        if verdict.status != EditCageVerdictStatus::Violated
            || !kinds.contains(&EditCageViolationKind::OutsideAllowedSurface)
            || !kinds.contains(&EditCageViolationKind::SelectedTargetNotChanged)
        {
            return Err(format!("an out-of-cage file was credited: {verdict:?}"));
        }
        Ok(())
    }

    /// #13203: an integration proposal whose file already exists is stale at
    /// the moment it is bound, and an existing file later seen as modified is
    /// stale at the verdict.
    #[test]
    fn integration_proposal_for_an_existing_file_is_stale() -> Result<(), String> {
        let fixture = git_fixture("proposal-stale")?;
        fs::write(fixture.root.join("tests/price.rs"), "fn existing() {}\n")
            .map_err(|err| format!("pre-create proposed file: {err}"))?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "file appeared"])?;
        let policy = integration_proposal_policy()?;
        match capture_attempt_baseline(&fixture.root, &policy) {
            Err(error) if error.contains("proposal is stale") => {}
            other => {
                return Err(format!(
                    "a stale proposal was bound: {:?}",
                    other.map(|_| ())
                ));
            }
        }
        let delta = AttemptDelta {
            comparable: true,
            changes: vec![AttemptPathChange::modified("tests/price.rs")],
            inline_test_region: None,
            external_test_file_region: None,
        };
        let verdict = evaluate_edit_cage(&policy, &delta);
        if verdict.status != EditCageVerdictStatus::Violated
            || !verdict
                .violations
                .iter()
                .any(|v| v.kind == EditCageViolationKind::StaleNewTestProposal)
        {
            return Err(format!(
                "a modified proposed file was credited: {verdict:?}"
            ));
        }
        Ok(())
    }

    fn inline_proposal_policy(file: &str, confined: bool) -> Result<EditCagePolicy, String> {
        let mut policy = policy()?;
        policy.selected_target = CagePathRule::exact(file)?;
        policy.allowed_edit_surface = vec![CagePathRule::exact(file)?];
        policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
        policy.inline_test_module_target = confined;
        policy.external_test_file_target = false;
        policy.new_test_proposal = Some(FollowedNewTestProposal {
            kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
            file: file.to_string(),
        });
        Ok(policy)
    }

    /// #13203: an inline proposal names an existing production file. Missing
    /// at bind time is refused (by the region capture when the module is
    /// confined, by the proposal's own check otherwise), and a created inline
    /// target is stale at the verdict.
    #[test]
    fn inline_proposal_for_a_missing_file_is_stale() -> Result<(), String> {
        let fixture = git_fixture("inline-proposal-missing")?;
        let confined = inline_proposal_policy("src/absent.rs", true)?;
        if capture_attempt_baseline(&fixture.root, &confined).is_ok() {
            return Err("an inline proposal for a missing file was bound".to_string());
        }
        let unconfined = inline_proposal_policy("src/absent.rs", false)?;
        match capture_attempt_baseline(&fixture.root, &unconfined) {
            Err(error) if error.contains("proposal is stale") => {}
            other => {
                return Err(format!(
                    "a stale inline proposal was bound: {:?}",
                    other.map(|_| ())
                ));
            }
        }
        let policy = inline_proposal_policy("src/pricing.rs", true)?;
        let delta = AttemptDelta {
            comparable: true,
            changes: vec![AttemptPathChange::added("src/pricing.rs")],
            inline_test_region: None,
            external_test_file_region: None,
        };
        let verdict = evaluate_edit_cage(&policy, &delta);
        if verdict.status != EditCageVerdictStatus::Violated
            || !verdict
                .violations
                .iter()
                .any(|v| v.kind == EditCageViolationKind::StaleNewTestProposal)
        {
            return Err(format!("a created inline target was credited: {verdict:?}"));
        }
        Ok(())
    }

    /// #13203: a symlink at the integration path is something there, so the
    /// proposal is stale at bind time and fails closed.
    #[cfg(unix)]
    #[test]
    fn integration_proposal_over_a_symlink_is_stale() -> Result<(), String> {
        let fixture = git_fixture("proposal-symlink")?;
        std::os::unix::fs::symlink("pricing.rs", fixture.root.join("tests/price.rs"))
            .map_err(|err| format!("create symlink: {err}"))?;
        match capture_attempt_baseline(&fixture.root, &integration_proposal_policy()?) {
            Err(error) if error.contains("proposal is stale") => Ok(()),
            other => Err(format!(
                "a proposal over a symlink was bound: {:?}",
                other.map(|_| ())
            )),
        }
    }

    /// #13203: the followed proposal must agree with the cage's own shape; a
    /// disagreement fails closed as an invalid policy, never a credited edit.
    #[test]
    fn proposal_kind_must_agree_with_the_cage_shape() -> Result<(), String> {
        let mut inline_without_confinement = integration_proposal_policy()?;
        if let Some(proposal) = inline_without_confinement.new_test_proposal.as_mut() {
            proposal.kind = crate::analysis::new_test_target::NewTestKind::InlineUnit;
        }
        let mut other_file = integration_proposal_policy()?;
        if let Some(proposal) = other_file.new_test_proposal.as_mut() {
            proposal.file = "tests/other.rs".to_string();
        }
        let delta = AttemptDelta {
            comparable: true,
            changes: vec![AttemptPathChange::added("tests/price.rs")],
            inline_test_region: None,
            external_test_file_region: None,
        };
        for policy in [inline_without_confinement, other_file] {
            let verdict = evaluate_edit_cage(&policy, &delta);
            if verdict.status != EditCageVerdictStatus::Incomparable {
                return Err(format!("a disagreeing proposal was credited: {verdict:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn owned_backup_omission_requires_exact_new_untracked_identity() -> Result<(), String> {
        let fixture = git_fixture("owned-backup")?;
        let path = "target/ripr/workflow/after.json.ripr-preattempt-backup";
        let neighbor = "target/ripr/workflow/unrelated.json";
        fs::create_dir_all(fixture.root.join("target/ripr/workflow"))
            .map_err(|error| error.to_string())?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(fixture.root.join(path), b"prior").map_err(|error| error.to_string())?;
        fs::write(fixture.root.join(neighbor), b"neighbor").map_err(|error| error.to_string())?;
        let (delta, _) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::RequireBaselineHead,
        )?;
        let digest = format!("{:x}", Sha256::digest(b"prior"));
        let metadata = fs::metadata(fixture.root.join(path)).map_err(|error| error.to_string())?;
        let executable = is_executable(&metadata);
        let mut wrong = delta.clone();
        omit_owned_workflow_backups(
            &mut wrong,
            &baseline,
            &[(path.into(), "wrong".into(), executable)],
        )?;
        assert_eq!(wrong, delta, "a mismatched identity must stay in the delta");
        let mut exact = delta.clone();
        omit_owned_workflow_backups(&mut exact, &baseline, &[(path.into(), digest, executable)])?;
        assert!(
            !exact
                .changes
                .iter()
                .any(|change| change.path == Path::new(path))
        );
        assert!(
            exact
                .changes
                .iter()
                .any(|change| change.path == Path::new(neighbor))
        );

        // A baseline file cannot be reclassified as an invocation-owned new
        // backup, even if its new bytes happen to match the supplied digest.
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(fixture.root.join(path), b"changed").map_err(|error| error.to_string())?;
        let (mut changed, _) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::RequireBaselineHead,
        )?;
        let expected = changed.clone();
        omit_owned_workflow_backups(
            &mut changed,
            &baseline,
            &[(
                path.into(),
                format!("{:x}", Sha256::digest(b"changed")),
                executable,
            )],
        )?;
        assert_eq!(changed, expected);
        Ok(())
    }

    /// #8991: the predicate is bound to the real producer. An unparseable
    /// after-source observed by `observe_attempt_inline_region` and refused by
    /// `evaluate_edit_cage` is recognized, whether the broken text is in the
    /// new test or in production code, and a production edit is not.
    #[test]
    fn unparseable_predicate_agrees_with_the_real_observation_and_cage() -> Result<(), String> {
        let baseline = inline_test_region::InlineTestRegionBaseline {
            path: "src/pricing.rs".to_string(),
            module_name: "tests".to_string(),
            package_identity: String::new(),
            source: "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n"
                .to_string(),
        };
        let mut policy = policy()?;
        policy.selected_target = CagePathRule::exact("src/pricing.rs")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("src/pricing.rs")?];
        policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
        policy.inline_test_module_target = true;
        policy.external_test_file_target = false;
        let verdict_for = |after: &str| {
            let observation = inline_test_region::observe_attempt_inline_region(
                inline_test_region::InlineTargetCopies {
                    worktree: Ok(after.to_string()),
                    index_matches: true,
                    head_matches: true,
                    object_unreadable: None,
                    baseline: &baseline,
                },
            );
            evaluate_edit_cage(
                &policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: Some(observation),
                    external_test_file_region: None,
                    changes: vec![AttemptPathChange::modified("src/pricing.rs")],
                },
            )
        };
        // Broken text in a new test, and broken production code with no new
        // test: both read unparseable, both are recognized.
        for broken in [
            "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n    #[test]\n    fn b() { let = ; }\n}\n",
            "pub fn price( {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
        ] {
            let verdict = verdict_for(broken);
            assert_eq!(verdict.violations.len(), 1, "{verdict:?}");
            assert!(
                refusal_is_unparseable_selected_file(&verdict.violations[0]),
                "{verdict:?}"
            );
        }
        // Control: a parseable production edit is refused for another reason
        // and is not recognized.
        let verdict = verdict_for(
            "pub fn price() { let _ = 1; }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
        );
        assert_eq!(verdict.violations.len(), 1, "{verdict:?}");
        assert!(
            !refusal_is_unparseable_selected_file(&verdict.violations[0]),
            "{verdict:?}"
        );
        Ok(())
    }

    /// #16409: a path commit records the worktree copy, so it is unsafe for
    /// a staged copy that differs from the worktree and from HEAD (the
    /// staged work would be replaced, or an index-only change not
    /// committed), and safe when the staged copy equals the worktree or
    /// still equals HEAD.
    #[test]
    fn path_commit_is_unsafe_only_over_staged_work_the_worktree_lacks() {
        let (head, edit, staged) = (Some("h"), Some("w"), Some("s"));
        assert!(!path_commit_unsafe(head, edit, edit), "staged == worktree");
        assert!(!path_commit_unsafe(head, edit, head), "unstaged edit only");
        assert!(path_commit_unsafe(head, edit, staged), "staged apart (MM)");
        assert!(path_commit_unsafe(head, head, staged), "index-only change");
        assert!(path_commit_unsafe(head, edit, None), "staged deletion");
        assert!(
            !path_commit_unsafe(head, None, head),
            "worktree deletion only"
        );
        assert!(path_commit_unsafe(None, edit, None), "untracked file");
    }

    /// #16409 (checked with git): `git commit -- <new>` records an added
    /// file whose index equals its worktree, fails for an untracked file,
    /// and replaces an `AM` file's staged copy with its worktree copy.
    #[test]
    fn a_new_file_path_commit_hazard_names_what_git_does() {
        let copies = |worktree: Option<&str>, index: Option<&str>| PathCopies {
            committed: None,
            worktree: worktree.map(str::to_string),
            index: Ok(index.map(str::to_string)),
            entry: Ok(EntryFacts::default()),
        };
        assert_eq!(copies(Some("w"), Some("w")).commit_hazard(), None, "A");
        assert_eq!(
            copies(Some("w"), None).commit_hazard(),
            Some(PathCommitHazard::Untracked),
            "untracked"
        );
        assert_eq!(
            copies(Some("w"), Some("s")).commit_hazard(),
            Some(PathCommitHazard::StagedDiffers),
            "AM"
        );
        let unread = PathCopies {
            committed: Some("h".to_string()),
            worktree: Some("w".to_string()),
            index: Err(()),
            entry: Ok(EntryFacts::default()),
        };
        assert_eq!(unread.commit_hazard(), Some(PathCommitHazard::Unverified));
    }

    /// #16409 (checked with git 2.43): a path commit records the mode Git
    /// derives for the worktree, so a staged `--chmod` over the same bytes is
    /// lost; an intent-to-add entry stages nothing, so its commit is safe.
    #[test]
    fn a_path_commit_hazard_reads_entry_modes_and_intent_to_add() {
        let mode = |value: &str| Some(value.to_string());
        let copies = |committed: Option<&str>, index: Option<&str>, entry: EntryFacts| PathCopies {
            committed: committed.map(str::to_string),
            worktree: Some("w".to_string()),
            index: Ok(index.map(str::to_string)),
            entry: Ok(entry),
        };
        let staged_chmod = EntryFacts {
            committed_mode: mode("100644"),
            index_mode: mode("100755"),
            recorded_mode: mode("100644"),
            intent_to_add: false,
            status_silent: false,
            skip_worktree: false,
        };
        assert_eq!(
            copies(Some("h"), Some("w"), staged_chmod.clone()).commit_hazard(),
            Some(PathCommitHazard::StagedDiffers),
            "staged +x over the worktree's bytes"
        );
        let recorded = EntryFacts {
            recorded_mode: mode("100755"),
            ..staged_chmod
        };
        assert_eq!(
            copies(Some("h"), Some("w"), recorded).commit_hazard(),
            None,
            "the worktree carries the staged mode"
        );
        let worktree_chmod = EntryFacts {
            committed_mode: mode("100644"),
            index_mode: mode("100644"),
            recorded_mode: mode("100755"),
            intent_to_add: false,
            status_silent: false,
            skip_worktree: false,
        };
        assert_eq!(
            copies(Some("h"), Some("h"), worktree_chmod).commit_hazard(),
            None,
            "an unstaged chmod loses nothing staged"
        );
        let ita = EntryFacts {
            index_mode: mode("100644"),
            recorded_mode: mode("100644"),
            intent_to_add: true,
            ..EntryFacts::default()
        };
        assert_eq!(
            copies(None, Some("e69de"), ita.clone()).commit_hazard(),
            None,
            "intent-to-add"
        );
        assert_eq!(
            copies(
                None,
                Some("e69de"),
                EntryFacts {
                    intent_to_add: false,
                    ..ita
                }
            )
            .commit_hazard(),
            Some(PathCommitHazard::StagedDiffers),
            "a staged empty file since edited (AM)"
        );
        // Status silent while the worktree differs from the index: a
        // skip-worktree entry the path commit would not record.
        let hidden = EntryFacts {
            status_silent: true,
            ..EntryFacts::default()
        };
        assert_eq!(
            copies(Some("h"), Some("h"), hidden.clone()).commit_hazard(),
            Some(PathCommitHazard::Unverified),
            "skip-worktree edit"
        );
        let clean = PathCopies {
            worktree: Some("h".to_string()),
            ..copies(Some("h"), Some("h"), hidden)
        };
        assert_eq!(clean.commit_hazard(), None, "a clean path");
        // A staged change whose worktree copy matches the index: status
        // reports it, yet a skip-worktree flag makes the path commit skip it.
        let staged = EntryFacts {
            committed_mode: mode("100644"),
            index_mode: mode("100644"),
            recorded_mode: mode("100644"),
            ..EntryFacts::default()
        };
        assert_eq!(
            copies(Some("h"), Some("w"), staged.clone()).commit_hazard(),
            None,
            "control: a staged change the worktree carries commits"
        );
        assert_eq!(
            copies(
                Some("h"),
                Some("w"),
                EntryFacts {
                    skip_worktree: true,
                    ..staged
                }
            )
            .commit_hazard(),
            Some(PathCommitHazard::Unverified),
            "a skip-worktree staged change"
        );
        let unread_entry = PathCopies {
            entry: Err(()),
            ..copies(Some("h"), Some("w"), EntryFacts::default())
        };
        assert_eq!(
            unread_entry.commit_hazard(),
            Some(PathCommitHazard::Unverified)
        );
    }

    #[test]
    fn inline_target_uncommitted_predicate_agrees_with_the_attempt_refusal() -> Result<(), String> {
        let fixture = git_fixture("inline-uncommitted-predicate")?;
        let committed_src =
            "pub fn price() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n";
        fs::write(fixture.root.join("src/pricing.rs"), committed_src)
            .map_err(|err| format!("write inline module: {err}"))?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "inline module"])?;
        let mut policy = policy()?;
        policy.selected_target = CagePathRule::exact("src/pricing.rs")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("src/pricing.rs")?];
        policy.forbidden_paths = vec![CagePathRule::exact("Cargo.toml")?];
        policy.inline_test_module_target = true;
        policy.external_test_file_target = false;

        // Clean: the predicate and the attempt both admit.
        assert!(!inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));
        capture_attempt_baseline(&fixture.root, &policy)?;

        // Worktree edit: both refuse, and the refusal is the uncommitted one.
        fs::write(
            fixture.root.join("src/pricing.rs"),
            committed_src.replace("price() {}", "price() { let _ = 1; }"),
        )
        .map_err(|err| format!("dirty worktree: {err}"))?;
        assert!(inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));
        let refusal = capture_attempt_baseline(&fixture.root, &policy)
            .err()
            .ok_or("a dirty inline target must be refused")?;
        assert!(refusal.contains("uncommitted changes"), "{refusal}");

        // Staged-only edit (worktree restored to match the index): still dirty.
        git_ok(&fixture.root, &["add", "src/pricing.rs"])?;
        assert!(inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));

        // A path HEAD does not carry is uncommitted; a repository with no
        // HEAD fails open to the attempt's own refusal.
        assert!(inline_target_is_uncommitted(&fixture.root, "src/new.rs"));
        // A committed symlink is not a comparable regular-file blob: defer.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("pricing.rs", fixture.root.join("src/link.rs"))
                .map_err(|err| format!("symlink: {err}"))?;
            git_ok(&fixture.root, &["add", "src/link.rs"])?;
            git_ok(&fixture.root, &["commit", "-qm", "symlink"])?;
            assert!(!inline_target_is_uncommitted(&fixture.root, "src/link.rs"));
        }
        // A subdirectory of the top-level is not an attempt root: defer to the
        // attempt (false) rather than resolving HEAD paths from the wrong base.
        fs::create_dir_all(fixture.root.join("sub"))
            .map_err(|err| format!("create subdirectory: {err}"))?;
        assert!(!inline_target_is_uncommitted(
            &fixture.root.join("sub"),
            "src/pricing.rs"
        ));
        // A git failure is not an answer: a corrupt index defers to the attempt.
        let index_path = fixture.root.join(".git/index");
        let saved = fs::read(&index_path).map_err(|err| format!("read index: {err}"))?;
        fs::write(&index_path, b"corrupt").map_err(|err| format!("corrupt index: {err}"))?;
        assert!(!inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));
        fs::write(&index_path, saved).map_err(|err| format!("restore index: {err}"))?;
        // A tracked file deleted from the worktree differs from HEAD too.
        git_ok(&fixture.root, &["reset", "-q", "--hard"])?;
        assert!(!inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));
        fs::remove_file(fixture.root.join("src/pricing.rs"))
            .map_err(|err| format!("delete target: {err}"))?;
        assert!(inline_target_is_uncommitted(
            &fixture.root,
            "src/pricing.rs"
        ));
        let unborn = external_fixture("inline-uncommitted-unborn")?;
        git_ok(&unborn.root, &["-c", "init.templateDir=", "init", "-q"])?;
        assert!(!inline_target_is_uncommitted(
            &unborn.root,
            "src/pricing.rs"
        ));
        Ok(())
    }

    /// #15265: the external test predicate shares the inline one for a file
    /// HEAD carries, but leaves a file HEAD lacks to the attempt, which may
    /// create a new external test file there.
    #[test]
    fn external_test_uncommitted_predicate_leaves_new_files_to_the_attempt() -> Result<(), String> {
        let fixture = git_fixture("external-test-uncommitted-predicate")?;
        fs::create_dir_all(fixture.root.join("tests"))
            .map_err(|err| format!("create tests dir: {err}"))?;
        let committed = "#[test]\nfn a() {}\n";
        fs::write(fixture.root.join("tests/pricing.rs"), committed)
            .map_err(|err| format!("write external test: {err}"))?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "external test"])?;

        assert!(!external_test_target_is_uncommitted(
            &fixture.root,
            "tests/pricing.rs"
        ));
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            format!("{committed}\n#[test]\nfn b() {{}}\n"),
        )
        .map_err(|err| format!("dirty external test: {err}"))?;
        assert!(external_test_target_is_uncommitted(
            &fixture.root,
            "tests/pricing.rs"
        ));
        // Absent from HEAD: the inline predicate refuses, the external one defers.
        assert!(inline_target_is_uncommitted(&fixture.root, "tests/new.rs"));
        assert!(!external_test_target_is_uncommitted(
            &fixture.root,
            "tests/new.rs"
        ));
        Ok(())
    }

    fn commit_target_ignore(fixture: &GitFixture) -> Result<(), String> {
        fs::write(fixture.root.join(".gitignore"), "target/\n")
            .map_err(|err| format!("write target ignore: {err}"))?;
        git_ok(&fixture.root, &["add", ".gitignore"])?;
        git_ok(&fixture.root, &["commit", "-qm", "ignore target"])
    }

    fn create_oversized_ignored_file(fixture: &GitFixture, relative: &str) -> Result<(), String> {
        let path = fixture.root.join(relative);
        let parent = path
            .parent()
            .ok_or_else(|| format!("ignored fixture path has no parent: {}", path.display()))?;
        fs::create_dir_all(parent)
            .map_err(|err| format!("create ignored fixture parent {}: {err}", parent.display()))?;
        let file = fs::File::create(&path)
            .map_err(|err| format!("create ignored fixture {}: {err}", path.display()))?;
        file.set_len(MAX_CAPTURE_FILE_BYTES + 1)
            .map_err(|err| format!("size ignored fixture {}: {err}", path.display()))
    }

    fn mutate_oversized_file(fixture: &GitFixture, relative: &str) -> Result<(), String> {
        use std::io::Write as _;

        let path = fixture.root.join(relative);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|err| format!("open ignored fixture {}: {err}", path.display()))?;
        // Stay between the bounded probe offsets so this helper can challenge
        // any accidental claim that sparse samples establish content identity.
        file.seek(SeekFrom::Start(1024 * 1024))
            .map_err(|err| format!("seek ignored fixture {}: {err}", path.display()))?;
        file.write_all(b"attempt-created movement")
            .map_err(|err| format!("mutate ignored fixture {}: {err}", path.display()))
    }

    fn require_invalid_json<T: DeserializeOwned>(raw: &str) -> Result<(), String> {
        match serde_json::from_str::<T>(raw) {
            Ok(_) => Err(format!("expected invalid JSON input to be rejected: {raw}")),
            Err(_) => Ok(()),
        }
    }

    #[test]
    fn repository_delta_attributes_only_movement_after_the_exact_baseline() -> Result<(), String> {
        for staged in [false, true] {
            let fixture = git_fixture(if staged { "staged" } else { "unstaged" })?;
            fs::write(
                fixture.root.join("src/pricing.rs"),
                "pub fn price() { /* pre-existing user edit */ }\n",
            )
            .map_err(|err| format!("write pre-existing dirty source: {err}"))?;
            fs::write(
                fixture.root.join("tests/pricing.rs"),
                "fn boundary() { /* pre-existing selected-test edit */ }\n",
            )
            .map_err(|err| format!("write pre-existing dirty selected test: {err}"))?;
            git_ok(&fixture.root, &["add", "tests/pricing.rs"])?;
            git_ok(&fixture.root, &["commit", "-qm", "pre-existing test edit"])?;
            let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
            fs::write(
                fixture.root.join("tests/pricing.rs"),
                "fn boundary() { /* pre-existing selected-test edit */ }\n\n#[test]\nfn focused() {}\n",
            )
            .map_err(|err| format!("write selected test edit: {err}"))?;
            if staged {
                git_ok(&fixture.root, &["add", "tests/pricing.rs"])?;
            }

            let verdict = evaluate_repository_edit_cage(&baseline)?;
            assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
            assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
        }
        Ok(())
    }

    #[test]
    fn repository_delta_allows_expected_ignored_output_but_not_as_target_movement()
    -> Result<(), String> {
        let fixture = git_fixture("ignored-output")?;
        fs::write(fixture.root.join(".gitignore"), "target/\n")
            .map_err(|err| format!("write gitignore: {err}"))?;
        git_ok(&fixture.root, &["add", ".gitignore"])?;
        git_ok(&fixture.root, &["commit", "-qm", "ignore target"])?;
        fs::create_dir_all(fixture.root.join("target/ripr/reports"))
            .map_err(|err| format!("create ignored reports: {err}"))?;
        fs::write(
            fixture.root.join("target/ripr/reports/agent-receipt.json"),
            "before\n",
        )
        .map_err(|err| format!("write baseline ignored output: {err}"))?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(
            fixture.root.join("target/ripr/reports/agent-receipt.json"),
            "after\n",
        )
        .map_err(|err| format!("write changed ignored output: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(
            verdict.changed_paths,
            vec![
                "target/ripr/reports/agent-receipt.json".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        Ok(())
    }

    #[test]
    fn unchanged_oversized_ignored_cache_does_not_poison_selected_test_edit() -> Result<(), String>
    {
        let fixture = git_fixture("ignored-oversized-unchanged")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
        Ok(())
    }

    #[test]
    fn oversized_ignored_cache_does_not_hide_source_or_config_edits() -> Result<(), String> {
        let fixture = git_fixture("ignored-oversized-forbidden")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
            .map_err(|err| format!("write forbidden source: {err}"))?;
        fs::write(fixture.root.join("Cargo.toml"), "[workspace]\nmembers=[]\n")
            .map_err(|err| format!("write forbidden config: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert_eq!(
            verdict.changed_paths,
            vec![
                "Cargo.toml".to_string(),
                "src/pricing.rs".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        assert_eq!(
            verdict
                .violations
                .iter()
                .filter(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn changed_oversized_unknown_ignored_output_fails_closed() -> Result<(), String> {
        let fixture = git_fixture("ignored-oversized-unknown-change")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/cache/unknown.bin")?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;

        #[cfg(windows)]
        {
            let path = fixture.root.join("target/cache/unknown.bin");
            let before_metadata = fs::metadata(&path)
                .map_err(|err| format!("read ignored fixture timestamp: {err}"))?;
            let before_modified = before_metadata
                .modified()
                .map_err(|err| format!("read ignored fixture timestamp: {err}"))?;
            let mut before_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
            let before_probe =
                bounded_ignored_file_identity(&path, &before_metadata, &mut before_work)?;
            let before_full = Sha256::digest(
                fs::read(&path).map_err(|err| format!("read ignored fixture before: {err}"))?,
            );
            let write = fs::OpenOptions::new().write(true).open(&path);
            let writable = "unknown ignored file remained writable during attempt";
            let error = write.err().ok_or_else(|| writable.to_string())?;
            if error.kind() != std::io::ErrorKind::PermissionDenied
                && error.raw_os_error() != Some(32)
            {
                return Err(format!(
                    "unknown ignored write failed with unexpected error: {error}"
                ));
            }

            drop(baseline);
            mutate_oversized_file(&fixture, "target/cache/unknown.bin")?;
            let file = fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|err| format!("reopen ignored fixture after guard drop: {err}"))?;
            file.set_times(fs::FileTimes::new().set_modified(before_modified))
                .map_err(|err| format!("restore ignored fixture timestamp: {err}"))?;
            let after_metadata =
                fs::metadata(&path).map_err(|err| format!("reinspect ignored fixture: {err}"))?;
            let mut after_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
            let after_probe =
                bounded_ignored_file_identity(&path, &after_metadata, &mut after_work)?;
            let after_full = Sha256::digest(
                fs::read(&path).map_err(|err| format!("read ignored fixture after: {err}"))?,
            );
            assert_eq!(before_probe, after_probe);
            assert_ne!(before_full, after_full);
            Ok(())
        }

        #[cfg(not(windows))]
        {
            mutate_oversized_file(&fixture, "target/cache/unknown.bin")?;
            let verdict = evaluate_repository_edit_cage(&baseline)?;
            assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
            assert_eq!(
                verdict.changed_paths,
                vec![
                    "target/cache/unknown.bin".to_string(),
                    "tests/pricing.rs".to_string()
                ]
            );
            assert!(verdict.violations.iter().any(|violation| {
                violation.kind == EditCageViolationKind::OutsideAllowedSurface
                    && violation.path == "target/cache/unknown.bin"
            }));
            Ok(())
        }
    }

    #[test]
    fn ignored_inventory_path_limit_fails_closed_for_ignored_entries() -> Result<(), String> {
        let ignored = b"target/a\0target/b\0target/c\0";
        let (inventory, ambiguous) = inventory_paths(&[], &[], ignored, 2, |_: &str| false)?;
        assert!(ambiguous);
        assert_eq!(inventory.len(), 2);
        assert!(inventory.values().all(|ignored_path| *ignored_path));
        Ok(())
    }

    #[test]
    fn ignored_sample_work_limit_fails_closed_before_sampling() -> Result<(), String> {
        let fixture = git_fixture("ignored-sample-work-budget")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;
        let path = fixture.root.join("target/cache/preexisting.bin");
        let metadata =
            fs::symlink_metadata(&path).map_err(|err| format!("inspect ignored fixture: {err}"))?;
        let mut remaining_work = 1;
        let identity = bounded_ignored_file_identity(&path, &metadata, &mut remaining_work)?;
        assert_eq!(identity, WorktreeIdentity::Other);
        assert_eq!(remaining_work, 1);
        Ok(())
    }

    #[test]
    fn ignored_sample_work_budget_is_cumulative_across_stability_passes() -> Result<(), String> {
        let fixture = git_fixture("ignored-cumulative-sample-work-budget")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/cache/preexisting.bin")?;
        let path = fixture.root.join("target/cache/preexisting.bin");
        let metadata =
            fs::symlink_metadata(&path).map_err(|err| format!("inspect ignored fixture: {err}"))?;

        let mut measuring_budget = u64::MAX;
        let expected = bounded_ignored_file_identity(&path, &metadata, &mut measuring_budget)?;
        assert_ne!(expected, WorktreeIdentity::Other);
        let one_pass_work = u64::MAX - measuring_budget;
        assert!(one_pass_work > 0);

        let mut cumulative_budget = one_pass_work * 2 - 1;
        assert_eq!(
            bounded_ignored_file_identity(&path, &metadata, &mut cumulative_budget)?,
            expected
        );
        assert_eq!(cumulative_budget, one_pass_work - 1);
        assert_eq!(
            bounded_ignored_file_identity(&path, &metadata, &mut cumulative_budget)?,
            WorktreeIdentity::Other
        );
        assert_eq!(cumulative_budget, one_pass_work - 1);
        Ok(())
    }

    fn build_output_policy() -> Result<EditCagePolicy, String> {
        let mut policy = policy()?;
        policy.ignored_build_output = Some(CagePathRule::subtree("target")?);
        Ok(policy)
    }

    #[test]
    fn build_ignore_precondition_refuses_child_wildcards_with_reincluded_output()
    -> Result<(), String> {
        for rule in [
            "/target/*\n!/target/keep.log\n",
            "/target/**\n!/target/keep.log\n",
        ] {
            let fixture = git_fixture("build-ignore-child-wildcard")?;
            write_fixture_file(&fixture, ".gitignore", rule)?;
            write_fixture_file(&fixture, "target/keep.log", "visible Cargo-root output\n")?;
            write_fixture_file(&fixture, ".git/empty-global-excludes", "")?;
            let excludes = fixture.root.join(".git/empty-global-excludes");
            let excludes = excludes
                .to_str()
                .ok_or("fixture exclude path is not UTF-8")?;
            git_ok(&fixture.root, &["config", "core.excludesFile", excludes])?;
            let listing = git_bytes(
                &fixture.root,
                &[
                    "ls-files",
                    "--others",
                    "--exclude-standard",
                    "-z",
                    "--",
                    "target",
                ],
            )?;
            let paths = nul_records(&listing).collect::<Result<Vec<_>, _>>()?;
            if !paths.contains(&"target/keep.log") {
                return Err(format!(
                    "fixture did not expose reincluded build output for {rule:?}"
                ));
            }
            match check_build_output_precondition(&fixture.root, &build_output_policy()?) {
                Ok(()) => return Err(format!("child wildcard unexpectedly admitted for {rule:?}")),
                // The hold is its own variant: callers never match wording.
                // Each caller appends its own rerun (#14394), so the detail
                // names no phase flag the `ripr repair` façade never takes.
                Err(BuildOutputPreconditionError::NotIgnored(detail)) => {
                    if detail.contains("--phase") || detail.contains("rerun") {
                        return Err(format!("detail names a rerun: {detail}"));
                    }
                }
                Err(error) => {
                    return Err(format!(
                        "unexpected precondition failure for {rule:?}: {error:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    fn write_fixture_file(fixture: &GitFixture, rel: &str, contents: &str) -> Result<(), String> {
        let path = fixture.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("create fixture parent {}: {err}", parent.display()))?;
        }
        fs::write(&path, contents).map_err(|err| format!("write fixture {}: {err}", path.display()))
    }

    const CARGO_BUILD_OUTPUT: [&str; 3] = [
        "target/debug/.fingerprint/pricing-1/invoked.timestamp",
        "target/debug/incremental/pricing-1/s-1/0.o",
        "target/debug/deps/pricing-1.d",
    ];

    fn write_cargo_build_output(fixture: &GitFixture, generation: &str) -> Result<(), String> {
        for relative in CARGO_BUILD_OUTPUT {
            write_fixture_file(fixture, relative, generation)?;
        }
        Ok(())
    }

    /// On Windows a baseline holds a no-write authority on every ignored path
    /// it does not expect to change (see `unknown_ignored_write_guard`), so the
    /// cage refuses the write itself rather than reporting it afterwards.
    #[cfg(windows)]
    fn assert_write_refused_by_cage(fixture: &GitFixture, relative: &str) -> Result<(), String> {
        const ERROR_SHARING_VIOLATION: i32 = 32;
        match fs::write(fixture.root.join(relative), "rewritten") {
            Err(err) if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(()),
            other => Err(format!(
                "{relative}: expected the baseline's write guard to refuse the write, got {other:?}"
            )),
        }
    }

    fn python_fixture(name: &str, gitignore: &str) -> Result<(GitFixture, EditCagePolicy), String> {
        let fixture = git_fixture(name)?;
        write_fixture_file(&fixture, ".gitignore", gitignore)?;
        write_fixture_file(&fixture, "pricing.py", "def discount(q):\n    return q\n")?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    pass\n",
        )?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "python"])?;
        let policy = EditCagePolicy {
            selected_target: CagePathRule::exact("tests/test_pricing.py")?,
            allowed_edit_surface: vec![CagePathRule::exact("tests/test_pricing.py")?],
            forbidden_paths: vec![CagePathRule::exact("pricing.py")?],
            expected_operational_writes: vec![CagePathRule::subtree("target/ripr")?],
            ignored_build_output: None,
            untracked_build_lockfile: None,
            inline_test_module_target: false,
            external_test_file_target: false,
            declared_cargo_test_target: false,
            new_test_proposal: None,
        };
        Ok((fixture, policy))
    }

    const PYTHON_CACHE_FILES: [&str; 7] = [
        ".pytest_cache/.gitignore",
        ".pytest_cache/v/cache/lastfailed",
        "__pycache__/pricing.cpython-313.pyc",
        "tests/__pycache__/test_pricing.cpython-313-pytest-8.0.pyc",
        ".mypy_cache/3.13/meta.json",
        ".ruff_cache/CACHEDIR.TAG",
        ".coverage",
    ];

    /// #10699: running the printed pytest command between the test edit and
    /// `ripr continue` writes caches that are not an attempt edit, whether or
    /// not the repository ignores them.
    #[test]
    fn python_cache_exemption_test_run_caches_are_not_an_attempt_edit() -> Result<(), String> {
        let ignores = "__pycache__/\n.pytest_cache/\n.mypy_cache/\n.ruff_cache/\n.coverage\n";
        for (name, gitignore) in [("ignored", ignores), ("not-ignored", "target/\n")] {
            let (fixture, policy) = python_fixture(&format!("python-cache-{name}"), gitignore)?;
            let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
            write_fixture_file(
                &fixture,
                "tests/test_pricing.py",
                "def test_a():\n    assert 1\n",
            )?;
            for cache in PYTHON_CACHE_FILES {
                write_fixture_file(&fixture, cache, "cache")?;
            }
            let verdict = evaluate_repository_edit_cage(&baseline)?;
            assert_eq!(
                verdict.status,
                EditCageVerdictStatus::Compliant,
                "{name}: {verdict:?}"
            );
            assert_eq!(
                verdict.changed_paths,
                vec!["tests/test_pricing.py".to_string()],
                "{name}"
            );
        }
        Ok(())
    }

    /// Vitest cache writes after the verdict are not drift for a TypeScript
    /// repair (#11534); the live cage and every other path keep their reading.
    #[test]
    fn typescript_vitest_cache_is_not_later_drift_but_other_paths_are() -> Result<(), String> {
        let (_fixture, mut policy) = python_fixture("ts-cache-later", "")?;
        policy.selected_target = CagePathRule::exact("test/pricing.test.ts")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("test/pricing.test.ts")?];
        assert!(policy.expects_typescript_test_runner_caches());
        let bound = vec![AttemptPathChange::modified("test/pricing.test.ts")];
        let project = |policy: &EditCagePolicy, extra: &[&str], bound_paths: &[String]| {
            let mut changes = bound.clone();
            changes.extend(extra.iter().map(|path| AttemptPathChange::added(*path)));
            without_later_operational_writes(
                policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes,
                },
                bound_paths,
            )
            .changes
        };
        let caches = [
            "node_modules/.vitest-cache/abc",
            "node_modules/.vite/vitest/x/results.json",
            "packages/app/node_modules/.vitest-cache/CACHEDIR.TAG",
        ];
        assert_eq!(project(&policy, &caches, &[]), bound);
        // A cache path the verdict already bound stays part of the delta.
        let bound_cache = vec!["node_modules/.vitest-cache/abc".to_string()];
        assert_eq!(project(&policy, &caches[..1], &bound_cache).len(), 2);
        for other in [
            "node_modules/pkg/index.js",
            "node_modules/.vitest-cache",
            "node_modules/.vite",
            "vendor/.vitest-cache/abc",
            "src/pricing.ts",
        ] {
            assert_eq!(project(&policy, &[other], &[]).len(), 2, "{other}");
        }
        // Only a TypeScript or JavaScript repair carries the reading.
        policy.selected_target = CagePathRule::exact("tests/test_pricing.py")?;
        assert!(!policy.expects_typescript_test_runner_caches());
        assert_eq!(project(&policy, &caches[..1], &[]).len(), 2);
        Ok(())
    }

    /// A `.pyi` selected target is a Python repair too: the same caches are
    /// expected output.
    #[test]
    fn python_cache_exemption_stub_selected_target_also_expects_test_run_caches()
    -> Result<(), String> {
        let (fixture, mut policy) = python_fixture("python-cache-pyi", "")?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.pyi",
            "def test_a() -> None: ...\n",
        )?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "stub"])?;
        policy.selected_target = CagePathRule::exact("tests/test_pricing.pyi")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("tests/test_pricing.pyi")?];
        assert!(policy.expects_python_tool_caches());
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.pyi",
            "def test_a() -> int: ...\n",
        )?;
        write_fixture_file(&fixture, "__pycache__/pricing.cpython-313.pyc", "cache")?;
        write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        assert_eq!(
            verdict.changed_paths,
            vec!["tests/test_pricing.pyi".to_string()]
        );
        Ok(())
    }

    /// Run the Python fixture: capture, write `files`, evaluate.
    fn python_verdict(
        name: &str,
        gitignore: &str,
        files: &[(&str, &str)],
    ) -> Result<EditCageVerdict, String> {
        let (fixture, policy) = python_fixture(name, gitignore)?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        for (path, text) in files {
            write_fixture_file(&fixture, path, text)?;
        }
        evaluate_repository_edit_cage(&baseline)
    }

    fn assert_violates(verdict: &EditCageVerdict, paths: &[&str]) {
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        for path in paths {
            assert!(
                verdict.violations.iter().any(|v| v.path == *path),
                "{path}: {verdict:?}"
            );
        }
    }

    /// Negative control for #10699: a production edit alongside cache output
    /// still violates.
    #[test]
    fn python_cache_exemption_does_not_hide_a_production_edit() -> Result<(), String> {
        let verdict = python_verdict(
            "python-cache-prod",
            "__pycache__/\n",
            &[
                ("__pycache__/pricing.pyc", "cache"),
                ("pricing.py", "def discount(q):\n    return 0\n"),
            ],
        )?;
        assert_violates(&verdict, &["pricing.py"]);
        Ok(())
    }

    /// Negative control for #10699: new source files and misplaced
    /// cache-looking names are not caches, including a sourceless root-level
    /// `.pyc` (importable) and source inside a tool-cache directory.
    #[test]
    fn python_cache_exemption_does_not_hide_importable_or_misplaced_files() -> Result<(), String> {
        let verdict = python_verdict(
            "python-cache-source",
            "",
            &[
                ("helpers/pytest_cache.py", "x = 1\n"),
                ("subdir/.coverage", "not root data"),
                ("foo.pyc", "sourceless bytecode"),
                ("helpers/foo.pyo", "sourceless bytecode"),
                (".pytest_cache/evil.py", "x = 1\n"),
                (".mypy_cache/evil.pyi", "x: int\n"),
                (".pytest_cache/x.pyc", "bytecode"),
                (".ruff_cache/ext.so", "binary"),
                (".mypy_cache/ext.pyd", "binary"),
                (".pytest_cache/hook.pth", "import os"),
            ],
        )?;
        assert_violates(
            &verdict,
            &[
                "helpers/pytest_cache.py",
                "subdir/.coverage",
                "foo.pyc",
                "helpers/foo.pyo",
                ".pytest_cache/evil.py",
                ".mypy_cache/evil.pyi",
                ".pytest_cache/x.pyc",
                ".ruff_cache/ext.so",
                ".mypy_cache/ext.pyd",
                ".pytest_cache/hook.pth",
            ],
        );
        Ok(())
    }

    /// Positive controls for #10699: coverage data variants, a nested tool
    /// cache directory and `.pyo` bytecode are test-run output.
    #[test]
    fn python_cache_exemption_covers_coverage_variants_nested_caches_and_pyo() -> Result<(), String>
    {
        let verdict = python_verdict(
            "python-cache-positive",
            "",
            &[
                ("tests/test_pricing.py", "def test_a():\n    assert 1\n"),
                (".coverage.host.1234.abc", "data"),
                ("a/.pytest_cache/v/cache/nodeids", "[]"),
                ("tests/__pycache__/test_pricing.cpython-313.pyo", "cache"),
            ],
        )?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        Ok(())
    }

    fn ignored_inventory_bytes(paths: &[&str]) -> Vec<u8> {
        paths
            .iter()
            .flat_map(|path| path.bytes().chain(std::iter::once(b'\0')))
            .collect()
    }

    /// #10801: ignored Python cache paths are exempt before the capture cap, so
    /// a large `__pycache__` tree does not make the cage incomparable.
    #[test]
    fn python_tool_cache_exemption_skips_ignored_paths_before_capture_cap() -> Result<(), String> {
        let ignored = ignored_inventory_bytes(&[
            "__pycache__/a.pyc",
            "__pycache__/b.pyc",
            "__pycache__/c.pyc",
        ]);
        const CAP: usize = 2;
        let (_, ambiguous_without_exemption) =
            inventory_paths(&[], &[], &ignored, CAP, |_: &str| false)?;
        assert!(ambiguous_without_exemption);
        let (inventory, ambiguous_with_exemption) =
            inventory_paths(&[], &[], &ignored, CAP, is_python_tool_cache)?;
        assert!(!ambiguous_with_exemption);
        assert!(inventory.is_empty());
        Ok(())
    }

    /// #10801: hypothesis, htmlcov and root coverage.xml are test-run output;
    /// nested coverage.xml and importable source inside a cache dir stay observed.
    #[test]
    fn python_tool_cache_extended_directories_and_root_coverage_xml() -> Result<(), String> {
        assert!(is_python_tool_cache(".hypothesis/examples/x"));
        assert!(is_python_tool_cache("htmlcov/index.html"));
        assert!(is_python_tool_cache("coverage.xml"));
        assert!(!is_python_tool_cache("pkg/coverage.xml"));
        assert!(!is_python_tool_cache(".hypothesis/evil.py"));

        let verdict = python_verdict(
            "python-cache-extended",
            "",
            &[
                (".hypothesis/examples/x", "data"),
                ("htmlcov/index.html", "<html></html>"),
                ("coverage.xml", "<coverage></coverage>"),
                ("tests/test_pricing.py", "def test_a():\n    assert 1\n"),
            ],
        )?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );

        assert_violates(
            &python_verdict(
                "python-cache-nested-coverage-xml",
                "",
                &[("pkg/coverage.xml", "x")],
            )?,
            &["pkg/coverage.xml"],
        );
        assert_violates(
            &python_verdict(
                "python-cache-hypothesis-source",
                "",
                &[(".hypothesis/evil.py", "x = 1\n")],
            )?,
            &[".hypothesis/evil.py"],
        );
        Ok(())
    }

    /// #10801: a tracked hypothesis example file stays observed like other caches.
    #[test]
    fn python_tool_cache_exemption_keeps_tracked_hypothesis_file_observed() -> Result<(), String> {
        let (fixture, policy) = python_fixture("python-cache-tracked-hypothesis", "")?;
        write_fixture_file(&fixture, ".hypothesis/examples/tracked", "v1")?;
        git_ok(&fixture.root, &["add", "-f", "."])?;
        git_ok(
            &fixture.root,
            &["commit", "-qm", "track hypothesis example"],
        )?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(&fixture, ".hypothesis/examples/tracked", "v2")?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_violates(&verdict, &[".hypothesis/examples/tracked"]);
        Ok(())
    }

    /// Deleting an untracked cache file present at baseline is not an edit.
    #[test]
    fn python_cache_exemption_ignores_deleting_an_untracked_cache_file() -> Result<(), String> {
        let (fixture, policy) = python_fixture("python-cache-delete", "")?;
        write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::remove_file(fixture.root.join(".pytest_cache/v/cache/lastfailed"))
            .map_err(|err| format!("remove cache file: {err}"))?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    assert 1\n",
        )?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        Ok(())
    }

    /// Negative control for #10699: a tracked file with a cache-like name
    /// stays observed.
    #[test]
    fn python_cache_exemption_keeps_tracked_cache_named_files_observed() -> Result<(), String> {
        let (fixture, policy) = python_fixture("python-cache-tracked", "")?;
        write_fixture_file(&fixture, "tests/__pycache__/fixture.pyc", "v1")?;
        git_ok(&fixture.root, &["add", "-f", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "track pyc"])?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(&fixture, "tests/__pycache__/fixture.pyc", "v2")?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_violates(&verdict, &["tests/__pycache__/fixture.pyc"]);
        Ok(())
    }

    /// A baseline saved by a binary that predates the exemption still lists
    /// untracked cache files; the filtered after-capture omits them, which must
    /// not read as deletions (#10699). A tracked cache-shaped file deleted
    /// stays a violation.
    #[test]
    fn python_cache_exemption_normalizes_legacy_baselines() -> Result<(), String> {
        let (fixture, policy) = python_fixture("python-cache-legacy", "")?;
        write_fixture_file(&fixture, "tests/__pycache__/tracked.pyc", "v1")?;
        git_ok(&fixture.root, &["add", "-f", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "track pyc"])?;
        write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
        write_fixture_file(&fixture, "__pycache__/x.cpython-313.pyc", "cache")?;
        // Old-style capture: a non-Python target keeps the cache entries.
        let mut legacy_policy = policy.clone();
        legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
        let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
        assert!(
            baseline
                .paths
                .contains_key(".pytest_cache/v/cache/lastfailed")
        );
        assert!(baseline.paths.contains_key("__pycache__/x.cpython-313.pyc"));
        baseline.policy = policy;
        let baseline: AttemptBaseline = serde_json::from_str(
            &serde_json::to_string(&baseline).map_err(|err| format!("serialize: {err}"))?,
        )
        .map_err(|err| format!("deserialize: {err}"))?;

        fs::remove_file(fixture.root.join(".pytest_cache/v/cache/lastfailed"))
            .map_err(|err| format!("remove: {err}"))?;
        fs::remove_file(fixture.root.join("__pycache__/x.cpython-313.pyc"))
            .map_err(|err| format!("remove: {err}"))?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    assert 1\n",
        )?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );

        fs::remove_file(fixture.root.join("tests/__pycache__/tracked.pyc"))
            .map_err(|err| format!("remove tracked: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_violates(&verdict, &["tests/__pycache__/tracked.pyc"]);
        Ok(())
    }

    /// The delta-level skip gate (#10699) applies only to paths untracked on
    /// both sides: a cache-shaped file untracked at baseline that the agent
    /// then force-adds to the index is observed, and a modified legacy cache
    /// file is not reported either.
    #[test]
    fn python_cache_exemption_skip_gate_observes_a_force_added_cache_file() -> Result<(), String> {
        let (fixture, policy) = python_fixture("python-cache-force-add", "")?;
        write_fixture_file(&fixture, ".pytest_cache/v/cache/lastfailed", "{}")?;
        write_fixture_file(&fixture, "__pycache__/legacy.cpython-313.pyc", "v1")?;
        let mut legacy_policy = policy.clone();
        legacy_policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
        let mut baseline = capture_attempt_baseline(&fixture.root, &legacy_policy)?;
        baseline.policy = policy;

        write_fixture_file(&fixture, "__pycache__/legacy.cpython-313.pyc", "v2")?;
        write_fixture_file(
            &fixture,
            "tests/test_pricing.py",
            "def test_a():\n    assert 1\n",
        )?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );

        git_ok(
            &fixture.root,
            &["add", "-f", ".pytest_cache/v/cache/lastfailed"],
        )?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_violates(&verdict, &[".pytest_cache/v/cache/lastfailed"]);
        Ok(())
    }

    /// Negative control for #10699: a Rust repair does not get the Python
    /// exemption.
    #[test]
    fn python_cache_exemption_does_not_apply_to_a_rust_repair() -> Result<(), String> {
        let (fixture, mut policy) = python_fixture("python-cache-rust", "")?;
        policy.selected_target = CagePathRule::exact("tests/pricing.rs")?;
        policy.allowed_edit_surface = vec![CagePathRule::exact("tests/pricing.rs")?];
        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        write_fixture_file(&fixture, "__pycache__/pricing.pyc", "cache")?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_violates(&verdict, &["__pycache__/pricing.pyc"]);
        Ok(())
    }

    #[test]
    fn declared_cargo_build_output_rewrite_is_not_an_attempt_edit() -> Result<(), String> {
        let fixture = git_fixture("build-output-rewrite")?;
        commit_target_ignore(&fixture)?;
        write_cargo_build_output(&fixture, "baseline build")?;

        let declared = capture_attempt_baseline(&fixture.root, &build_output_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
        write_fixture_file(&fixture, "target/debug/deps/pricing-2", "new test binary")?;
        write_fixture_file(&fixture, "target/ripr/reports/agent-receipt.json", "{}")?;

        let verdict = evaluate_repository_edit_cage(&declared)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        // The command-owned `target/ripr` write is still observed inside the
        // declared build-output subtree.
        assert_eq!(
            verdict.changed_paths,
            vec![
                "target/ripr/reports/agent-receipt.json".to_string(),
                "tests/pricing.rs".to_string(),
            ]
        );

        // Alternate proof: the same rebuild under a policy that declares no
        // build output is caged, so the declaration is what admits it. It is a
        // separate attempt from the baseline build, because on Windows an
        // undeclared baseline refuses the rebuild's writes while it is held.
        drop(declared);
        write_cargo_build_output(&fixture, "baseline build")?;
        fs::write(fixture.root.join("tests/pricing.rs"), "fn boundary() {}\n")
            .map_err(|err| format!("reset selected test before undeclared capture: {err}"))?;
        git_ok(&fixture.root, &["checkout", "--", "tests/pricing.rs"])?;
        let undeclared = capture_attempt_baseline(&fixture.root, &policy()?)?;
        #[cfg(windows)]
        for relative in CARGO_BUILD_OUTPUT {
            assert_write_refused_by_cage(&fixture, relative)?;
        }
        #[cfg(not(windows))]
        {
            write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
            write_fixture_file(
                &fixture,
                "target/debug/deps/pricing-2",
                "second test binary",
            )?;
            let caged = evaluate_repository_edit_cage(&undeclared)?;
            assert_eq!(caged.status, EditCageVerdictStatus::Violated, "{caged:?}");
            for relative in CARGO_BUILD_OUTPUT
                .iter()
                .copied()
                .chain(["target/debug/deps/pricing-2"])
            {
                assert!(
                    caged.violations.iter().any(|violation| {
                        violation.kind == EditCageViolationKind::OutsideAllowedSurface
                            && violation.path == relative
                    }),
                    "undeclared build output {relative} must be a violation: {caged:?}"
                );
            }
        }
        drop(undeclared);
        Ok(())
    }

    #[test]
    fn declared_build_output_does_not_hide_other_writes() -> Result<(), String> {
        let fixture = git_fixture("build-output-boundary")?;
        // Only `target/debug/` and `notes.log` are ignored, so `target/notes.rs`
        // is an untracked-not-ignored path inside the build-output subtree.
        fs::write(
            fixture.root.join(".gitignore"),
            "target/debug/\nnotes.log\n",
        )
        .map_err(|err| format!("write ignore rules: {err}"))?;
        git_ok(&fixture.root, &["add", ".gitignore"])?;
        git_ok(&fixture.root, &["commit", "-qm", "ignore build output"])?;
        write_cargo_build_output(&fixture, "baseline build")?;
        write_fixture_file(&fixture, "target/debug/forbidden/state", "baseline")?;
        let mut policy = build_output_policy()?;
        policy
            .forbidden_paths
            .push(CagePathRule::subtree("target/debug/forbidden")?);

        let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        write_cargo_build_output(&fixture, "rebuilt by cargo test")?;
        write_fixture_file(&fixture, "notes.log", "ignored but not build output")?;
        write_fixture_file(&fixture, "target/notes.rs", "untracked, not ignored")?;
        // A forbidden ignored file inside the declared subtree stays caged: on
        // Windows the baseline refuses the write, elsewhere it is reported.
        #[cfg(windows)]
        assert_write_refused_by_cage(&fixture, "target/debug/forbidden/state")?;
        #[cfg(not(windows))]
        write_fixture_file(&fixture, "target/debug/forbidden/state", "rewritten")?;
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
            .map_err(|err| format!("write tracked source: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        let mut expected_changed = vec![
            "notes.log",
            "src/pricing.rs",
            "target/debug/forbidden/state",
            "target/notes.rs",
            "tests/pricing.rs",
        ];
        let mut expected_violations = vec![
            (EditCageViolationKind::OutsideAllowedSurface, "notes.log"),
            (
                EditCageViolationKind::OutsideAllowedSurface,
                "target/notes.rs",
            ),
            (EditCageViolationKind::ForbiddenPath, "src/pricing.rs"),
            (
                EditCageViolationKind::ForbiddenPath,
                "target/debug/forbidden/state",
            ),
        ];
        if cfg!(windows) {
            expected_changed.retain(|path| *path != "target/debug/forbidden/state");
            expected_violations.retain(|(_, path)| *path != "target/debug/forbidden/state");
        }
        assert_eq!(verdict.changed_paths, expected_changed);
        for (kind, path) in expected_violations {
            assert!(
                verdict
                    .violations
                    .iter()
                    .any(|violation| violation.kind == kind && violation.path == path),
                "{path} must remain a {kind:?} violation: {verdict:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn wildcard_rule_inside_build_output_disables_the_exclusion() -> Result<(), String> {
        let fixture = git_fixture("build-output-wildcard")?;
        commit_target_ignore(&fixture)?;
        write_cargo_build_output(&fixture, "baseline build")?;
        let mut policy = build_output_policy()?;
        let exclusive = String::from_utf8(ignored_inventory(&fixture.root, &policy)?)
            .map_err(|err| format!("ignored listing is not UTF-8: {err}"))?;
        assert!(!exclusive.contains("target/debug/"), "{exclusive:?}");

        policy
            .forbidden_paths
            .push(CagePathRule::subtree("target/debug/[x]")?);
        let listing = String::from_utf8(ignored_inventory(&fixture.root, &policy)?)
            .map_err(|err| format!("ignored listing is not UTF-8: {err}"))?;
        for relative in CARGO_BUILD_OUTPUT {
            assert!(
                listing.split('\0').any(|record| record == relative),
                "{relative} must be listed when the exclusion is disabled: {listing:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn ignored_build_output_policy_shape_is_validated_and_optional() -> Result<(), String> {
        let mut inside = build_output_policy()?;
        inside.ignored_build_output = Some(CagePathRule::subtree("tests")?);
        let mut exact = build_output_policy()?;
        exact.ignored_build_output = Some(CagePathRule::exact("target")?);
        for invalid_policy in [inside, exact] {
            let verdict = evaluate_edit_cage(
                &invalid_policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
                },
            );
            assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
            assert!(
                verdict
                    .violations
                    .iter()
                    .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy),
                "{verdict:?}"
            );
        }

        // Baselines captured before the field existed keep observing every
        // ignored path, and an undeclared policy serializes without it.
        let mut legacy =
            serde_json::to_value(policy()?).map_err(|err| format!("serialize policy: {err}"))?;
        assert!(legacy.get("ignored_build_output").is_none(), "{legacy}");
        if let Some(object) = legacy.as_object_mut() {
            object.remove("ignored_build_output");
        }
        let decoded: EditCagePolicy =
            serde_json::from_value(legacy).map_err(|err| format!("decode legacy policy: {err}"))?;
        assert_eq!(decoded.ignored_build_output, None);
        Ok(())
    }

    fn lockfile_policy() -> Result<EditCagePolicy, String> {
        let mut policy = policy()?;
        policy.forbidden_paths = vec![CagePathRule::subtree("src")?];
        policy.untracked_build_lockfile = Some(CagePathRule::exact("Cargo.lock")?);
        Ok(policy)
    }

    fn violation_paths(verdict: &EditCageVerdict) -> Vec<&str> {
        verdict
            .violations
            .iter()
            .map(|violation| violation.path.as_str())
            .collect()
    }

    #[test]
    fn untracked_build_lockfile_is_build_state_only_while_untracked() -> Result<(), String> {
        // Cargo creates the lockfile between the phases; Git never tracks it.
        let fixture = git_fixture("untracked-lockfile-created")?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
            .map_err(|err| format!("write generated lockfile: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        assert!(
            !verdict
                .changed_paths
                .iter()
                .any(|path| path == "Cargo.lock")
        );

        // Control: without the declaration the same lockfile is an edit.
        let fixture = git_fixture("untracked-lockfile-undeclared")?;
        let mut undeclared = lockfile_policy()?;
        undeclared.untracked_build_lockfile = None;
        let baseline = capture_attempt_baseline(&fixture.root, &undeclared)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
            .map_err(|err| format!("write generated lockfile: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);

        // Staging the generated lockfile makes it tracked: an edit again.
        let fixture = git_fixture("untracked-lockfile-staged")?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
            .map_err(|err| format!("write generated lockfile: {err}"))?;
        git_ok(&fixture.root, &["add", "Cargo.lock"])?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);

        // A lockfile tracked at the baseline stays observed when it changes.
        let fixture = git_fixture("tracked-lockfile-modified")?;
        fs::write(fixture.root.join("Cargo.lock"), "version = 4\n")
            .map_err(|err| format!("write tracked lockfile: {err}"))?;
        git_ok(&fixture.root, &["add", "Cargo.lock"])?;
        git_ok(&fixture.root, &["commit", "-qm", "track lockfile"])?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        fs::write(fixture.root.join("Cargo.lock"), "version = 4\n# updated\n")
            .map_err(|err| format!("modify tracked lockfile: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        assert_eq!(violation_paths(&verdict), vec!["Cargo.lock"]);
        Ok(())
    }

    #[test]
    fn later_operational_writes_leave_only_the_bound_delta() -> Result<(), String> {
        let mut policy = policy()?;
        policy
            .forbidden_paths
            .push(CagePathRule::exact("target/ripr/forbidden.json")?);
        policy
            .allowed_edit_surface
            .push(CagePathRule::exact("target/ripr/authored.json")?);
        let bound = delta_with_admitted_external_test(vec![
            AttemptPathChange::modified("tests/pricing.rs"),
            AttemptPathChange::added("target/ripr/workflow/agent-verify.json"),
        ]);
        let bound_verdict = evaluate_edit_cage(&policy, &bound);
        assert_eq!(bound_verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(
            bound_verdict.changed_paths,
            ["target/ripr/workflow/agent-verify.json", "tests/pricing.rs"]
        );
        let project = |changes: Vec<AttemptPathChange>| {
            without_later_operational_writes(
                &policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: bound.external_test_file_region.clone(),
                    changes,
                },
                &bound_verdict.changed_paths,
            )
        };

        // Output a later command wrote (a new receipt, a rewritten cache
        // entry) drops out, and the bound delta and verdict are recovered.
        let later = project(
            bound
                .changes
                .iter()
                .cloned()
                .chain([
                    AttemptPathChange::added("target/ripr/reports/agent-receipt.json"),
                    AttemptPathChange::modified("target/ripr/workflow/agent-status.json"),
                ])
                .collect(),
        );
        assert_eq!(later, bound);
        assert_eq!(evaluate_edit_cage(&policy, &later), bound_verdict);

        // Anything else still moves the delta: an edit outside the cage, a
        // forbidden or authored path under the operational subtree, a renamed
        // operational path, a changed kind for a bound path, a vanished bound
        // change, or an incomparable recomputation.
        for extra in [
            AttemptPathChange::added("notes.txt"),
            AttemptPathChange::modified("src/lib.rs"),
            AttemptPathChange::added("target/ripr/forbidden.json"),
            AttemptPathChange::added("target/ripr/authored.json"),
            AttemptPathChange::renamed("target/ripr/a.json", "target/ripr/b.json"),
        ] {
            let mut changes = bound.changes.clone();
            changes.push(extra.clone());
            assert_eq!(project(changes.clone()).changes, changes, "{extra:?}");
        }
        let changed_kind = vec![
            AttemptPathChange::modified("tests/pricing.rs"),
            AttemptPathChange::deleted("target/ripr/workflow/agent-verify.json"),
        ];
        assert_eq!(project(changed_kind.clone()).changes, changed_kind);
        let vanished = vec![AttemptPathChange::modified("tests/pricing.rs")];
        assert_ne!(project(vanished.clone()), bound);
        let incomparable = without_later_operational_writes(
            &policy,
            &AttemptDelta {
                comparable: false,
                inline_test_region: None,
                external_test_file_region: None,
                changes: bound.changes.clone(),
            },
            &bound_verdict.changed_paths,
        );
        assert!(!incomparable.comparable);
        Ok(())
    }

    #[test]
    fn untracked_build_lockfile_policy_shape_is_validated_and_optional() -> Result<(), String> {
        let mut subtree = lockfile_policy()?;
        subtree.untracked_build_lockfile = Some(CagePathRule::subtree("Cargo.lock")?);
        let mut selected = lockfile_policy()?;
        selected.untracked_build_lockfile = Some(CagePathRule::exact("tests/pricing.rs")?);
        for invalid_policy in [subtree, selected] {
            let verdict = evaluate_edit_cage(
                &invalid_policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
                },
            );
            assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
            assert!(
                verdict
                    .violations
                    .iter()
                    .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy),
                "{verdict:?}"
            );
        }
        let legacy =
            serde_json::to_value(policy()?).map_err(|err| format!("serialize policy: {err}"))?;
        assert!(legacy.get("untracked_build_lockfile").is_none(), "{legacy}");
        let decoded: EditCagePolicy =
            serde_json::from_value(legacy).map_err(|err| format!("decode legacy policy: {err}"))?;
        assert_eq!(decoded.untracked_build_lockfile, None);
        Ok(())
    }

    #[test]
    fn descendant_commits_are_evaluated_only_when_head_movement_is_admitted() -> Result<(), String>
    {
        // A committed focused test: incomparable under the exact-head rule,
        // compliant (with the committed path observed) when admitted.
        let fixture = git_fixture("committed-test")?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        git_ok(&fixture.root, &["commit", "-qam", "focused test"])?;
        let (exact, _) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::RequireBaselineHead,
        )?;
        assert!(!exact.comparable);
        let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::AdmitDescendantCommits,
        )?;
        assert!(delta.comparable);
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Compliant,
            "{verdict:?}"
        );
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);

        // A production change hidden in a commit whose worktree and index
        // were later restored to the baseline: only the commit range carries
        // it, and the cage still refuses it.
        let fixture = git_fixture("committed-production")?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        let base_head = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        fs::write(
            fixture.root.join("src/pricing.rs"),
            "pub fn price() { todo() }\n",
        )
        .map_err(|err| format!("write production edit: {err}"))?;
        git_ok(&fixture.root, &["commit", "-qam", "test and production"])?;
        git_ok(
            &fixture.root,
            &["checkout", &base_head, "--", "src/pricing.rs"],
        )?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::AdmitDescendantCommits,
        )?;
        assert!(delta.comparable);
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Violated,
            "{verdict:?}"
        );
        assert_eq!(violation_paths(&verdict), vec!["src/pricing.rs"]);

        // Rewritten history (an amend of the baseline commit) never
        // descends from the baseline head.
        let fixture = git_fixture("amended-baseline")?;
        let baseline = capture_attempt_baseline(&fixture.root, &lockfile_policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected edit: {err}"))?;
        git_ok(&fixture.root, &["commit", "-qa", "--amend", "--no-edit"])?;
        let (delta, verdict) = evaluate_repository_edit_cage_with_head_movement(
            &baseline,
            HeadMovement::AdmitDescendantCommits,
        )?;
        assert!(!delta.comparable);
        assert_eq!(
            verdict.status,
            EditCageVerdictStatus::Incomparable,
            "{verdict:?}"
        );
        Ok(())
    }

    #[test]
    fn changed_expected_output_uses_exact_identity_and_remains_compliant() -> Result<(), String> {
        let fixture = git_fixture("ignored-exact-expected-change")?;
        commit_target_ignore(&fixture)?;
        let path = fixture.root.join("target/ripr/cache.bin");
        fs::create_dir_all(
            path.parent()
                .ok_or_else(|| "missing cache parent".to_string())?,
        )
        .map_err(|err| format!("create expected cache parent: {err}"))?;
        let file =
            fs::File::create(&path).map_err(|err| format!("create expected cache: {err}"))?;
        // The 1 MiB mutation below sits between the five legacy sparse probe
        // offsets for this exact 16 MiB file.
        file.set_len(MAX_CAPTURE_FILE_BYTES)
            .map_err(|err| format!("size expected cache: {err}"))?;
        let original_modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("read expected cache timestamp: {err}"))?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        mutate_oversized_file(&fixture, "target/ripr/cache.bin")?;
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|err| format!("reopen expected cache: {err}"))?;
        file.set_times(fs::FileTimes::new().set_modified(original_modified))
            .map_err(|err| format!("restore expected cache timestamp: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(
            verdict.changed_paths,
            vec![
                "target/ripr/cache.bin".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        Ok(())
    }

    #[test]
    fn oversized_expected_output_is_incomparable_without_exact_identity() -> Result<(), String> {
        let fixture = git_fixture("ignored-oversized-expected-incomparable")?;
        commit_target_ignore(&fixture)?;
        create_oversized_ignored_file(&fixture, "target/ripr/cache.bin")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        assert_eq!(
            evaluate_repository_edit_cage(&baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );
        Ok(())
    }

    #[test]
    fn expected_write_hardlink_escape_is_incomparable() -> Result<(), String> {
        let fixture = git_fixture("expected-hardlink-escape")?;
        let external = external_fixture("expected-hardlink-escape")?;
        commit_target_ignore(&fixture)?;
        let external_file = external.root.join("outside.bin");
        fs::write(&external_file, "outside-before\n")
            .map_err(|err| format!("write external hardlink target: {err}"))?;
        let link = fixture.root.join("target/ripr/cache.bin");
        fs::create_dir_all(
            link.parent()
                .ok_or_else(|| "missing cache parent".to_string())?,
        )
        .map_err(|err| format!("create expected cache parent: {err}"))?;
        fs::hard_link(&external_file, &link)
            .map_err(|err| format!("create escaping hardlink: {err}"))?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(&link, "outside-after\n")
            .map_err(|err| format!("write through escaping hardlink: {err}"))?;
        assert_eq!(
            evaluate_repository_edit_cage(&baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );
        assert_eq!(
            fs::read_to_string(&external_file)
                .map_err(|err| format!("read external hardlink target: {err}"))?,
            "outside-after\n"
        );
        Ok(())
    }

    /// Retained repair-attempt artifacts accumulate (about 9 MB per attempt on
    /// a ~1000-seam repository). Their total size must not spend the exact
    /// content budget and make every later baseline ambiguous.
    #[test]
    fn retained_attempt_store_larger_than_the_capture_budget_is_not_ambiguous() -> Result<(), String>
    {
        let fixture = git_fixture("retained-attempt-store-budget")?;
        commit_target_ignore(&fixture)?;
        let store = fixture
            .root
            .join("target/ripr/repair-attempts/repair-attempt-old/artifacts");
        fs::create_dir_all(&store).map_err(|err| format!("create attempt store: {err}"))?;
        let chunk = vec![b'x'; (MAX_CAPTURE_FILE_BYTES / 2) as usize];
        let files = (MAX_CAPTURE_TOTAL_FILE_BYTES / chunk.len() as u64) + 2;
        for index in 0..files {
            fs::write(store.join(format!("before.{index}.json")), &chunk)
                .map_err(|err| format!("write retained artifact: {err}"))?;
        }
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        assert!(
            !baseline.is_ambiguous(),
            "retained attempt artifacts beyond the exact-capture budget must not make the baseline ambiguous"
        );
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        assert_eq!(
            evaluate_repository_edit_cage(&baseline)?.status,
            EditCageVerdictStatus::Compliant
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn staged_publication_pair_left_by_an_interrupted_writer_is_not_ambiguous() -> Result<(), String>
    {
        let fixture = git_fixture("staged-publication-pair")?;
        commit_target_ignore(&fixture)?;
        let dir = fixture
            .root
            .join("target/ripr/repair-attempts/attempt-1/artifacts");
        fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
        let destination = dir.join("after.check-findings.json");
        fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
        fs::hard_link(&destination, dir.join("after.check-findings.tmp-441-3"))
            .map_err(|err| format!("link staging name: {err}"))?;

        assert!(writable_path_components_are_safe(
            &fixture.root,
            "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
        )?);
        assert!(writable_path_components_are_safe(
            &fixture.root,
            "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.tmp-441-3"
        )?);
        Ok(())
    }

    /// The pair rule is limited to the attempt store (#12847): the same
    /// destination-plus-staging-name shape elsewhere is an unaccounted second
    /// name for the file and stays refused.
    #[cfg(unix)]
    #[test]
    fn staged_publication_pair_outside_the_attempt_store_stays_unsafe() -> Result<(), String> {
        let fixture = git_fixture("staged-pair-outside-store")?;
        commit_target_ignore(&fixture)?;
        // The sibling spellings share the store's name as a prefix without the
        // trailing separator (#13553): they are not the store.
        for dir_relative in [
            "src",
            "target/ripr/artifacts",
            "target/ripr/workflow",
            "target/ripr/repair-attempts-old",
            "target/ripr/repair-attempts-old/attempt-1/artifacts",
        ] {
            let dir = fixture.root.join(dir_relative);
            fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
            let destination = dir.join("lib.rs");
            fs::write(&destination, "{}\n")
                .map_err(|err| format!("write {dir_relative}: {err}"))?;
            fs::hard_link(&destination, dir.join("lib.tmp-1-1"))
                .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
            assert!(
                !writable_path_components_are_safe(
                    &fixture.root,
                    &format!("{dir_relative}/lib.rs")
                )?,
                "{dir_relative}: a staged pair outside the attempt store must stay unsafe"
            );
        }
        // The same shape inside the attempt store is still accepted.
        let store = fixture
            .root
            .join("target/ripr/repair-attempts/attempt-1/artifacts");
        fs::create_dir_all(&store).map_err(|err| format!("create store: {err}"))?;
        let destination = store.join("lib.rs");
        fs::write(&destination, "{}\n").map_err(|err| format!("write store file: {err}"))?;
        fs::hard_link(&destination, store.join("lib.tmp-1-1"))
            .map_err(|err| format!("link store staging name: {err}"))?;
        assert!(writable_path_components_are_safe(
            &fixture.root,
            "target/ripr/repair-attempts/attempt-1/artifacts/lib.rs"
        )?);
        Ok(())
    }

    /// A plain file spelled exactly like the store directory is not the store
    /// (#13553): the prefix carries its trailing separator, so a staging-shaped
    /// twin of that file stays refused.
    #[cfg(unix)]
    #[test]
    fn staged_pair_on_a_file_named_like_the_attempt_store_stays_unsafe() -> Result<(), String> {
        let fixture = git_fixture("staged-pair-store-named-file")?;
        commit_target_ignore(&fixture)?;
        let parent = fixture.root.join("target/ripr");
        fs::create_dir_all(&parent).map_err(|err| format!("create target/ripr: {err}"))?;
        let file = parent.join("repair-attempts");
        fs::write(&file, "{}\n").map_err(|err| format!("write store-named file: {err}"))?;
        fs::hard_link(&file, parent.join("repair-attempts.tmp-1-1"))
            .map_err(|err| format!("link staging name: {err}"))?;
        assert!(
            !writable_path_components_are_safe(&fixture.root, "target/ripr/repair-attempts")?,
            "a file named like the store must not borrow the store's pair exemption"
        );
        Ok(())
    }

    /// An explicit store outside `target/ripr` accepts the same interrupted
    /// pair, bound to its own `<store>/<attempt>` subtree and nothing else
    /// (#13553).
    #[cfg(unix)]
    #[test]
    fn explicit_store_staged_pair_is_scoped_to_its_attempt_subtree() -> Result<(), String> {
        let fixture = git_fixture("staged-pair-explicit-store")?;
        commit_target_ignore(&fixture)?;
        let mut policy = policy()?;
        policy.expected_operational_writes = vec![
            CagePathRule::subtree("target/ripr")?,
            CagePathRule::subtree("stores/one/attempt-1")?,
            CagePathRule::exact("notes/exact.rs")?,
        ];
        let scopes = explicit_store_pair_scopes(&policy);
        assert_eq!(
            scopes.iter().map(|rule| rule.path()).collect::<Vec<_>>(),
            vec!["stores/one/attempt-1"],
            "only the subtree outside target/ripr is the explicit store"
        );
        for (dir_relative, safe) in [
            ("stores/one/attempt-1/artifacts", true),
            ("stores/one/attempt-10/artifacts", false),
            ("stores/one/attempt-1-old", false),
            ("stores/two/attempt-1/artifacts", false),
            ("notes", false),
        ] {
            let dir = fixture.root.join(dir_relative);
            fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
            let file_name = if dir_relative == "notes" {
                "exact.rs"
            } else {
                "lib.rs"
            };
            let destination = dir.join(file_name);
            fs::write(&destination, "{}\n")
                .map_err(|err| format!("write {dir_relative}: {err}"))?;
            let staging = dir.join(format!("{}.tmp-1-1", file_name.trim_end_matches(".rs")));
            fs::hard_link(&destination, &staging)
                .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
            assert_eq!(
                writable_path_components_are_safe_in(
                    &fixture.root,
                    &format!("{dir_relative}/{file_name}"),
                    &scopes
                )?,
                safe,
                "{dir_relative}: staged pair acceptance"
            );
            // Without the explicit-store scope no spelling outside the default
            // store is accepted.
            assert!(
                !writable_path_components_are_safe(
                    &fixture.root,
                    &format!("{dir_relative}/{file_name}")
                )?,
                "{dir_relative}: default policy must keep refusing"
            );
        }
        Ok(())
    }

    /// The capture path carries the explicit store's scope into the pair rule
    /// (#13553): an interrupted pair in the store leaves the baseline
    /// comparable, while the same pair elsewhere under an operational write
    /// still marks it ambiguous.
    #[cfg(unix)]
    #[test]
    fn capture_accepts_an_explicit_store_pair_and_still_flags_other_pairs() -> Result<(), String> {
        let mut outcomes = Vec::new();
        for dir_relative in ["stores/one/attempt-1/artifacts", "target/ripr/artifacts"] {
            let fixture = git_fixture("capture-explicit-store-pair")?;
            commit_target_ignore(&fixture)?;
            let dir = fixture.root.join(dir_relative);
            fs::create_dir_all(&dir).map_err(|err| format!("create {dir_relative}: {err}"))?;
            let destination = dir.join("lib.rs");
            fs::write(&destination, "{}\n")
                .map_err(|err| format!("write {dir_relative}: {err}"))?;
            fs::hard_link(&destination, dir.join("lib.tmp-1-1"))
                .map_err(|err| format!("link staging name in {dir_relative}: {err}"))?;
            let mut policy = policy()?;
            policy
                .expected_operational_writes
                .push(CagePathRule::subtree("stores/one/attempt-1")?);
            let baseline = capture_attempt_baseline(&fixture.root, &policy)?;
            // The after phase re-captures through the same inventory path.
            let after = reevaluation_capture(&baseline)?;
            outcomes.push((dir_relative, baseline.is_ambiguous(), after.is_ambiguous()));
        }
        assert_eq!(
            outcomes,
            vec![
                ("stores/one/attempt-1/artifacts", false, false),
                ("target/ripr/artifacts", true, true)
            ],
            "the explicit store's pair is comparable; a pair outside any store is ambiguous"
        );
        Ok(())
    }

    /// A live publisher removes its staging name between the caller's `nlink`
    /// read and the directory listing (#12848). The stale two-link metadata
    /// must resolve to the single remaining link, not a transient refusal; a
    /// destination that still has a second link elsewhere stays refused.
    #[cfg(unix)]
    #[test]
    fn staging_name_removed_after_the_nlink_read_is_not_ambiguous() -> Result<(), String> {
        use std::os::unix::fs::MetadataExt as _;
        let fixture = git_fixture("staged-pair-live-writer")?;
        let external = external_fixture("staged-pair-live-writer")?;
        commit_target_ignore(&fixture)?;
        let dir = fixture
            .root
            .join("target/ripr/repair-attempts/attempt-1/artifacts");
        fs::create_dir_all(&dir).map_err(|err| format!("create store: {err}"))?;
        let destination = dir.join("after.json");
        fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
        let staging = dir.join("after.tmp-7-1");
        fs::hard_link(&destination, &staging).map_err(|err| format!("link staging: {err}"))?;
        let stale = fs::symlink_metadata(&destination).map_err(|err| format!("stat: {err}"))?;
        assert_eq!(stale.nlink(), 2, "fixture must read two links first");

        fs::remove_file(&staging).map_err(|err| format!("publisher unlink: {err}"))?;
        assert!(
            links_are_staged_publication_pair(&destination, &stale)?,
            "a pair that completed after the nlink read is one safe link"
        );

        // A second link outside the directory is not a completed publication.
        let outside = external.root.join("outside.json");
        fs::hard_link(&destination, &outside).map_err(|err| format!("link outside: {err}"))?;
        assert!(
            !links_are_staged_publication_pair(&destination, &stale)?,
            "an external second link must stay refused"
        );
        Ok(())
    }

    #[test]
    fn staged_publication_residue_is_detected_by_name_on_every_platform() -> Result<(), String> {
        assert!(is_staging_name("after.check-findings.tmp-441-3"));
        assert!(!is_staging_name("notes.tmp-x-1"));
        assert!(!is_staging_name("after.check-findings.json"));
        let fixture = git_fixture("staged-residue-by-name")?;
        let dir = fixture.root.join("artifacts");
        fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
        fs::write(dir.join("after.check-findings.json"), "{}\n")
            .map_err(|err| format!("write destination: {err}"))?;
        assert!(!directory_has_staged_publication_residue(&dir));
        fs::write(dir.join("after.check-findings.tmp-441-3"), "{}\n")
            .map_err(|err| format!("write staging: {err}"))?;
        assert!(directory_has_staged_publication_residue(&dir));
        assert_eq!(
            staged_publication_residue_names(&dir),
            vec!["after.check-findings.tmp-441-3".to_string()]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn staged_publication_residue_is_reported_for_currentness() -> Result<(), String> {
        let fixture = git_fixture("staged-publication-residue")?;
        let dir = fixture
            .root
            .join("target/ripr/repair-attempts/attempt-1/artifacts");
        assert!(!directory_has_staged_publication_residue(&dir));
        fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
        let destination = dir.join("after.check-findings.json");
        fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;
        assert!(!directory_has_staged_publication_residue(&dir));
        fs::write(dir.join("notes.tmp-x-1"), "{}\n").map_err(|err| format!("write: {err}"))?;
        assert!(!directory_has_staged_publication_residue(&dir));
        fs::hard_link(&destination, dir.join("after.check-findings.tmp-441-3"))
            .map_err(|err| format!("link staging name: {err}"))?;
        assert!(directory_has_staged_publication_residue(&dir));
        assert_eq!(
            staged_publication_residue_names(&dir),
            vec!["after.check-findings.tmp-441-3".to_string()]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_that_are_not_a_staged_publication_pair_stay_unsafe() -> Result<(), String> {
        let fixture = git_fixture("unstaged-hardlinks")?;
        let external = external_fixture("unstaged-hardlinks")?;
        commit_target_ignore(&fixture)?;
        let dir = fixture
            .root
            .join("target/ripr/repair-attempts/attempt-1/artifacts");
        fs::create_dir_all(&dir).map_err(|err| format!("create artifacts dir: {err}"))?;
        let destination = dir.join("after.check-findings.json");
        fs::write(&destination, "{}\n").map_err(|err| format!("write destination: {err}"))?;

        // A staging-shaped name for another stem, a non-numeric suffix, a third
        // link, and a link outside the directory each keep the path unsafe.
        for (label, extra) in [
            ("other stem", dir.join("receipt.tmp-1-1")),
            ("non-numeric", dir.join("after.check-findings.tmp-x-1")),
            ("plain alias", dir.join("alias.json")),
            ("external", external.root.join("outside.json")),
        ] {
            fs::hard_link(&destination, &extra).map_err(|err| format!("link {label}: {err}"))?;
            assert!(
                !writable_path_components_are_safe(
                    &fixture.root,
                    "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
                )?,
                "{label} link must stay unsafe"
            );
            fs::remove_file(&extra).map_err(|err| format!("unlink {label}: {err}"))?;
        }
        fs::hard_link(&destination, dir.join("after.check-findings.tmp-1-1"))
            .map_err(|err| format!("link first staging name: {err}"))?;
        fs::hard_link(&destination, dir.join("after.check-findings.tmp-2-1"))
            .map_err(|err| format!("link second staging name: {err}"))?;
        assert!(
            !writable_path_components_are_safe(
                &fixture.root,
                "target/ripr/repair-attempts/attempt-1/artifacts/after.check-findings.json"
            )?,
            "a third link must stay unsafe"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unchanged_expected_write_symlink_escape_is_incomparable() -> Result<(), String> {
        use std::os::unix::fs::symlink;

        let fixture = git_fixture("expected-symlink-escape")?;
        let external = external_fixture("expected-symlink-escape")?;
        commit_target_ignore(&fixture)?;
        let external_file = external.root.join("outside.bin");
        fs::write(&external_file, "outside-before\n")
            .map_err(|err| format!("write external symlink target: {err}"))?;
        let link = fixture.root.join("target/ripr/escape");
        fs::create_dir_all(
            link.parent()
                .ok_or_else(|| "missing link parent".to_string())?,
        )
        .map_err(|err| format!("create expected link parent: {err}"))?;
        symlink(&external.root, &link)
            .map_err(|err| format!("create escaping expected symlink: {err}"))?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(link.join("outside.bin"), "outside-after\n")
            .map_err(|err| format!("write through escaping symlink: {err}"))?;
        assert_eq!(
            evaluate_repository_edit_cage(&baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );
        assert_eq!(
            fs::read_to_string(&external_file)
                .map_err(|err| format!("read external symlink target: {err}"))?,
            "outside-after\n"
        );
        Ok(())
    }

    #[test]
    fn unbounded_repository_content_cannot_earn_compliance() -> Result<(), String> {
        let fixture = git_fixture("unbounded-content")?;
        let oversized = fixture.root.join("oversized.bin");
        let file = fs::File::create(&oversized)
            .map_err(|err| format!("create oversized fixture: {err}"))?;
        file.set_len(MAX_CAPTURE_FILE_BYTES + 1)
            .map_err(|err| format!("size oversized fixture: {err}"))?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;

        assert_eq!(
            evaluate_repository_edit_cage(&baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );
        Ok(())
    }

    #[test]
    fn aggregate_file_budget_fails_closed_before_reading() -> Result<(), String> {
        let fixture = git_fixture("aggregate-budget")?;
        let mut remaining = 1;
        let mut remaining_work = MAX_CAPTURE_TOTAL_WORK_BYTES;
        let identity = worktree_identity(
            &fixture.root,
            "tests/pricing.rs",
            &mut remaining,
            &mut remaining_work,
            false,
            false,
        )?;
        if identity != WorktreeIdentity::Other {
            return Err(format!(
                "file larger than remaining aggregate budget was accepted: {identity:?}"
            ));
        }
        if remaining != 1 {
            return Err("rejected file consumed aggregate budget".to_string());
        }
        Ok(())
    }

    #[test]
    fn aggregate_file_budget_restarts_for_the_stability_pass() -> Result<(), String> {
        let fixture = git_fixture("aggregate-budget-stability")?;
        fs::create_dir_all(fixture.root.join("bulk"))
            .map_err(|err| format!("create aggregate fixture directory: {err}"))?;
        for index in 0..3 {
            let path = fixture.root.join(format!("bulk/{index}.bin"));
            let file = fs::File::create(&path)
                .map_err(|err| format!("create aggregate fixture {}: {err}", path.display()))?;
            file.set_len(11 * 1024 * 1024)
                .map_err(|err| format!("size aggregate fixture {}: {err}", path.display()))?;
        }
        git_ok(&fixture.root, &["add", "bulk"])?;
        git_ok(
            &fixture.root,
            &["commit", "-qm", "add bounded tracked content"],
        )?;

        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
        Ok(())
    }

    #[test]
    fn repository_delta_retains_every_forbidden_attempt_edit() -> Result<(), String> {
        let fixture = git_fixture("forbidden")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write selected test: {err}"))?;
        fs::write(fixture.root.join("src/pricing.rs"), "pub fn changed() {}\n")
            .map_err(|err| format!("write production edit: {err}"))?;
        fs::write(fixture.root.join("Cargo.toml"), "[workspace]\nmembers=[]\n")
            .map_err(|err| format!("write config edit: {err}"))?;

        let verdict = evaluate_repository_edit_cage(&baseline)?;
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert_eq!(
            verdict.changed_paths,
            vec![
                "Cargo.toml".to_string(),
                "src/pricing.rs".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        assert_eq!(
            verdict
                .violations
                .iter()
                .filter(|violation| violation.kind == EditCageViolationKind::ForbiddenPath)
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn repository_delta_fails_closed_for_head_rename_case_and_symlink_ambiguity()
    -> Result<(), String> {
        let head = git_fixture("head-movement")?;
        let head_baseline = capture_attempt_baseline(&head.root, &policy()?)?;
        fs::write(head.root.join("tests/pricing.rs"), "fn concurrent() {}\n")
            .map_err(|err| format!("write concurrent commit: {err}"))?;
        git_ok(&head.root, &["add", "tests/pricing.rs"])?;
        git_ok(&head.root, &["commit", "-qm", "concurrent head movement"])?;
        assert_eq!(
            evaluate_repository_edit_cage(&head_baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );

        let renamed = git_fixture("rename")?;
        let rename_baseline = capture_attempt_baseline(&renamed.root, &policy()?)?;
        git_ok(
            &renamed.root,
            &["mv", "tests/pricing.rs", "tests/pricing_new.rs"],
        )?;
        assert_ne!(
            evaluate_repository_edit_cage(&rename_baseline)?.status,
            EditCageVerdictStatus::Compliant
        );

        let case = git_fixture("case-collision")?;
        let oid = git_text(&case.root, &["rev-parse", "HEAD:tests/pricing.rs"])?;
        git_ok(
            &case.root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},tests/Case.rs"),
            ],
        )?;
        git_ok(
            &case.root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},tests/case.rs"),
            ],
        )?;
        let case_baseline = capture_attempt_baseline(&case.root, &policy()?)?;
        fs::write(case.root.join("tests/pricing.rs"), "fn changed() {}\n")
            .map_err(|err| format!("write case fixture selected test: {err}"))?;
        assert_eq!(
            evaluate_repository_edit_cage(&case_baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );

        let symlink = git_fixture("symlink")?;
        let symlink_baseline = capture_attempt_baseline(&symlink.root, &policy()?)?;
        fs::write(symlink.root.join("link-target.txt"), "../outside.rs\n")
            .map_err(|err| format!("write symlink blob source: {err}"))?;
        let link_oid = git_text(&symlink.root, &["hash-object", "-w", "link-target.txt"])?;
        git_ok(
            &symlink.root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{link_oid},tests/pricing.rs"),
            ],
        )?;
        assert_eq!(
            evaluate_repository_edit_cage(&symlink_baseline)?.status,
            EditCageVerdictStatus::Incomparable
        );
        Ok(())
    }

    #[test]
    fn inventory_flags_non_ascii_case_pairs_as_ambiguous() {
        let (_, ambiguous) = inventory_paths(
            "\u{c9}.rs\0\u{e9}.rs\0".as_bytes(),
            b"",
            b"",
            10,
            |_: &str| false,
        )
        .unwrap_or_default();
        assert!(ambiguous);
        let (_, distinct) =
            inventory_paths("\u{e9}.rs\0e.rs\0".as_bytes(), b"", b"", 10, |_: &str| {
                false
            })
            .unwrap_or_default();
        assert!(!distinct);
    }

    #[test]
    fn nonzero_or_duplicate_index_stages_are_explicitly_ambiguous() -> Result<(), String> {
        let oid = "0".repeat(40);
        let nonzero = format!("100644 {oid} 2\ttests/pricing.rs\0");
        let mut paths = BTreeMap::new();
        let mut ambiguous = false;
        apply_index_records(&mut paths, &mut ambiguous, nonzero.as_bytes())?;
        if !ambiguous {
            return Err("nonzero index stage was accepted as comparable".to_string());
        }

        let duplicate =
            format!("100644 {oid} 0\ttests/pricing.rs\0100644 {oid} 0\ttests/pricing.rs\0");
        paths.clear();
        ambiguous = false;
        apply_index_records(&mut paths, &mut ambiguous, duplicate.as_bytes())?;
        if !ambiguous {
            return Err("duplicate index path was accepted as comparable".to_string());
        }
        Ok(())
    }

    #[test]
    fn real_merge_conflict_index_cannot_earn_compliance() -> Result<(), String> {
        let fixture = git_fixture("index-conflict")?;
        git_ok(&fixture.root, &["checkout", "-qb", "other"])?;
        fs::write(fixture.root.join("tests/pricing.rs"), "fn other() {}\n")
            .map_err(|err| format!("write other branch: {err}"))?;
        git_ok(&fixture.root, &["commit", "-qam", "other branch"])?;
        git_ok(&fixture.root, &["checkout", "-q", "-"])?;
        fs::write(fixture.root.join("tests/pricing.rs"), "fn primary() {}\n")
            .map_err(|err| format!("write primary branch: {err}"))?;
        git_ok(&fixture.root, &["commit", "-qam", "primary branch"])?;
        let merge_result = git_bytes(&fixture.root, &["merge", "other"]);
        if merge_result.is_ok() {
            return Err("fixture merge unexpectedly avoided a conflict".to_string());
        }
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        if !baseline.ambiguous {
            return Err("real unmerged index was accepted as comparable".to_string());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn no_follow_open_rejects_replacement_symlink_before_reading() -> Result<(), String> {
        use std::os::unix::fs::symlink;

        let fixture = git_fixture("no-follow-symlink")?;
        let path = fixture.root.join("replacement");
        symlink("tests/pricing.rs", &path)
            .map_err(|err| format!("create replacement symlink: {err}"))?;
        if open_regular_file_no_follow(&path).is_ok() {
            return Err("no-follow adapter opened a replacement symlink".to_string());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn nonblocking_open_rejects_fifo_without_waiting_for_a_writer() -> Result<(), String> {
        let fixture = git_fixture("nonblocking-fifo")?;
        git_ok(
            &fixture.root,
            &[
                "-c",
                "alias.make-fifo=!mkfifo",
                "make-fifo",
                "replacement-fifo",
            ],
        )?;
        let started = std::time::Instant::now();
        let file = open_regular_file_no_follow(&fixture.root.join("replacement-fifo"))
            .map_err(|err| format!("nonblocking FIFO open failed unexpectedly: {err}"))?;
        let metadata = file
            .metadata()
            .map_err(|err| format!("inspect opened FIFO: {err}"))?;
        if metadata.is_file() {
            return Err("opened FIFO was misclassified as a regular file".to_string());
        }
        if started.elapsed() >= Duration::from_secs(2) {
            return Err("FIFO adapter open blocked waiting for a writer".to_string());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn winsafe_authority_denies_rename_until_guard_drops_in_unicode_root() -> Result<(), String> {
        let fixture = git_fixture("winsafe authority café")?;
        let source = fixture.root.join("tests/pricing.rs");
        let destination = fixture.root.join("tests/renamed.rs");
        let guard = writable_regular_file_authority(&source)?
            .ok_or_else(|| "existing writable file had no winsafe authority".to_string())?;
        if fs::rename(&source, &destination).is_ok() {
            return Err("winsafe authority allowed pathname replacement".to_string());
        }
        drop(guard);
        fs::rename(&source, &destination)
            .map_err(|err| format!("rename after winsafe guard drop: {err}"))?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn winsafe_authority_refuses_hard_link() -> Result<(), String> {
        let fixture = git_fixture("winsafe-hardlink")?;
        let source = fixture.root.join("tests/pricing.rs");
        let link = fixture.root.join("tests/pricing-link.rs");
        fs::hard_link(&source, &link).map_err(|err| format!("create writable hard link: {err}"))?;
        match writable_regular_file_authority(&source) {
            Err(error) if error.contains("has 2 hard links") => Ok(()),
            Err(error) => Err(format!("unexpected winsafe authority error: {error}")),
            Ok(_) => Err("winsafe authority accepted a multiply linked file".to_string()),
        }
    }

    #[cfg(windows)]
    #[test]
    fn capture_handle_denies_windows_rename_until_closed() -> Result<(), String> {
        let fixture = git_fixture("deny-replacement-share")?;
        let source = fixture.root.join("tests/pricing.rs");
        let destination = fixture.root.join("tests/renamed.rs");
        let handle = open_regular_file_no_follow(&source)
            .map_err(|err| format!("open capture handle: {err}"))?;
        if fs::rename(&source, &destination).is_ok() {
            return Err("Windows capture handle allowed pathname replacement".to_string());
        }
        drop(handle);
        fs::rename(&source, &destination)
            .map_err(|err| format!("rename should succeed after capture closes: {err}"))?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unstaged_tracked_symlink_target_change_cannot_hide_beside_allowed_edit() -> Result<(), String>
    {
        use std::os::unix::fs::symlink;

        let fixture = git_fixture("symlink-target-change")?;
        let link = fixture.root.join("tests/tracked-link");
        symlink("pricing.rs", &link)
            .map_err(|err| format!("create tracked symlink fixture: {err}"))?;
        git_ok(&fixture.root, &["add", "tests/tracked-link"])?;
        git_ok(&fixture.root, &["commit", "-qm", "track symlink"])?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;

        fs::remove_file(&link).map_err(|err| format!("remove baseline symlink: {err}"))?;
        symlink("../Cargo.toml", &link)
            .map_err(|err| format!("retarget tracked symlink: {err}"))?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write simultaneous selected edit: {err}"))?;

        let after = super::reevaluation_capture(&baseline)?;
        let before_link = baseline
            .paths
            .get("tests/tracked-link")
            .ok_or_else(|| "baseline omitted tracked symlink".to_string())?;
        let after_link = after
            .paths
            .get("tests/tracked-link")
            .ok_or_else(|| "after-state omitted tracked symlink".to_string())?;
        if before_link.worktree_identity == after_link.worktree_identity {
            return Err("distinct worktree symlink targets collapsed to one identity".to_string());
        }
        let verdict = evaluate_edit_cage(
            &baseline.policy,
            &delta_from_repository_states_with_overrides(
                &baseline,
                &after,
                Some(&[]),
                &BTreeMap::new(),
            ),
        );
        if verdict.status != EditCageVerdictStatus::Incomparable {
            return Err(format!(
                "retargeted tracked symlink plus an allowed edit must fail closed, got {:?}",
                verdict.status
            ));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn forbidden_chmod_cannot_hide_beside_allowed_edit() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt as _;

        let fixture = git_fixture("forbidden-chmod")?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        let production = fixture.root.join("src/pricing.rs");
        let mut permissions = fs::metadata(&production)
            .map_err(|err| format!("inspect production permissions: {err}"))?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&production, permissions)
            .map_err(|err| format!("chmod production fixture: {err}"))?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write simultaneous selected edit: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        if verdict.status != EditCageVerdictStatus::Violated {
            return Err(format!(
                "forbidden chmod plus allowed edit must violate, got {:?}",
                verdict.status
            ));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn distinct_non_utf8_symlink_targets_remain_distinct() -> Result<(), String> {
        use std::os::unix::ffi::OsStringExt as _;
        use std::os::unix::fs::symlink;

        let fixture = git_fixture("non-utf8-symlink")?;
        let link = fixture.root.join("tests/tracked-link");
        symlink(std::ffi::OsString::from_vec(vec![b'a', 0x80]), &link)
            .map_err(|err| format!("create first non-UTF8 symlink: {err}"))?;
        git_ok(&fixture.root, &["add", "tests/tracked-link"])?;
        git_ok(&fixture.root, &["commit", "-qm", "track non-UTF8 symlink"])?;
        let baseline = capture_attempt_baseline(&fixture.root, &policy()?)?;
        fs::remove_file(&link).map_err(|err| format!("remove first symlink: {err}"))?;
        symlink(std::ffi::OsString::from_vec(vec![b'a', 0x81]), &link)
            .map_err(|err| format!("create second non-UTF8 symlink: {err}"))?;
        fs::write(
            fixture.root.join("tests/pricing.rs"),
            SELECTED_TEST_COMPLIANT_EDIT,
        )
        .map_err(|err| format!("write simultaneous selected edit: {err}"))?;
        let verdict = evaluate_repository_edit_cage(&baseline)?;
        if verdict.status != EditCageVerdictStatus::Incomparable {
            return Err(format!(
                "distinct non-UTF8 symlink target must fail closed, got {:?}",
                verdict.status
            ));
        }
        Ok(())
    }

    #[test]
    fn selected_test_plus_expected_receipt_write_is_compliant() -> Result<(), String> {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &delta_with_admitted_external_test(vec![
                AttemptPathChange::modified("./tests/pricing.rs"),
                AttemptPathChange::added("target/ripr/reports/agent-receipt.json"),
            ]),
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Compliant);
        assert!(verdict.violations.is_empty());
        assert_eq!(
            verdict.changed_paths,
            vec![
                "target/ripr/reports/agent-receipt.json".to_string(),
                "tests/pricing.rs".to_string()
            ]
        );
        Ok(())
    }

    #[test]
    fn forbidden_production_edit_wins_over_other_rules() -> Result<(), String> {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![
                    AttemptPathChange::modified("tests/pricing.rs"),
                    AttemptPathChange::modified("src/pricing.rs"),
                ],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::ForbiddenPath
                && violation.path == "src/pricing.rs"
        }));
        Ok(())
    }

    #[test]
    fn operational_write_does_not_substitute_for_the_selected_test() -> Result<(), String> {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::added(
                    "target/ripr/reports/agent-receipt.json",
                )],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::SelectedTargetNotChanged
        }));
        Ok(())
    }

    #[test]
    fn selected_target_delete_or_rename_is_not_a_compliant_repair() -> Result<(), String> {
        for change in [
            AttemptPathChange::deleted("tests/pricing.rs"),
            AttemptPathChange::renamed("tests/pricing.rs", "tests/pricing_new.rs"),
        ] {
            let verdict = evaluate_edit_cage(
                &policy()?,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes: vec![change],
                },
            );
            assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
            assert!(verdict.violations.iter().any(|violation| {
                violation.kind == EditCageViolationKind::UnexpectedDeletionOrRename
            }));
        }
        Ok(())
    }

    #[test]
    fn rename_into_selected_target_cannot_substitute_without_baseline_authority()
    -> Result<(), String> {
        let mut rename_policy = policy()?;
        rename_policy.allowed_edit_surface = vec![CagePathRule::subtree("tests")?];
        let verdict = evaluate_edit_cage(
            &rename_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::renamed(
                    "tests/other.rs",
                    "tests/pricing.rs",
                )],
            },
        );

        assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
        assert_eq!(
            verdict.changed_paths,
            vec!["tests/other.rs".to_string(), "tests/pricing.rs".to_string()]
        );
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::SelectedTargetNotChanged
        }));
        assert!(!verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::UnexpectedDeletionOrRename
                && violation.path == "tests/pricing.rs"
        }));
        Ok(())
    }

    #[test]
    fn subtree_selected_target_is_rejected_as_an_inexact_policy() -> Result<(), String> {
        let subtree_policy = EditCagePolicy {
            selected_target: CagePathRule::subtree("tests/pricing")?,
            allowed_edit_surface: vec![CagePathRule::subtree("tests/pricing")?],
            forbidden_paths: Vec::new(),
            expected_operational_writes: Vec::new(),
            ignored_build_output: None,
            untracked_build_lockfile: None,
            inline_test_module_target: false,
            external_test_file_target: false,
            declared_cargo_test_target: false,
            new_test_proposal: None,
        };
        let verdict = evaluate_edit_cage(
            &subtree_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("tests/pricing/boundary.rs")],
            },
        );

        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert_eq!(
            verdict.changed_paths,
            vec!["tests/pricing/boundary.rs".to_string()]
        );
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::InvalidPolicy
                && violation.reason.contains("one exact")
        }));
        Ok(())
    }

    #[test]
    fn selected_target_must_be_authored_and_disjoint_from_other_roles() -> Result<(), String> {
        let mut outside_authored_surface = policy()?;
        outside_authored_surface.allowed_edit_surface =
            vec![CagePathRule::exact("tests/other.rs")?];

        let mut operational_target = policy()?;
        operational_target.expected_operational_writes =
            vec![CagePathRule::exact("tests/pricing.rs")?];

        let mut forbidden_target = policy()?;
        forbidden_target
            .forbidden_paths
            .push(CagePathRule::exact("tests/pricing.rs")?);

        for invalid_policy in [
            outside_authored_surface,
            operational_target,
            forbidden_target,
        ] {
            let verdict = evaluate_edit_cage(
                &invalid_policy,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
                },
            );
            assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
            assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
            assert!(
                verdict
                    .violations
                    .iter()
                    .any(|violation| violation.kind == EditCageViolationKind::InvalidPolicy)
            );
        }
        Ok(())
    }

    #[test]
    fn deserialized_path_rules_reuse_the_repository_path_validator() -> Result<(), String> {
        let rule = r#"{"path":"./tests/pricing.rs","scope":"exact"}"#;
        let normalized =
            serde_json::from_str::<CagePathRule>(rule).map_err(|error| error.to_string())?;
        assert_eq!(normalized.path, "tests/pricing.rs");
        assert_eq!(normalized.scope, CagePathScope::Exact);
        // A backslash is a separator on Windows and a file-name byte on Unix
        // (#15908): the rule names the path Git reports on this platform.
        let backslash =
            serde_json::from_str::<CagePathRule>(r#"{"path":"tests\\pricing.rs","scope":"exact"}"#)
                .map_err(|error| error.to_string())?;
        assert_eq!(
            backslash.path,
            if cfg!(unix) {
                "tests\\pricing.rs"
            } else {
                "tests/pricing.rs"
            }
        );

        for invalid in [
            r#"{"path":"../tests/pricing.rs","scope":"exact"}"#,
            r#"{"path":"/tests/pricing.rs","scope":"exact"}"#,
        ] {
            require_invalid_json::<CagePathRule>(invalid)?;
        }
        let drive_path = format!("{}:\\tests\\pricing.rs", 'C');
        let drive_rule = serde_json::json!({"path": drive_path, "scope": "exact"});
        let drive_rule = serde_json::to_string(&drive_rule).map_err(|error| error.to_string())?;
        require_invalid_json::<CagePathRule>(&drive_rule)?;
        Ok(())
    }

    #[test]
    fn deserialized_path_changes_reject_incoherent_rename_shapes() -> Result<(), String> {
        let renamed = serde_json::from_str::<AttemptPathChange>(
            r#"{"path":"tests/new.rs","kind":"renamed","previous_path":"tests/old.rs"}"#,
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(
            renamed,
            AttemptPathChange::renamed("tests/old.rs", "tests/new.rs")
        );

        for invalid in [
            r#"{"path":"tests/new.rs","kind":"renamed"}"#,
            r#"{"path":"tests/new.rs","kind":"modified","previous_path":"tests/old.rs"}"#,
        ] {
            require_invalid_json::<AttemptPathChange>(invalid)?;
        }
        Ok(())
    }

    #[test]
    fn malformed_in_memory_change_shape_cannot_fabricate_target_movement() -> Result<(), String> {
        let mut authored_tests_policy = policy()?;
        authored_tests_policy.allowed_edit_surface = vec![CagePathRule::subtree("tests")?];
        let malformed_change = AttemptPathChange {
            path: PathBuf::from("tests/other.rs"),
            kind: AttemptPathChangeKind::Modified,
            previous_path: Some(PathBuf::from("tests/pricing.rs")),
            after_state: None,
        };

        let verdict = evaluate_edit_cage(
            &authored_tests_policy,
            &AttemptDelta {
                comparable: true,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![malformed_change],
            },
        );

        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert_eq!(
            verdict.changed_paths,
            vec!["tests/other.rs".to_string(), "tests/pricing.rs".to_string()]
        );
        assert!(verdict.violations.iter().any(|violation| {
            violation.kind == EditCageViolationKind::InvalidDelta
                && violation.path == "tests/other.rs"
        }));
        Ok(())
    }

    #[test]
    fn parent_drive_and_unc_paths_fail_closed() -> Result<(), String> {
        let drive_path = format!("{}:\\tests\\pricing.rs", 'C');
        let unc_path = ["", "", "server", "share", "test.rs"].join("\\");
        // `..\` and a leading `\` fail closed on every host, including Unix
        // where they are legal file-name bytes (#15908).
        let backslash_parent = ["..", "tests", "pricing.rs"].join("\\");
        for path in [
            "../tests/pricing.rs".to_string(),
            backslash_parent,
            drive_path,
            unc_path,
        ] {
            let verdict = evaluate_edit_cage(
                &policy()?,
                &AttemptDelta {
                    comparable: true,
                    inline_test_region: None,
                    external_test_file_region: None,
                    changes: vec![AttemptPathChange::modified(path)],
                },
            );
            assert_eq!(verdict.status, EditCageVerdictStatus::Violated);
            assert!(verdict.violations.iter().any(|violation| {
                violation.kind == EditCageViolationKind::InvalidOrEscapingPath
            }));
        }
        Ok(())
    }

    #[test]
    fn incomparable_delta_never_manufactures_compliance() -> Result<(), String> {
        let verdict = evaluate_edit_cage(
            &policy()?,
            &AttemptDelta {
                comparable: false,
                inline_test_region: None,
                external_test_file_region: None,
                changes: vec![AttemptPathChange::modified("tests/pricing.rs")],
            },
        );
        assert_eq!(verdict.status, EditCageVerdictStatus::Incomparable);
        assert_eq!(verdict.changed_paths, vec!["tests/pricing.rs".to_string()]);
        assert!(verdict.violations.is_empty());
        Ok(())
    }

    /// `--literal-pathspecs`: a target whose name contains glob metacharacters
    /// must not match a sibling entry (the sibling sorts first here, so the
    /// first listed entry would otherwise carry the wrong object id).
    #[test]
    fn inline_target_check_treats_glob_characters_literally() -> Result<(), String> {
        let fixture = git_fixture("literal-pathspec")?;
        fs::write(fixture.root.join("fA.rs"), "pub fn decoy() {}\n")
            .map_err(|err| format!("write decoy: {err}"))?;
        fs::write(fixture.root.join("f[AB].rs"), "pub fn target() {}\n")
            .map_err(|err| format!("write target: {err}"))?;
        git_ok(&fixture.root, &["add", "."])?;
        git_ok(&fixture.root, &["commit", "-qm", "glob names"])?;
        assert!(
            !inline_target_is_uncommitted(&fixture.root, "f[AB].rs"),
            "a committed, unchanged target was judged uncommitted via a glob sibling"
        );
        Ok(())
    }

    /// `diff.ignoreSubmodules=all` must not hide a committed gitlink change
    /// from the changed-path set.
    #[test]
    fn committed_changes_keep_a_gitlink_bump_under_ignore_submodules_all() -> Result<(), String> {
        let fixture = git_fixture("gitlink-committed")?;
        let baseline = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
        git_ok(
            &fixture.root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,2222222222222222222222222222222222222222,vendor/lib",
            ],
        )?;
        git_ok(&fixture.root, &["commit", "-qm", "gitlink"])?;
        let current = git_text(&fixture.root, &["rev-parse", "HEAD"])?;
        // Older Git needs the gitlink visible while committing the fixture.
        git_ok(&fixture.root, &["config", "diff.ignoreSubmodules", "all"])?;
        let changes = committed_changes(&fixture.root, &baseline, &current)?;
        let paths: Vec<_> = changes
            .unwrap_or_default()
            .into_iter()
            .map(|change| change.path)
            .collect();
        assert_eq!(paths, vec![PathBuf::from("vendor/lib")]);
        Ok(())
    }

    /// #15488: a Cargo workspace member is still a subdirectory of the work
    /// tree the attempt refuses, so its printed start must stay withheld. A
    /// nested Cargo project the enclosing workspace does not claim is a
    /// standalone project and keeps its start.
    #[test]
    fn a_workspace_member_root_is_still_a_subdirectory_but_an_unclaimed_project_is_not()
    -> Result<(), String> {
        let fixture = git_fixture("workspace-member")?;
        let top = fs::canonicalize(&fixture.root)
            .map_err(|err| format!("canonicalize fixture: {err}"))?;
        fs::write(
            top.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/member\"]\n",
        )
        .map_err(|err| format!("write workspace manifest: {err}"))?;
        let member = top.join("crates/member");
        fs::create_dir_all(member.join("src")).map_err(|err| format!("create member: {err}"))?;
        fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.0.0\"\n",
        )
        .map_err(|err| format!("write member manifest: {err}"))?;
        fs::write(member.join("src/lib.rs"), "pub fn price() {}\n")
            .map_err(|err| format!("write member source: {err}"))?;
        let standalone = top.join("fixtures/standalone/input");
        fs::create_dir_all(standalone.join("src"))
            .map_err(|err| format!("create standalone: {err}"))?;
        fs::write(
            standalone.join("Cargo.toml"),
            "[package]\nname = \"standalone\"\nversion = \"0.0.0\"\n",
        )
        .map_err(|err| format!("write standalone manifest: {err}"))?;
        fs::write(standalone.join("src/lib.rs"), "pub fn price() {}\n")
            .map_err(|err| format!("write standalone source: {err}"))?;
        git_ok(&top, &["add", "."])?;
        git_ok(&top, &["commit", "-qm", "workspace"])?;

        assert_eq!(
            enclosing_git_top_level_above(&member),
            Some(top.clone()),
            "a workspace member root must stay a subdirectory root"
        );
        assert_eq!(
            enclosing_git_top_level_above(&standalone),
            None,
            "an unclaimed nested Cargo project is its own root"
        );
        Ok(())
    }

    /// The member matcher decides the literal and single-trailing-glob shapes
    /// Cargo manifests use, and treats any other glob as covering so an
    /// undecidable pattern keeps the root a subdirectory root.
    #[test]
    fn member_patterns_decide_literals_and_trailing_globs() {
        assert!(member_pattern_covers("crates/ripr", "crates/ripr"));
        assert!(!member_pattern_covers(
            "crates/ripr",
            "crates/ripr-contract"
        ));
        assert!(!member_pattern_covers("crates/ripr", "fixtures/x/input"));
        assert!(member_pattern_covers("crates/*", "crates/ripr"));
        assert!(!member_pattern_covers("crates/*", "fixtures/x/input"));
        assert!(member_pattern_covers("tools/**", "tools/repo-policy"));
        assert!(!member_pattern_covers("tools/**", "fixtures/x/input"));
        // An undecidable glob covers, so the root stays a subdirectory root.
        assert!(member_pattern_covers("crates/*/nested", "crates/a/nested"));
        assert!(member_pattern_covers("*", "fixtures/x/input"));
    }
}
