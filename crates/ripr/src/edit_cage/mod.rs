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

/// Many paths' copies from one set of Git reads (#22092).
mod all_path_copies;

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

impl RepositoryPathState {
    /// Whether this saved, untracked state at `path` is the plain data a
    /// Python test run writes, by the rules the capture filter applies.
    fn is_plain_python_run_output(&self, path: &str) -> bool {
        self.index_entry.is_none()
            && match &self.worktree_identity {
                WorktreeIdentity::IgnoredFileProbe { snapshot, .. } => {
                    !snapshot.executable && (is_python_tool_cache(path) || is_tox_env_log(path))
                }
                WorktreeIdentity::File { executable, .. } => {
                    !executable && is_python_tool_cache(path)
                }
                WorktreeIdentity::Missing
                | WorktreeIdentity::Symlink(_)
                | WorktreeIdentity::Other => false,
            }
    }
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
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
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
    let committed = committed_copy(&listing)?;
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
    let mut copies = copies_from_rows(committed, worktree, stage);
    if read_entry {
        copies.read_entry(root, path);
    }
    Some(copies)
}

/// HEAD's mode and blob from one `ls-tree` row: `Some(None)` for no row (HEAD
/// does not carry the path), `None` for an entry that is not a regular-file
/// blob.
fn committed_copy(row: &str) -> Option<Option<(String, String)>> {
    if row.is_empty() {
        return Some(None);
    }
    let mut fields = row.split_ascii_whitespace();
    let (Some(mode), Some("blob"), Some(blob)) = (fields.next(), fields.next(), fields.next())
    else {
        return None;
    };
    (mode != "120000").then(|| Some((mode.to_string(), blob.to_string())))
}

/// One path's copies from HEAD's mode and blob, the worktree's blob and the
/// path's first `ls-files --stage -v` row (empty when the index does not carry
/// it). The entry holds only the modes and the skip-worktree tag.
fn copies_from_rows(
    committed: Option<(String, String)>,
    worktree: Option<String>,
    stage: Result<String, ()>,
) -> PathCopies {
    let field = |at: usize| {
        stage
            .as_ref()
            .ok()
            .and_then(|row| row.split_ascii_whitespace().nth(at))
    };
    let index_mode = field(1).map(str::to_string);
    let index_blob = field(2).map(str::to_string);
    let skip_worktree = matches!(field(0), Some("S" | "s"));
    let (committed_mode, committed) = committed.unzip();
    PathCopies {
        committed,
        worktree,
        index: stage.map(|_| index_blob),
        entry: Ok(EntryFacts {
            committed_mode,
            index_mode,
            skip_worktree,
            ..EntryFacts::default()
        }),
    }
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
    let filemode = core_filemode(root)?;
    let status = git_bytes(
        root,
        &[
            "--no-optional-locks",
            "--literal-pathspecs",
            "status",
            "--porcelain=v2",
            "-z",
            // A `status.showStash` header would read as the path's record.
            "--no-show-stash",
            "--untracked-files=all",
            "--ignored=no",
            "--",
            path,
        ],
    )
    .map_err(|_unreadable| ())?;
    let status = String::from_utf8(status).map_err(|_unreadable| ())?;
    entry_facts_from_status(
        &filemode,
        status.split('\0').find(|record| !record.is_empty()),
        committed_mode,
        index_mode,
        skip_worktree,
    )
}

/// `core.filemode` as Git reads it for `root`: `true` or `false`.
fn core_filemode(root: &Path) -> Result<String, ()> {
    git_text(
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
    .map_err(|_unreadable| ())
}

/// [`EntryFacts`] from the path's `git status --porcelain=v2` record, `None`
/// when status printed none for it.
fn entry_facts_from_status(
    filemode: &str,
    record: Option<&str>,
    committed_mode: Option<String>,
    index_mode: Option<String>,
    skip_worktree: bool,
) -> Result<EntryFacts, ()> {
    let mut intent_to_add = false;
    let mut status_worktree_mode = None;
    let status_silent = record.is_none();
    if let Some(record) = record {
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
    for (path, copies) in paths.iter().zip(all_path_copies::read(&root, &head, paths)) {
        let copies = copies?;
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
    let copies = match head.as_ref() {
        Some((root, head)) => all_path_copies::read(root, head, paths),
        None => paths.iter().map(|_| None).collect(),
    };
    paths
        .iter()
        .zip(copies)
        .filter_map(|(path, copies)| {
            let hazard = match copies {
                Some(copies) => copies.commit_hazard()?,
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
    let typescript_runner_caches = policy.expects_typescript_test_runner_caches();
    let plain_data = PlainDataFiles::new(&root);
    let (mut inventory, mut ambiguous) = inventory_paths(
        &tracked,
        &untracked,
        &ignored,
        MAX_CAPTURE_PATHS,
        |path, ignored_path| {
            (python_tool_caches
                && (is_python_tool_cache(path) || (ignored_path && is_tox_env_log(path)))
                && plain_data.contains(path))
                || (typescript_runner_caches && ignored_path && is_ignored_vitest_cache_path(path))
        },
    )?;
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
/// cache-like name is never exempted, and must check that the path is plain
/// data ([`PlainDataFiles`]), so a link or an executable is not either. Importable source never matches: a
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
        return !is_importable_non_bytecode(file);
    }
    parents.is_empty()
        && (*file == ".coverage" || file.starts_with(".coverage.") || *file == "coverage.xml")
}

fn is_importable_non_bytecode(file: &str) -> bool {
    const IMPORTABLE: [&str; 5] = [".py", ".pyi", ".so", ".pyd", ".pth"];
    IMPORTABLE.iter().any(|ext| file.ends_with(ext))
}

/// Whether `path` has the one shape a reused tox environment was observed to
/// write outside the interpreter and test-runner caches:
/// `.tox/<env>/log/<name>.log` at the repository root (#10801).
///
/// This is an allowlist on purpose. An exempt path is never compared, so a
/// shape that is not listed here stays observed: `tmp/`, `.tox-info.json`,
/// built distributions, everything under `lib/`, `bin/` and `Scripts/`, any
/// nested `.tox`, and all of `.nox/` (a reused nox environment writes only
/// bytecode there). Matching is case-sensitive. The capture also requires the
/// path to be Git-ignored, untracked and a plain data file
/// ([`PlainDataFiles`]).
fn is_tox_env_log(path: &str) -> bool {
    matches!(
        path.split('/').collect::<Vec<_>>().as_slice(),
        [".tox", _, "log", file] if file.ends_with(".log")
    )
}

/// The files below a repository root that an exemption may leave out: regular,
/// non-executable, and reached without crossing a symlink or Windows reparse
/// point. A link would let an exempt name stand for content elsewhere, so it
/// stays observed, as does anything that cannot be inspected.
struct PlainDataFiles<'a> {
    root: &'a Path,
    /// Asked of Git at the first executable file, once per capture.
    git_records_file_modes: std::cell::OnceCell<bool>,
}

impl<'a> PlainDataFiles<'a> {
    fn new(root: &'a Path) -> Self {
        Self {
            root,
            git_records_file_modes: std::cell::OnceCell::new(),
        }
    }

    fn contains(&self, relative: &str) -> bool {
        let mut current = self.root.to_path_buf();
        let mut components = relative.split('/').peekable();
        while let Some(component) = components.next() {
            current.push(component);
            let Ok(metadata) = fs::symlink_metadata(&current) else {
                return false;
            };
            if metadata.file_type().is_symlink() || is_windows_reparse_point(&metadata) {
                return false;
            }
            if components.peek().is_none() {
                return metadata.is_file()
                    && !(is_executable(&metadata) && self.git_records_file_modes());
            }
        }
        false
    }

    /// Where Git does not record executable bits (`core.fileMode=false`, as it
    /// sets itself on a Windows drive under WSL), every file can carry one, so
    /// the bit says nothing about what a test run wrote.
    fn git_records_file_modes(&self) -> bool {
        *self.git_records_file_modes.get_or_init(|| {
            git_text(self.root, &["config", "--type=bool", "core.fileMode"])
                .map_or(true, |value| value != "false")
        })
    }
}

/// Whether `path` is inside a Vitest cache directory under a `node_modules`
/// directory: `node_modules/.vite/**` (run-order results) or
/// `node_modules/.vitest-cache/**` (transformed-module cache), at the
/// repository root or any package below it. Vitest 5 also creates one ignored
/// non-executable file under `node_modules/.vitest/` on its first run.
///
/// The post-verdict currentness recompute exempts these: a cache written after
/// the verdict cannot change the static evidence the receipt describes, which
/// reads committed sources and tests (#11534).
fn is_typescript_test_runner_cache(path: &str, change: &AttemptPathChange) -> bool {
    if is_vitest_secret_token(path) {
        return change.kind == AttemptPathChangeKind::Added
            && matches!(
                &change.after_state,
                Some(RepositoryPathState {
                    index_entry: None,
                    worktree_identity: WorktreeIdentity::IgnoredFileProbe { snapshot, .. },
                }) if !snapshot.executable
            );
    }
    is_vitest_cache_dir_path(path)
}

fn is_vitest_secret_token(path: &str) -> bool {
    Path::new(path).ends_with("node_modules/.vitest/.vitest-secret-token")
}

/// A file beneath `node_modules/.vite/` or `node_modules/.vitest-cache/` at
/// any depth; the bare directory names never match.
fn is_vitest_cache_dir_path(path: &str) -> bool {
    let components = path.split('/').collect::<Vec<_>>();
    components.windows(2).enumerate().any(|(index, pair)| {
        pair[0] == "node_modules"
            && matches!(pair[1], ".vite" | ".vitest-cache")
            && index + 2 < components.len()
    })
}

/// The live edit cage's Vitest exemption (#17725): running the focused test
/// between `--phase before` and `continue`, as `check` itself suggests, writes
/// these caches, and refusing them made the attempt terminal. Only paths Git
/// already ignores qualify (the caller passes the ignored listing's flag), and
/// tracked paths are never exempt; ordinary `node_modules/<pkg>/` files stay
/// observed.
///
/// Accepted residual, the same trade as Python bytecode (#10801): the
/// transformed-module cache is executable data, so an agent could plant
/// transformed code there that a later Vitest run loads, invisible to the cage.
/// The receipt reports static evidence read from committed sources and tests,
/// which the cache cannot change; a test run remains separate proof.
fn is_ignored_vitest_cache_path(path: &str) -> bool {
    is_vitest_secret_token(path) || is_vitest_cache_dir_path(path)
}

fn inventory_paths(
    tracked: &[u8],
    untracked: &[u8],
    ignored: &[u8],
    max_paths: usize,
    mut exempt_untracked_or_ignored: impl FnMut(&str, bool) -> bool,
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
        if !from_tracked && exempt_untracked_or_ignored(&path, ignored_path) {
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
        // A baseline saved before the Python cache exemption (#10699), or
        // before the tox log one (#10801), still lists untracked files that
        // the filtered after-capture omits, so they would read as deletions.
        // Only an absent after side is skipped: a link, an executable or a
        // no-longer-ignored log at that path is captured and stays observed.
        if new.is_none()
            && before.policy.expects_python_tool_caches()
            && old.is_some_and(|state| state.is_plain_python_run_output(&path))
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
    let expects_ts_caches = policy.expects_typescript_test_runner_caches();
    let operational_only = |path: &str, change: &AttemptPathChange| {
        (policy
            .expected_operational_writes
            .iter()
            .any(|rule| rule.matches(path))
            || (expects_ts_caches && is_typescript_test_runner_cache(path, change)))
            && !policy.selected_target.matches(path)
            && !policy
                .allowed_edit_surface
                .iter()
                .any(|rule| rule.matches(path))
            && !policy.forbidden_paths.iter().any(|rule| rule.matches(path))
    };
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
                        operational_only(&path, change)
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

/// The Git top-level above `root` when `root` is not exactly it, asked as
/// [`canonical_repository_root`] asks (same command, environment and
/// deadline), so a surface that prints a repair start never offers one the
/// attempt refuses, and never withholds one it would accept. `None` at the
/// top-level, or when Git cannot say (the attempt's own refusals then apply).
/// The before-phase entry and every start-printing surface share it (#15488).
/// A Cargo project nested in another work tree is no exception, workspace
/// member or not: the attempt refuses it too (#16428, #16498).
pub(crate) fn exact_git_top_level_above(root: &Path) -> Option<PathBuf> {
    let requested = fs::canonicalize(root).ok()?;
    let top = git_text(&requested, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = fs::canonicalize(&top).ok()?;
    (requested != top).then_some(top)
}

/// The cage's refusal text for a non-top-level attempt root, produced before
/// any attempt state is written.
pub(crate) fn subdirectory_attempt_root_refusal(root: &Path) -> Option<String> {
    let top = exact_git_top_level_above(root)?;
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
    #[cfg(not(unix))]
    let _ = explicit_store_scopes;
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
    /// which writes Vitest caches. The post-verdict currentness reading
    /// excludes them (see [`is_typescript_test_runner_cache`]), and the live
    /// cage leaves Git-ignored ones out of its inventory
    /// (see [`is_ignored_vitest_cache_path`], #17725).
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
mod tests;
