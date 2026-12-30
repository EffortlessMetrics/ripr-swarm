//! Capped diff-mode workspace walk for the Python preview adapter.
//!
//! Mirrors the bounded-read pattern from `typescript/bounded_read.rs` (itself
//! the repo-standard `edit_cage.rs` contract: `symlink_metadata` check →
//! regular-file open → `take(limit + 1)` → reject on excess) so a
//! pathological workspace can never be slurped fully into memory. Three
//! bounds apply per diff-mode analysis run:
//!
//! - a cap on the number of discovered `.py` files
//!   ([`DEFAULT_PYTHON_MAX_WORKSPACE_FILES`], env
//!   `RIPR_PYTHON_MAX_WORKSPACE_FILES`), defaulting to 4000 so a Django-sized
//!   workspace (2,937 `.py` files) is analyzed completely in diff mode
//!   (#10441). Diff mode reads the workspace only to resolve the changed
//!   lines, unlike the repo-mode working set (`RIPR_MAX_REPO_INDEX_FILES`,
//!   800, `repo/discovery.rs`) that analyzes every file;
//! - a per-file read cap ([`DEFAULT_PYTHON_MAX_FILE_READ_BYTES`], env
//!   `RIPR_PYTHON_MAX_FILE_READ_BYTES`), mirroring the TypeScript 16 MiB knob;
//! - an aggregate per-run byte budget
//!   ([`DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES`], env
//!   `RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES`), mirroring the TypeScript 64 MiB
//!   knob.
//!
//! Files refused by any bound are surfaced by the adapter as named typed
//! limitations — never silently skipped — with the per-run disclosure
//! sampled (#5022, `read_limit_disclosure.rs`). Changed files that cannot
//! be read receive path-specific limitations. Unchanged files with a declared
//! encoding are sampled by path and the remaining failures are counted by cause.

mod disclosure;
mod encoding;

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

use super::super::read_order::nearest_to_change_first;

/// Env override for [`DEFAULT_PYTHON_MAX_WORKSPACE_FILES`].
pub(crate) const PYTHON_MAX_WORKSPACE_FILES_ENV: &str = "RIPR_PYTHON_MAX_WORKSPACE_FILES";
/// Default cap on discovered `.py` files for one diff-mode walk.
///
/// Measured on 4 cores (#10441): Django at 6de4b35a (2,937 files, 18.6 MiB)
/// completes in about 5.5 s at 290 MiB peak RSS, where 800 left it partial.
/// Cost grows faster than the file count past that point (a 5,855-file
/// synthetic workspace took 13.7 s at 500 MiB), so larger workspaces keep the
/// named `diff_scope_oversized` limitation and raise the bound explicitly.
pub(crate) const DEFAULT_PYTHON_MAX_WORKSPACE_FILES: usize = 4000;
/// Env override for [`DEFAULT_PYTHON_MAX_FILE_READ_BYTES`].
pub(crate) const PYTHON_MAX_FILE_READ_BYTES_ENV: &str = "RIPR_PYTHON_MAX_FILE_READ_BYTES";
/// Per-file read cap, mirroring `typescript/bounded_read.rs`
/// (`DEFAULT_TS_MAX_FILE_READ_BYTES`) and `edit_cage.rs`.
pub(crate) const DEFAULT_PYTHON_MAX_FILE_READ_BYTES: u64 = 16 * 1024 * 1024;
/// Env override for [`DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES`].
pub(crate) const PYTHON_MAX_WORKSPACE_READ_BYTES_ENV: &str = "RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES";
/// Aggregate per-run byte budget across every workspace source read,
/// mirroring `typescript/bounded_read.rs`.
pub(crate) const DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES: u64 = 64 * 1024 * 1024;

/// Resolved diff-mode walk bounds. `analyze_diff` fills this from the
/// environment; tests and inner entry points inject it explicitly because
/// edition 2024 makes `std::env::set_var` unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonDiffWalkLimits {
    /// Maximum number of discovered `.py` files analyzed per run.
    pub(in crate::analysis::language::python) max_workspace_files: usize,
    /// Per-file read cap in bytes.
    pub(in crate::analysis::language::python) max_file_read_bytes: u64,
    /// Aggregate per-run byte budget in bytes.
    pub(in crate::analysis::language::python) max_workspace_read_bytes: u64,
}

impl PythonDiffWalkLimits {
    /// Resolve every bound from the environment, failing closed to each
    /// default so a malformed operator override cannot abort analysis
    /// (mirrors `ts_file_read_limit` / `ts_workspace_read_budget`).
    pub(in crate::analysis::language::python) fn from_env() -> Self {
        Self {
            max_workspace_files: python_workspace_file_limit(),
            max_file_read_bytes: python_file_read_limit(),
            max_workspace_read_bytes: python_workspace_read_budget(),
        }
    }
}

/// Why a capped read did not produce source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CappedReadError {
    /// A metadata, open or source decoding error, distinct from a size limit.
    Read(SourceReadFailure),
    /// The file's size exceeds the per-file cap.
    OverFileLimit {
        /// The per-file cap that was exceeded, in bytes.
        limit: u64,
    },
    /// The per-run aggregate byte budget is (or would be) exhausted.
    OverWorkspaceBudget {
        /// Bytes remaining in the aggregate budget when the file was rejected.
        remaining: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SourceReadFailure {
    Io(String),
    Encoding {
        declared: Option<String>,
        detail: String,
    },
}

impl SourceReadFailure {
    fn detail(&self) -> String {
        match self {
            Self::Io(err) => err.clone(),
            Self::Encoding {
                declared: Some(name),
                detail,
            } => format!(
                "Python source declares encoding '{name}'. ripr reads UTF-8 Python source and excluded this file ({detail})."
            ),
            Self::Encoding {
                declared: None,
                detail,
            } => format!("decode failed: {detail}"),
        }
    }
}

impl CappedReadError {
    fn io(detail: String) -> Self {
        Self::Read(SourceReadFailure::Io(detail))
    }

    /// Distinguishable, human-readable reason for limitation disclosure.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Read(error) => format!("read error: {}", error.detail()),
            Self::OverFileLimit { limit } => format!(
                "file_read_capped: file exceeds the {limit}-byte capped read limit ({PYTHON_MAX_FILE_READ_BYTES_ENV})"
            ),
            Self::OverWorkspaceBudget { remaining } => format!(
                "workspace_read_budget_exhausted: per-run read budget exhausted with only {remaining} bytes remaining ({PYTHON_MAX_WORKSPACE_READ_BYTES_ENV})"
            ),
        }
    }
}

/// Parse a positive byte limit from an env override, failing closed to the
/// error string on invalid input (mirrors `ts_byte_limit_from_env`).
pub(crate) fn python_byte_limit_from_env(
    env_name: &str,
    default: u64,
    value: Result<String, std::env::VarError>,
) -> Result<u64, String> {
    match value {
        Ok(raw) => {
            let parsed = raw
                .trim()
                .parse::<u64>()
                .map_err(|err| format!("{env_name} must be a positive integer: {err}; set it to a whole number above zero, or unset it to use the default"))?;
            if parsed == 0 {
                return Err(format!(
                    "{env_name} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{env_name} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
        )),
    }
}

/// Per-file cap resolved from the environment, failing closed to the default
/// so a malformed operator override cannot abort analysis.
pub(crate) fn python_file_read_limit() -> u64 {
    python_byte_limit_from_env(
        PYTHON_MAX_FILE_READ_BYTES_ENV,
        DEFAULT_PYTHON_MAX_FILE_READ_BYTES,
        std::env::var(PYTHON_MAX_FILE_READ_BYTES_ENV),
    )
    .unwrap_or(DEFAULT_PYTHON_MAX_FILE_READ_BYTES)
}

/// Aggregate per-run byte budget resolved from the environment.
pub(crate) fn python_workspace_read_budget() -> u64 {
    python_byte_limit_from_env(
        PYTHON_MAX_WORKSPACE_READ_BYTES_ENV,
        DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES,
        std::env::var(PYTHON_MAX_WORKSPACE_READ_BYTES_ENV),
    )
    .unwrap_or(DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES)
}

/// Parse a positive workspace file-count limit, failing closed to the error
/// string on invalid input (mirrors `ts_workspace_file_limit_from_env`).
pub(crate) fn python_workspace_file_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    match value {
        Ok(raw) => {
            let parsed = raw.trim().parse::<usize>().map_err(|err| {
                format!("{PYTHON_MAX_WORKSPACE_FILES_ENV} must be a positive integer: {err}; set it to a whole number above zero, or unset it to use the default")
            })?;
            if parsed == 0 {
                return Err(format!(
                    "{PYTHON_MAX_WORKSPACE_FILES_ENV} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_PYTHON_MAX_WORKSPACE_FILES),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{PYTHON_MAX_WORKSPACE_FILES_ENV} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
        )),
    }
}

/// Resolved discovered-file cap, failing closed to the default so a
/// malformed operator override cannot abort analysis.
pub(crate) fn python_workspace_file_limit() -> usize {
    python_workspace_file_limit_from_env(std::env::var(PYTHON_MAX_WORKSPACE_FILES_ENV))
        .unwrap_or(DEFAULT_PYTHON_MAX_WORKSPACE_FILES)
}

/// Streaming selection of discovered workspace files under the walk cap.
///
/// Files for which `is_changed` holds are always retained, even past the cap:
/// they are the subject of the diff, so the cap may only cut context around
/// them (#10461). The rest of the cap is filled with the earliest in path order
/// context paths. Paths are pushed as the walk finds them, in any order, and
/// only the changed paths plus at most `max_files` context paths are held at
/// once (#10594), so discovery memory follows the cap rather than the
/// workspace size. The retained set depends only on the discovered paths and
/// the diff, never on directory iteration order.
pub(crate) struct WorkspaceFileSelection<F> {
    max_files: usize,
    is_changed: F,
    changed: Vec<std::path::PathBuf>,
    /// Max-heap of the earliest context paths seen so far, never longer than
    /// `max_files`.
    context: std::collections::BinaryHeap<std::path::PathBuf>,
    discovered: usize,
    #[cfg(test)]
    peak_context: usize,
}

impl<F: Fn(&Path) -> bool> WorkspaceFileSelection<F> {
    pub(crate) fn new(max_files: usize, is_changed: F) -> Self {
        Self {
            max_files,
            is_changed,
            changed: Vec::new(),
            context: std::collections::BinaryHeap::new(),
            discovered: 0,
            #[cfg(test)]
            peak_context: 0,
        }
    }

    /// Admit one discovered path.
    pub(crate) fn push(&mut self, file: std::path::PathBuf) {
        self.discovered += 1;
        if (self.is_changed)(&file) {
            self.changed.push(file);
            return;
        }
        if self.context.len() < self.max_files {
            self.context.push(file);
        } else if self.context.peek().is_some_and(|latest| file < *latest) {
            self.context.pop();
            self.context.push(file);
        }
        #[cfg(test)]
        {
            self.peak_context = self.peak_context.max(self.context.len());
        }
    }

    /// The retained files in sorted order and the number of refused files.
    pub(crate) fn finish(self) -> (Vec<std::path::PathBuf>, usize) {
        let mut context = self.context.into_sorted_vec();
        context.truncate(self.max_files.saturating_sub(self.changed.len()));
        let mut kept = self.changed;
        kept.extend(context);
        kept.sort();
        let refused = self.discovered - kept.len();
        (kept, refused)
    }
}

/// Result of reading every retained workspace source under the caps.
pub(crate) struct CappedWorkspaceSources {
    /// Files read successfully, keyed by workspace-relative path. Serves as
    /// the diff-mode source cache: every consumer reads from here instead of
    /// re-reading the file.
    pub(crate) sources: HashMap<std::path::PathBuf, String>,
    /// Named read-limit entries: one per over-limit file, plus at most one
    /// workspace-budget entry (the first file that tripped it).
    pub(crate) limits: Vec<(std::path::PathBuf, CappedReadError)>,
    /// Plain IO failures (missing file, permission, non-regular file,
    /// decode error), one per skipped file, with the cause for its recovery.
    pub(crate) io_failures: Vec<(std::path::PathBuf, SourceReadFailure)>,
    /// Digests of the raw bytes behind `sources`, before BOM and CRLF
    /// folding, so a later read can tell whether a file changed (#20432).
    pub(crate) consumed: crate::analysis::consumed_source::ConsumedRustSources,
}

/// Read every `files` entry under `root` with a per-file cap and an aggregate
/// byte budget.
///
/// - Files over the per-file cap each produce an `OverFileLimit` entry.
/// - Every file that does not fit the remaining aggregate budget produces
///   its own `OverWorkspaceBudget` entry, so the adapter's disclosure can
///   name each refused path instead of disclosing only the first. The
///   disclosure itself is sampled per run (#5022,
///   `read_limit_disclosure.rs`): a stable-sorted sample of refused paths
///   plus one summary entry carrying the true refused count, so a capped
///   monorepo cannot emit one limitation object per refused file.
/// - Plain IO failures are returned in `io_failures` for the adapter's
///   read-failure disclosure lane; they never produce a read-limit entry.
pub(crate) fn read_workspace_sources_capped(
    root: &Path,
    files: &[std::path::PathBuf],
    file_limit: u64,
    workspace_budget: u64,
) -> CappedWorkspaceSources {
    let mut sources = HashMap::new();
    let mut limits = Vec::new();
    let mut io_failures = Vec::new();
    let mut consumed_sources = crate::analysis::consumed_source::ConsumedRustSources::default();
    let mut consumed = 0u64;
    for relative in files {
        let mut remaining = workspace_budget.saturating_sub(consumed);
        // The budget bounds bytes read, so a success debits the raw length,
        // including a BOM that the returned source no longer carries (#18311
        // review).
        let (outcome, read) = match crate::analysis::committed_source::lookup(root, relative) {
            crate::analysis::committed_source::CommittedSourceRead::Worktree => {
                let before = remaining;
                let outcome = read_source_capped_observed(
                    &root.join(relative),
                    file_limit,
                    Some(&mut remaining),
                    &mut |bytes| consumed_sources.record_preview(relative, bytes),
                );
                (outcome, before.saturating_sub(remaining))
            }
            // A committed-history diff reads HEAD content for a dirty tracked
            // file under the same caps; a path absent at HEAD is not source.
            crate::analysis::committed_source::CommittedSourceRead::Committed(bytes) => {
                let read = bytes.len() as u64;
                consumed_sources.record_preview(relative, &bytes);
                let outcome = committed_source_capped(bytes, file_limit, remaining);
                (outcome, read)
            }
            crate::analysis::committed_source::CommittedSourceRead::AbsentAtHead => continue,
        };
        if outcome.is_ok() {
            consumed = consumed.saturating_add(read);
        }
        match outcome {
            Ok(source) => {
                sources.insert(relative.clone(), source);
            }
            Err(err) => match err {
                CappedReadError::OverFileLimit { .. }
                | CappedReadError::OverWorkspaceBudget { .. } => {
                    limits.push((relative.clone(), err));
                }
                CappedReadError::Read(failure) => {
                    io_failures.push((relative.clone(), failure));
                }
            },
        }
    }
    CappedWorkspaceSources {
        sources,
        limits,
        io_failures,
        consumed: consumed_sources,
    }
}

/// Read a diff's workspace, spending a budget that cannot cover it on the files
/// nearest the change (#21307).
pub(crate) fn read_diff_sources_capped(
    root: &Path,
    files: &[std::path::PathBuf],
    changed: &[&Path],
    file_limit: u64,
    workspace_budget: u64,
) -> CappedWorkspaceSources {
    let read = read_workspace_sources_capped(root, files, file_limit, workspace_budget);
    let over_budget = read
        .limits
        .iter()
        .any(|(_, error)| matches!(error, CappedReadError::OverWorkspaceBudget { .. }));
    if !over_budget {
        return read;
    }
    // Release the first read before the second one fills the same budget.
    drop(read);
    let nearest_first = nearest_to_change_first(files, changed);
    read_workspace_sources_capped(root, &nearest_first, file_limit, workspace_budget)
}

/// Where a diff-reach scan (#10785) reads one discovered file from. The
/// committed-source overlay is thread-local, so it is resolved on the calling
/// thread before the scan fans out.
pub(crate) enum ScanSource {
    /// Read the working tree under the per-file cap.
    Worktree(std::path::PathBuf),
    /// Committed bytes of a dirty tracked file, or the decode/size failure.
    Committed(Result<String, CappedReadError>),
    /// A dirty path with no content at `HEAD`: not source.
    Absent,
}

/// Resolve the scan source of one workspace-relative file.
pub(crate) fn scan_source_for(root: &Path, relative: &Path, file_limit: u64) -> ScanSource {
    match crate::analysis::committed_source::lookup(root, relative) {
        crate::analysis::committed_source::CommittedSourceRead::Worktree => {
            ScanSource::Worktree(root.join(relative))
        }
        crate::analysis::committed_source::CommittedSourceRead::Committed(bytes) => {
            ScanSource::Committed(committed_source_capped(bytes, file_limit, u64::MAX))
        }
        crate::analysis::committed_source::CommittedSourceRead::AbsentAtHead => ScanSource::Absent,
    }
}

impl ScanSource {
    /// The text a scan sees: the per-file cap applies, the aggregate budget
    /// does not, because a scan keeps no source once it has looked.
    pub(crate) fn read(&self, file_limit: u64) -> Option<Result<String, CappedReadError>> {
        match self {
            Self::Worktree(path) => Some(read_source_capped(path, file_limit, None)),
            Self::Committed(read) => Some(read.clone()),
            Self::Absent => None,
        }
    }
}

/// Apply the per-file cap, the remaining aggregate budget, and UTF-8
/// decoding to committed bytes, exactly as a working-tree read would.
fn committed_source_capped(
    bytes: Vec<u8>,
    file_limit: u64,
    remaining: u64,
) -> Result<String, CappedReadError> {
    let len = bytes.len() as u64;
    if len > file_limit {
        return Err(CappedReadError::OverFileLimit { limit: file_limit });
    }
    if len > remaining {
        return Err(CappedReadError::OverWorkspaceBudget { remaining });
    }
    encoding::decode_source(bytes)
        .map(without_utf8_bom)
        .map(crate::analysis::source_text::lf_string)
}

/// Drop a leading UTF-8 byte-order mark. It is encoding metadata, not source:
/// CPython ignores it, and the diff parser already drops it from line-1
/// changed text, so keeping it here made line-1 statements unmatchable
/// (`\u{feff}LIMIT = 12` is not an assignment to text readers) and silently
/// lost or mis-credited their findings (#18305).
fn without_utf8_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

/// Bounded read mirroring `edit_cage.rs` and the TypeScript adapter:
/// metadata check → regular-file open → `take(limit + 1)` → reject on excess.
///
/// The read itself is clamped to the remaining aggregate budget (plus one
/// sentinel byte): the metadata length was checked above, but the file can
/// grow between that check and this read, and an unclamped read would cache
/// an over-budget source as a success.
pub(super) fn source_matches_capped(path: &Path, expected: &str) -> bool {
    // `expected` is the BOM-free LF reading; the file on disk may carry the
    // three BOM bytes (#18305) and one `\r` per line (#14230).
    let limit = expected.len() + '\u{feff}'.len_utf8() + expected.matches('\n').count();
    read_source_capped(path, limit as u64, None).is_ok_and(|actual| actual == expected)
}

pub(super) fn read_source_capped(
    path: &Path,
    file_limit: u64,
    budget: Option<&mut u64>,
) -> Result<String, CappedReadError> {
    read_source_capped_observed(path, file_limit, budget, &mut |_| {})
}

/// [`read_source_capped`] handing the raw bytes it read to `observe`.
fn read_source_capped_observed(
    path: &Path,
    file_limit: u64,
    budget: Option<&mut u64>,
    observe: &mut dyn FnMut(&[u8]),
) -> Result<String, CappedReadError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|err| CappedReadError::io(format!("inspect {}: {err}", path.display())))?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() || !file_type.is_file() {
        return Err(CappedReadError::io(format!(
            "not a regular file: {}",
            path.display()
        )));
    }
    if metadata.len() > file_limit {
        return Err(CappedReadError::OverFileLimit { limit: file_limit });
    }
    let over_budget = budget
        .as_ref()
        .is_some_and(|remaining| metadata.len() > **remaining);
    if over_budget {
        let remaining = budget.as_ref().map(|remaining| **remaining).unwrap_or(0);
        return Err(CappedReadError::OverWorkspaceBudget { remaining });
    }
    let file = open_source_read_no_follow(path)?;
    let mut bytes = Vec::new();
    let read_limit = budget
        .as_ref()
        .map_or(file_limit, |remaining| file_limit.min(**remaining));
    file.take(read_limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| CappedReadError::io(format!("read {}: {err}", path.display())))?;
    if bytes.len() as u64 > file_limit {
        return Err(CappedReadError::OverFileLimit { limit: file_limit });
    }
    let over_budget_read = budget
        .as_ref()
        .is_some_and(|remaining| bytes.len() as u64 > **remaining);
    if over_budget_read {
        let remaining = budget.as_ref().map(|remaining| **remaining).unwrap_or(0);
        return Err(CappedReadError::OverWorkspaceBudget { remaining });
    }
    // Debit the bytes actually read, before the BOM is dropped (#18311 review).
    let read = bytes.len() as u64;
    observe(&bytes);
    let text = encoding::decode_source(bytes).map(without_utf8_bom)?;
    if let Some(remaining) = budget {
        *remaining = remaining.saturating_sub(read);
    }
    // A CRLF checkout reads as its LF checkout and the LF diff (#14230).
    Ok(crate::analysis::source_text::lf_string(text))
}

/// Open `path` for reading without following symlinks and without blocking on
/// FIFO or device replacement. Mirrors the edit_cage capture-open flags so a
/// concurrent path swap cannot stall the bounded read between the metadata
/// check above and the open; the opened handle is then validated as a regular
/// file before any bytes are read.
fn open_source_read_no_follow(path: &Path) -> Result<std::fs::File, CappedReadError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // Linux O_NOFOLLOW | O_NONBLOCK. The nonblocking bit prevents FIFO or
        // device replacement from stalling the read before handle validation.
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
        // followed; the opened-handle metadata check below rejects it.
        options.custom_flags(0x0020_0000);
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
        return Err(CappedReadError::io(format!(
            "safe no-follow open unsupported on this target: {}",
            path.display()
        )));
    }
    let file = options
        .open(path)
        .map_err(|err| CappedReadError::io(format!("open {}: {err}", path.display())))?;
    // `File::metadata` describes the opened handle itself (fstat on the fd),
    // so a reparse point or swapped non-regular file is rejected here even
    // when the pre-open path check raced.
    let opened = file
        .metadata()
        .map_err(|err| CappedReadError::io(format!("inspect opened {}: {err}", path.display())))?;
    if !opened.file_type().is_file() {
        return Err(CappedReadError::io(format!(
            "not a regular file after open: {}",
            path.display()
        )));
    }
    Ok(file)
}

#[cfg(test)]
mod tests;
