//! Object-backed execution of a [`GitCandidateSubject`] (#3237 / #3277,
//! R2).
//!
//! R1 (#3276) bound the subject's identity; this module resolves that
//! identity through Git object plumbing and produces the two inputs the
//! existing analyzers need — the exact base→candidate unified diff and a
//! materialized candidate root — without consulting the worktree or the
//! index:
//!
//! - identities are validated with `git rev-parse` / `git cat-file -e`
//!   (read-only plumbing; no ref, index, or worktree mutation);
//! - the diff is `git diff-tree` between the two **trees**, preserving
//!   add/delete/rename/type-change information;
//! - the candidate root is materialized from the candidate tree alone
//!   through one streaming `git cat-file --batch` process (two git spawns
//!   total with the `ls-tree` listing, regardless of tree size; #5015)
//!   into a fresh temp directory, so every byte comes from the bound tree;
//! - any failure (missing base/candidate, unsupported object mode,
//!   traversal, materialization error) fails closed naming the exact
//!   identity — never an empty analysis.

use crate::domain::{
    GitCandidateBase, GitCandidateSubject, GitCandidateSubjectError as SubjectError,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Bounded invocation deadline for each plumbing call.
const GIT_DEADLINE: Option<Duration> = Some(Duration::from_mins(1));

/// Upper bound on the total materialized candidate tree size. A tree whose
/// materialized bytes exceed it fails closed with a named limit instead of
/// an unbounded disk write.
const MAX_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;
/// The resolved, analyzed form of one immutable subject: the derived
/// unified diff, the materialized candidate root (owned temp directory
/// — dropping the guard removes it), and the identities the diff was
/// derived from (recorded for R3 output projection).
pub(crate) fn subject_identity(resolved: &ResolvedGitCandidate) -> String {
    format!(
        "base_tree={} candidate_tree={}",
        resolved.base_tree, resolved.candidate_tree
    )
}

/// The resolved, analyzed form of one immutable subject: the derived
/// unified diff, the materialized candidate root (owned temp directory
/// — dropping the guard removes it), and the identities the diff was
/// derived from (recorded for R3 output projection).
pub(crate) struct ResolvedGitCandidate {
    pub(crate) base_tree: String,
    pub(crate) candidate_tree: String,
    pub(crate) diff: String,
    pub(crate) root: PathBuf,
    /// Removes the materialized root on drop; keep alive for the run.
    pub(crate) _cleanup: TempRootGuard,
}

pub(crate) struct TempRootGuard(PathBuf);

impl TempRootGuard {
    /// Remove the root and, if that fails, report it to `sink`.
    ///
    /// `Drop` delegates here in full so the warning is assertable. Asserting
    /// it any other way is not possible: `Drop` can neither return the error
    /// nor be handed a channel, and a test that re-derives the message by
    /// calling the helpers itself proves nothing about what `Drop` wrote —
    /// deleting the write would leave such a test green.
    fn clean_up_reporting_to(&self, sink: &mut dyn std::io::Write) {
        // A cleanup failure leaves an extracted copy of the candidate tree on
        // disk. Discarding it would make an unbounded, invisible disk leak
        // indistinguishable from a clean run, so name the path an operator
        // has to remove.
        if let Err(error) = remove_temp_root(&self.0) {
            // Report fallibly, discarding the write result. `eprintln!` panics
            // when the stderr write fails (a closed descriptor, a non-blocking
            // pipe), and this runs in `Drop` — possibly while a panic is
            // already unwinding, where a second panic aborts the process.
            // Losing a warning is strictly better than turning a disk-cleanup
            // problem into an abort.
            let _ = writeln!(sink, "{}", cleanup_failure_report(&self.0, &error));
        }
    }
}

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        self.clean_up_reporting_to(&mut std::io::stderr());
    }
}

/// The operator-facing text for a cleanup that could not be performed.
fn cleanup_failure_report(path: &Path, error: &std::io::Error) -> String {
    // The temp root normally comes from the OS temp dir, but `TMPDIR` is
    // environment text and this writes to the handle directly, past the
    // library's stderr guard.
    crate::terminal_text::terminal_safe(format!(
        "ripr: candidate materialization root could not be removed: {} ({error}); \
         remove it manually to reclaim the space",
        path.display()
    ))
}

/// Remove one materialization root, retrying once.
///
/// One retry absorbs a transient hold (an antivirus scan or a still-closing
/// handle on Windows). A second failure is real and is returned to the caller.
fn remove_temp_root(path: &Path) -> std::io::Result<()> {
    match remove_temp_root_once(path) {
        Ok(()) => Ok(()),
        Err(_) => remove_temp_root_once(path),
    }
}

/// One removal attempt. A path that is already gone is success: what must not
/// survive is the root, not this particular call — a guard dropped after a
/// manual cleanup has nothing to report.
fn remove_temp_root_once(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn failed(detail: String) -> SubjectError {
    SubjectError::ExecutionFailed { detail }
}

fn git(root: &Path, args: &[&str], deadline: Option<Duration>) -> Result<String, SubjectError> {
    let named = |detail: String| SubjectError::ExecutionFailed { detail };
    let output = crate::git::run_git_output_with_deadline(root, args, deadline)
        .map_err(|error| named(error.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.lines().next().unwrap_or("unknown git error").trim();
        return Err(named(format!(
            "git {} failed with {}: {detail}",
            args.first().unwrap_or(&""),
            output.status
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Resolve the base side to one exact tree object ID, using the
/// repository's real empty-tree semantics when no base is requested.
fn resolve_base_tree(
    subject: &GitCandidateSubject,
    deadline: Option<Duration>,
) -> Result<String, SubjectError> {
    match &subject.base {
        GitCandidateBase::EmptyTree => {
            // The empty tree's object ID is fixed per hash format; ask
            // the repository which format it uses rather than writing
            // an object or passing a literal empty filename (the old
            // `hash-object -t tree ""` fallback always failed with
            // "could not open ''").
            let format = git(
                &subject.repository_root,
                &["rev-parse", "--show-object-format"],
                deadline,
            )?;
            let empty_tree_id = match format.trim() {
                "sha256" => "6ef19b41225c5369f1c104d45d8d85efa9d058d53bc6434cd0f5d23e5dc71d12",
                _ => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            };
            git(
                &subject.repository_root,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("{empty_tree_id}^{{tree}}"),
                ],
                deadline,
            )
        }
        // One-step peel: a treeish may name a commit, tag, or tree;
        // `^{tree}` resolves all three without rejecting the model's
        // own documented tree-OID shape.
        GitCandidateBase::Treeish(treeish) => git(
            &subject.repository_root,
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{tree}}", treeish.as_str()),
            ],
            deadline,
        ),
    }
}

/// Validate that the candidate names one existing tree object.
fn resolve_candidate_tree(
    subject: &GitCandidateSubject,
    deadline: Option<Duration>,
) -> Result<String, SubjectError> {
    let treeish = subject.candidate_tree.as_str();
    // One-step peel: the model documents a tree object ID; `^{tree}`
    // accepts a tree directly and still resolves commits and tags.
    git(
        &subject.repository_root,
        &["rev-parse", "--verify", &format!("{treeish}^{{tree}}")],
        deadline,
    )
}

/// Derive the base→candidate unified diff from the trees alone.
fn derive_diff(
    root: &Path,
    base: &str,
    candidate: &str,
    deadline: Option<Duration>,
) -> Result<String, SubjectError> {
    // -M preserves rename information so the pipeline's pinned
    // rename semantics (pure-rename paths produce no probes) fire for
    // subject runs too (#3296 review: without -M a pure rename became
    // delete+add and probed unchanged content).
    git(
        root,
        &[
            // Pin path quoting (#3601): ambient `core.quotePath=false` would
            // emit raw non-UTF-8 path bytes that the lossy decode in `git()`
            // collapses onto one U+FFFD path.
            "-c",
            "core.quotePath=true",
            // No `--ignore-submodules=none` here: verified that `diff-tree`
            // ignores `diff.ignoreSubmodules` (a gitlink change stays in its
            // output under `all`), so the pin would be a no-op.
            "diff-tree",
            "--unified=0",
            "--no-ext-diff",
            "--root",
            "-M",
            base,
            candidate,
        ],
        deadline,
    )
}

/// Materialize the candidate tree into a fresh temp directory through ONE
/// streaming `git cat-file --batch` process (#5015; before this, one
/// sequential `git cat-file` subprocess per file, each carrying the full
/// per-invocation deadline, multiplied the worst case to N × git_timeout and
/// paid a process spawn per file). Every byte still comes from the bound
/// blobs; the worktree and index are never consulted.
fn materialize(
    root: &Path,
    candidate_tree: &str,
    deadline: Option<Duration>,
) -> Result<(PathBuf, TempRootGuard), SubjectError> {
    materialize_selected(
        root,
        candidate_tree,
        deadline,
        MAX_ARCHIVE_BYTES,
        usize::MAX,
        |_, _| Ok(true),
    )
}

/// Read only Go inputs from the commit used to generate this diff. Git scopes
/// ls-tree paths to its working directory, including a nested analysis root.
#[cfg(feature = "lang-go")]
pub(crate) fn materialize_go_inputs(
    root: &Path,
    commit: &str,
    deadline: Option<Duration>,
) -> Result<(PathBuf, TempRootGuard), SubjectError> {
    use super::go_package::selection::{
        GO_SYNTAX_MAX_BYTES, GO_SYNTAX_MAX_ENTRIES, is_project_file,
    };
    let commit = crate::domain::GitObjectId::parse(commit)?;
    materialize_selected(
        root,
        commit.as_str(),
        deadline,
        GO_SYNTAX_MAX_BYTES,
        GO_SYNTAX_MAX_ENTRIES,
        |path, kind| {
            let mut components = path.split('/');
            let name = components.next_back().unwrap_or_default();
            for parent in components {
                if super::workspace::is_ignored_dir_name(parent) {
                    return Ok(false);
                }
                if is_project_file(parent) {
                    return Err(failed(format!(
                        "Go project file is a directory in the selected tree: `{path}`"
                    )));
                }
            }
            if kind == "commit" {
                return if super::workspace::is_ignored_dir_name(name) {
                    Ok(false)
                } else {
                    Err(failed(format!(
                        "Go inputs below Git link `{path}` are unavailable in the selected tree"
                    )))
                };
            }
            Ok(super::language::is_go_source_path(Path::new(path)) || is_project_file(name))
        },
    )
}

fn materialize_selected(
    root: &Path,
    candidate_tree: &str,
    deadline: Option<Duration>,
    max_bytes: usize,
    max_entries: usize,
    includes: impl Fn(&str, &str) -> Result<bool, SubjectError>,
) -> Result<(PathBuf, TempRootGuard), SubjectError> {
    // Unique per invocation: concurrent runs (or racing tests) never
    // share a materialization directory, and a stale directory from a
    // crashed run can never be silently reused.
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0)
    );
    let base_dir = std::env::temp_dir().join("ripr-git-candidate").join(unique);
    let target = base_dir.join(candidate_tree);
    // Arm cleanup BEFORE any fallible work. Every `?` below returns early,
    // and until this guard exists those paths leave `base_dir` — which by
    // then holds an extracted copy of the candidate tree — on disk forever.
    // A fail-closed subject (an unsupported entry mode, a git failure, a
    // bounded-read overrun) must not cost a permanent temp directory; only
    // the success path hands the guard to the caller, who holds it for as
    // long as the materialization is in use.
    let cleanup = TempRootGuard(base_dir.clone());
    if target.exists() {
        // A stale directory from a crashed run must not be reused: its
        // bytes are unverified. Remove and re-create deterministically.
        std::fs::remove_dir_all(&target).map_err(|error| {
            failed(format!(
                "stale materialization could not be removed: {error}"
            ))
        })?;
    }
    std::fs::create_dir_all(&target)
        .map_err(|error| failed(format!("materialization dir failed: {error}")))?;
    // Materialize straight from blob identities. `git archive` honors
    // `.gitattributes` (e.g. `*.rs text eol=crlf`) even with
    // `core.autocrlf=false`, so extracted bytes could silently differ from
    // the bound blob identity (#3548 review); `ls-tree` + `cat-file --batch`
    // emit raw blob bytes only.
    // ONE overall deadline bounds the whole materialization phase, both git
    // processes included: the clock starts here, `ls-tree` runs inside
    // whatever remains, and the batch session receives only what is left
    // after listing and validation — so a slow listing followed by a slow
    // batch stream still cannot exceed one deadline.
    let budget = deadline.unwrap_or(Duration::from_mins(1));
    let budget_started = std::time::Instant::now();
    let listing = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &["ls-tree", "-r", "-z", candidate_tree],
        budget.saturating_sub(budget_started.elapsed()),
        max_bytes,
    )
    .map_err(|error| failed(format!("git ls-tree failed: {error}")))?;
    if !listing.status.success() {
        return Err(failed(
            "git ls-tree of the candidate tree failed".to_string(),
        ));
    }
    // Validate every entry up front — non-UTF-8 paths, unsupported modes,
    // and traversal attempts fail closed with the existing named errors
    // before any byte is materialized, so a partially written tree can
    // never be mistaken for a complete one.
    let mut entries: Vec<(String, String)> = Vec::new();
    for entry in listing.stdout.split(|byte| *byte == 0) {
        if entry.is_empty() {
            continue;
        }
        // Tree paths are repo-relative and must survive identity intact:
        // a non-UTF-8 path fails closed instead of lossily collapsing
        // distinct names (#3545 family).
        let text = std::str::from_utf8(entry).map_err(|_utf8_error| {
            failed(
                "candidate tree entry is not valid UTF-8; refusing lossy materialization"
                    .to_string(),
            )
        })?;
        let Some((meta, path)) = text.split_once('\t') else {
            return Err(failed(format!(
                "malformed ls-tree entry without a TAB separator: {text}"
            )));
        };
        let mut meta_parts = meta.split_whitespace();
        let mode = meta_parts.next().unwrap_or_default();
        let kind = meta_parts.next().unwrap_or_default();
        let object = meta_parts.next().unwrap_or_default();
        if !includes(path, kind)? {
            continue;
        }
        if entries.len() >= max_entries {
            return Err(failed(format!(
                "candidate tree materialization exceeded the {max_entries}-entry limit"
            )));
        }
        if kind != "blob" || !(mode == "100644" || mode == "100755") {
            return Err(failed(format!(
                "unsupported tree entry mode `{mode}` (`{kind}`) for `{path}`: the candidate tree contains a non-file object ripr cannot faithfully materialize"
            )));
        }
        // Validate the join up front so a traversal attempt fails before
        // any byte is materialized.
        let _destination = safe_join(&target, path)?;
        entries.push((path.to_string(), object.to_string()));
    }
    if entries.is_empty() {
        return Ok((target.clone(), cleanup));
    }
    // The batch session gets only the budget left after listing and
    // validation.
    let session_budget = budget.saturating_sub(budget_started.elapsed());
    let mut session = crate::git::CatFileBatch::spawn(root, session_budget)
        .map_err(|error| failed(format!("git cat-file --batch failed: {error}")))?;
    let mut total_bytes: u64 = 0;
    let mut chunk = vec![0_u8; 64 * 1024];
    for (path, object) in &entries {
        let destination = safe_join(&target, path)?;
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| failed(format!("materialization mkdir failed: {error}")))?;
        }
        let Some(size) = session
            .request_blob(object)
            .map_err(|error| failed(format!("git cat-file blob {object} failed: {error}")))?
        else {
            return Err(failed(format!("git cat-file blob {object} is missing")));
        };
        total_bytes = total_bytes.checked_add(size).ok_or_else(|| {
            failed("candidate tree materialization byte total overflowed".to_string())
        })?;
        if total_bytes > max_bytes as u64 {
            return Err(failed(format!(
                "candidate tree materialization exceeded the {max_bytes}-byte total limit"
            )));
        }
        let mut file = std::fs::File::create(&destination)
            .map_err(|error| failed(format!("materialization write failed: {error}")))?;
        let mut remaining = size;
        while remaining > 0 {
            let take = (remaining as usize).min(chunk.len()) as u64;
            session
                .read_blob_bytes(&mut chunk[..take as usize])
                .map_err(|error| failed(format!("git cat-file blob {object} failed: {error}")))?;
            // The budget is enforced on every git stream read above and by
            // `finish` below. One residual limitation, unchanged from the
            // per-blob path: a single stalled OS-level `write_all` is
            // outside the deadline's reach (std file I/O has no timed
            // wait); the next stream read fails closed once the budget is
            // spent.
            file.write_all(&chunk[..take as usize])
                .map_err(|error| failed(format!("materialization write failed: {error}")))?;
            remaining -= take;
        }
        session
            .end_blob()
            .map_err(|error| failed(format!("git cat-file blob {object} failed: {error}")))?;
    }
    session
        .finish()
        .map_err(|error| failed(format!("git cat-file --batch failed: {error}")))?;
    Ok((target.clone(), cleanup))
}

/// Join a tree entry path under the target, rejecting traversal.
fn safe_join(target: &Path, name: &str) -> Result<PathBuf, SubjectError> {
    let relative = Path::new(name);
    if relative.is_absolute() || name.contains("..") || name.contains('\\') || name.starts_with('/')
    {
        return Err(failed(format!(
            "candidate tree entry `{name}` escapes the materialization root"
        )));
    }
    Ok(target.join(relative))
}

/// Resolve and execute one subject: validate identities, derive the
/// diff, and materialize the candidate root.
pub(crate) fn resolve(
    subject: &GitCandidateSubject,
    git_timeout: Option<Duration>,
) -> Result<ResolvedGitCandidate, SubjectError> {
    // The caller's timeout wins; the internal default only covers
    // library callers that pass None (#3294 review: the candidate path
    // previously dropped the user's git_timeout).
    let deadline = git_timeout.or(GIT_DEADLINE);
    // Git owns the "is this a repository" decision; a hand-rolled
    // `.git`/`HEAD` check both misses GIT_DIR setups and accepts
    // lookalike directories (#3294 review).
    if git(
        &subject.repository_root,
        &["rev-parse", "--absolute-git-dir"],
        deadline,
    )
    .is_err()
    {
        return Err(failed(format!(
            "repository root `{}` does not own a Git object database",
            subject.repository_root.display()
        )));
    }
    let base_tree = resolve_base_tree(subject, deadline)?;
    let candidate_tree = resolve_candidate_tree(subject, deadline)?;
    if base_tree == candidate_tree {
        return Err(failed(
            "base tree and candidate tree are identical: no diff to analyze".to_string(),
        ));
    }
    let diff = derive_diff(
        &subject.repository_root,
        &base_tree,
        &candidate_tree,
        deadline,
    )?;
    let (root, cleanup) = materialize(&subject.repository_root, &candidate_tree, deadline)?;
    Ok(ResolvedGitCandidate {
        base_tree,
        candidate_tree,
        diff,
        root,
        _cleanup: cleanup,
    })
}

/// The candidate tree's `ripr.toml` bytes, when the tree carries one
/// (#3279 R4: a worktree ripr.toml must not configure a subject run).
/// Read from the tree object alone; the worktree file is never opened.
pub(crate) fn candidate_config_bytes(
    subject: &GitCandidateSubject,
    deadline: Option<Duration>,
) -> Result<Option<String>, SubjectError> {
    let treeish = subject.candidate_tree.as_str();
    let output = crate::git::run_git_output_with_deadline(
        &subject.repository_root,
        &["show", &format!("{treeish}:ripr.toml")],
        deadline,
    )
    .map_err(|error| match error {
        crate::core_error::CoreError::GitInvocationTimeout {
            operation,
            timeout_ms,
            spawned,
        } => SubjectError::ExecutionTimedOut {
            operation,
            timeout_ms,
            spawned,
        },
        other => SubjectError::ExecutionFailed {
            detail: format!("reading candidate ripr.toml failed: {other}"),
        },
    })?;
    if !output.status.success() {
        // A tree without a ripr.toml uses the default config.
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).to_string()))
}

const MAX_CANDIDATE_TREE_LISTING_BYTES: usize = 16 * 1024 * 1024;
const MAX_CANDIDATE_MANIFESTS: usize = 4096;

/// `Cargo.toml` blobs from the candidate tree, keyed by repository-relative
/// package directory (`""` for the root manifest). The worktree is never opened.
pub(crate) fn candidate_cargo_toml_manifests(
    subject: &GitCandidateSubject,
    deadline: Option<Duration>,
) -> Result<Vec<(String, String)>, SubjectError> {
    let treeish = subject.candidate_tree.as_str();
    let listing = crate::git::run_git_output_with_optional_deadline_and_limit(
        &subject.repository_root,
        // `-z` keeps non-ASCII paths unquoted; without it git C-quotes them.
        &["ls-tree", "-r", "-z", "--name-only", treeish],
        deadline,
        MAX_CANDIDATE_TREE_LISTING_BYTES,
    )
    .map_err(|error| map_candidate_git_error(error, "listing candidate Cargo.toml paths"))?;
    if !listing.status.success() {
        return Err(SubjectError::ExecutionFailed {
            detail: format!(
                "listing candidate tree {treeish} failed: {}",
                String::from_utf8_lossy(&listing.stderr)
            ),
        });
    }
    let paths: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .split('\0')
        .map(str::trim)
        .filter(|line| *line == "Cargo.toml" || line.ends_with("/Cargo.toml"))
        .take(MAX_CANDIDATE_MANIFESTS)
        .map(|line| line.replace('\\', "/"))
        .collect();
    let mut manifests = Vec::with_capacity(paths.len());
    let manifest_limit = crate::bounded_input::MAX_METADATA_TOML_BYTES as usize;
    for path in paths {
        let spec = format!("{treeish}:{path}");
        let output = crate::git::run_git_output_with_optional_deadline_and_limit(
            &subject.repository_root,
            &["show", &spec],
            deadline,
            manifest_limit,
        )
        .map_err(|error| map_candidate_git_error(error, "reading candidate Cargo.toml"))?;
        if !output.status.success() {
            continue;
        }
        let dir = path
            .strip_suffix("/Cargo.toml")
            .or_else(|| (path == "Cargo.toml").then_some(""))
            .unwrap_or("")
            .to_string();
        manifests.push((dir, String::from_utf8_lossy(&output.stdout).into_owned()));
    }
    Ok(manifests)
}

fn map_candidate_git_error(error: crate::core_error::CoreError, what: &str) -> SubjectError {
    match error {
        crate::core_error::CoreError::GitInvocationTimeout {
            operation,
            timeout_ms,
            spawned,
        } => SubjectError::ExecutionTimedOut {
            operation,
            timeout_ms,
            spawned,
        },
        other => SubjectError::ExecutionFailed {
            detail: format!("{what} failed: {other}"),
        },
    }
}

#[cfg(test)]
mod tests;
