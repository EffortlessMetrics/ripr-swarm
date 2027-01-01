//! Capped file reads for the TypeScript preview adapter.
//!
//! Mirrors the repo-standard bounded-read pattern from `edit_cage.rs`
//! (`symlink_metadata` check → regular-file open → `take(limit + 1)` → reject
//! on excess) so a pathological workspace file can never be slurped fully into
//! memory. Two bounds apply per analysis run:
//!
//! - a per-file cap ([`DEFAULT_TS_MAX_FILE_READ_BYTES`], env
//!   `RIPR_TS_MAX_FILE_READ_BYTES`), and
//! - an aggregate per-run byte budget ([`DEFAULT_TS_MAX_WORKSPACE_READ_BYTES`],
//!   env `RIPR_TS_MAX_WORKSPACE_READ_BYTES`).
//!
//! Files that exceed either bound are surfaced as named limitations by the
//! adapter — never silently skipped — with the per-run disclosure sampled
//! (#5022, `read_limit_disclosure.rs`). Plain IO failures (unreadable
//! files) keep the pre-existing silent-continue behaviour; lane
//! `ts-d-silent-gaps` owns disclosure for those, and this lane deliberately
//! leaves that channel alone.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

use super::super::read_order::nearest_to_change_first;
use super::plain_blanks::with_plain_blanks;

pub(super) const MAX_WITNESS_SOURCE_BYTES: u64 = 65_536;

/// Read from the analyzed snapshot, under the adapter's bounded-read policy.
pub(super) fn read_small_source(root: &Path, path: &Path) -> Option<String> {
    if path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return None;
    }
    crate::analysis::input_boundary::observe_module_read(root, &root.join(path), false);
    if let Some(judged) = super::leading_comments::judged_text(&root.join(path)) {
        return (judged.len() as u64 <= MAX_WITNESS_SOURCE_BYTES).then_some(judged);
    }
    let mut read = read_workspace_sources_capped(
        root,
        &[path.to_path_buf()],
        MAX_WITNESS_SOURCE_BYTES,
        MAX_WITNESS_SOURCE_BYTES,
    );
    read.sources.remove(path)
}

/// Env override for [`DEFAULT_TS_MAX_FILE_READ_BYTES`].
pub(crate) const TS_MAX_FILE_READ_BYTES_ENV: &str = "RIPR_TS_MAX_FILE_READ_BYTES";
/// Per-file read cap, mirroring `edit_cage.rs::MAX_CAPTURE_FILE_BYTES`.
pub(crate) const DEFAULT_TS_MAX_FILE_READ_BYTES: u64 = 16 * 1024 * 1024;
/// Env override for [`DEFAULT_TS_MAX_WORKSPACE_READ_BYTES`].
pub(crate) const TS_MAX_WORKSPACE_READ_BYTES_ENV: &str = "RIPR_TS_MAX_WORKSPACE_READ_BYTES";
/// Aggregate per-run byte budget across every workspace source read.
pub(crate) const DEFAULT_TS_MAX_WORKSPACE_READ_BYTES: u64 = 64 * 1024 * 1024;

/// Why a capped read did not produce source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CappedReadError {
    /// Metadata/open/decode failure. Lane `ts-d-silent-gaps` owns disclosure
    /// for unreadable files; this lane keeps the silent-continue there.
    Io(String),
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

impl CappedReadError {
    /// Distinguishable, human-readable reason for limitation disclosure.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Io(err) => format!("read error: {err}"),
            Self::OverFileLimit { limit } => format!(
                "file_read_capped: file exceeds the {limit}-byte capped read limit ({TS_MAX_FILE_READ_BYTES_ENV})"
            ),
            Self::OverWorkspaceBudget { remaining } => format!(
                "workspace_read_budget_exhausted: per-run read budget exhausted with only {remaining} bytes remaining ({TS_MAX_WORKSPACE_READ_BYTES_ENV})"
            ),
        }
    }

    /// Whether this error is a size bound (surfaced as a named limitation)
    /// rather than a plain IO failure (left to the read-error lane).
    pub(crate) fn is_size_limit(&self) -> bool {
        matches!(
            self,
            Self::OverFileLimit { .. } | Self::OverWorkspaceBudget { .. }
        )
    }
}

/// Parse a positive byte limit from an env override, failing closed to the
/// error string on invalid input (mirrors `rust/mod.rs::positive_limit_from_env`).
pub(crate) fn ts_byte_limit_from_env(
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
pub(crate) fn ts_file_read_limit() -> u64 {
    ts_byte_limit_from_env(
        TS_MAX_FILE_READ_BYTES_ENV,
        DEFAULT_TS_MAX_FILE_READ_BYTES,
        std::env::var(TS_MAX_FILE_READ_BYTES_ENV),
    )
    .unwrap_or(DEFAULT_TS_MAX_FILE_READ_BYTES)
}

/// Aggregate per-run byte budget resolved from the environment.
pub(crate) fn ts_workspace_read_budget() -> u64 {
    ts_byte_limit_from_env(
        TS_MAX_WORKSPACE_READ_BYTES_ENV,
        DEFAULT_TS_MAX_WORKSPACE_READ_BYTES,
        std::env::var(TS_MAX_WORKSPACE_READ_BYTES_ENV),
    )
    .unwrap_or(DEFAULT_TS_MAX_WORKSPACE_READ_BYTES)
}

/// Result of reading every discovered workspace source under the caps.
pub(crate) struct CappedWorkspaceSources {
    /// Files read successfully, keyed by workspace-relative path. Also serves
    /// as the Phase-1 source cache: every consumer (parse check, owner/test
    /// extraction, re-export index) reads from here instead of re-reading.
    pub(crate) sources: HashMap<std::path::PathBuf, String>,
    /// Named read-limit entries: one per file refused by either the per-file
    /// cap or the remaining workspace budget, before bounded sampling.
    pub(crate) limits: Vec<(std::path::PathBuf, CappedReadError)>,
    /// Plain IO failures (missing file, permission, non-regular file,
    /// decode error), one per failed file. These are NOT read-limit
    /// entries: disclosure is owned by the read-failure lane, which counts
    /// them as skipped files and names unreadable changed paths.
    pub(crate) io_failures: Vec<(std::path::PathBuf, String)>,
    /// Digests of the raw bytes behind `sources`, before BOM and CRLF
    /// folding, so a later read can tell whether a file changed (#20432).
    pub(crate) consumed: crate::analysis::consumed_source::ConsumedRustSources,
}

/// Read every `files` entry under `root` with a per-file cap and an aggregate
/// byte budget.
///
/// - Files over the per-file cap each produce an `OverFileLimit` entry.
/// - Every file that does not fit the remaining aggregate budget produces
///   an `OverWorkspaceBudget` entry, so the sampled disclosure retains the
///   true refused count. Later files that fit can still be read.
/// - The adapter's disclosure of these entries is sampled per run (#5022,
///   `read_limit_disclosure.rs`): a stable-sorted sample of refused paths
///   plus one summary entry carrying the true refused count, so a capped
///   monorepo (up to 20,000 workspace files) cannot emit one limitation
///   object per refused file.
/// - Plain IO failures are returned in `io_failures` for the read-failure
///   disclosure lane; they never produce a read-limit entry.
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
        let outcome = match crate::analysis::committed_source::lookup(root, relative) {
            crate::analysis::committed_source::CommittedSourceRead::Worktree => {
                read_source_capped_observed(
                    &root.join(relative),
                    file_limit,
                    Some(&mut remaining),
                    &mut |bytes| consumed_sources.record_preview(relative, bytes),
                )
            }
            // A committed-history diff reads HEAD content for a dirty tracked
            // file under the same caps; a path absent at HEAD is not source.
            crate::analysis::committed_source::CommittedSourceRead::Committed(bytes) => {
                consumed_sources.record_preview(relative, &bytes);
                committed_source_capped(&root.join(relative), bytes, file_limit, remaining)
            }
            crate::analysis::committed_source::CommittedSourceRead::AbsentAtHead => continue,
        };
        if let Ok(source) = &outcome {
            consumed = consumed.saturating_add(source.len() as u64);
        }
        match outcome {
            Ok(source) => {
                sources.insert(relative.clone(), with_plain_blanks(normalize_crlf(source)));
            }
            Err(err) => match err {
                CappedReadError::OverFileLimit { .. } => {
                    limits.push((relative.clone(), err));
                }
                CappedReadError::OverWorkspaceBudget { .. } => {
                    limits.push((relative.clone(), err));
                }
                CappedReadError::Io(message) => {
                    io_failures.push((relative.clone(), message));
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

/// Fold CRLF line endings to LF so every line-oriented reader sees one
/// spelling of a line break. JavaScript and TypeScript treat both as the same
/// line terminator, and line numbers and in-line columns are unchanged. Many
/// downgrade witnesses refuse text that contains `\r`; without this a CRLF
/// checkout lost those witnesses and kept a stronger verdict than the same
/// LF file got (a skipped `typeof` guard read `exposed` instead of
/// `reachable_unrevealed`). Python reads through the same shared fold (#14230).
pub(crate) fn normalize_crlf(text: String) -> String {
    crate::analysis::source_text::lf_string(text)
}

/// Whether a config path should be read for the current input authority.
/// Under a committed-source overlay, a file deleted on disk but present at
/// `HEAD` still counts as present; an untracked worktree-only file does not.
pub(crate) fn config_regular_file_present(workspace_root: &Path, path: &Path) -> bool {
    match crate::analysis::committed_source::head_regular_file_present(workspace_root, path) {
        Some(present) => present,
        None => std::fs::symlink_metadata(path)
            .map(|metadata| metadata.file_type().is_file())
            .unwrap_or(false),
    }
}

/// Read a single config-style file (`tsconfig.json`, `package.json`,
/// `jest.config.*`) under the per-file cap, without touching the workspace
/// aggregate budget. Under a committed-source overlay, presence and bytes come
/// from the committed input authority; a path absent at `HEAD` fails closed
/// instead of falling back to the working tree.
pub(crate) fn read_config_capped(
    workspace_root: &Path,
    path: &Path,
) -> Result<String, CappedReadError> {
    let relative = path.strip_prefix(workspace_root).map_err(|prefix_err| {
        CappedReadError::Io(format!(
            "config path escapes workspace root {}: {prefix_err}",
            path.display()
        ))
    })?;
    if crate::analysis::committed_source::unsupported_head_object(workspace_root, relative) {
        return Err(CappedReadError::Io(format!(
            "unsupported committed config object: {}",
            path.display()
        )));
    }
    crate::analysis::input_boundary::observe_module_read(workspace_root, path, false);
    let file_limit = ts_file_read_limit();
    match crate::analysis::committed_source::lookup(workspace_root, relative) {
        crate::analysis::committed_source::CommittedSourceRead::Worktree => {
            read_source_capped(path, file_limit, None).map(normalize_crlf)
        }
        crate::analysis::committed_source::CommittedSourceRead::Committed(bytes) => {
            committed_source_capped(path, bytes, file_limit, file_limit).map(normalize_crlf)
        }
        crate::analysis::committed_source::CommittedSourceRead::AbsentAtHead => {
            Err(CappedReadError::Io(format!(
                "config absent at committed input: {}",
                path.display()
            )))
        }
    }
}

/// Apply the per-file cap, the remaining aggregate budget, and UTF-8
/// decoding to committed bytes, exactly as a working-tree read would.
fn committed_source_capped(
    path: &Path,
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
    String::from_utf8(bytes)
        .map(without_utf8_bom)
        .map_err(|err| CappedReadError::Io(format!("decode {}: {err}", path.display())))
}

/// Drop a leading UTF-8 byte-order mark. It is encoding metadata, not source:
/// the diff parser already drops it from line-1 changed text, so keeping it in
/// the read text put `\u{feff}` before the first token and demoted or
/// mis-credited findings (#18315). Every TypeScript path that reads file text
/// decodes through this (or [`decode_source_bytes`]) so the BOM goes once.
pub(crate) fn without_utf8_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

/// UTF-8 decode of committed or working-tree bytes with the BOM dropped and an
/// ASCII space for each other blank between tokens (#22792).
pub(crate) fn decode_source_bytes(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes)
        .ok()
        .map(without_utf8_bom)
        .map(with_plain_blanks)
}

/// The text of a workspace file at the analysed snapshot, with the BOM dropped
/// and, for a changed file, as the analysis judges it (#22886).
pub(crate) fn read_source_text(path: &Path) -> Option<String> {
    if let Some(judged) = super::leading_comments::judged_text(path) {
        return Some(judged);
    }
    crate::analysis::committed_source::read_text_at(path)
        .ok()
        .map(without_utf8_bom)
        .map(with_plain_blanks)
}

/// [`read_source_text`] of `file` under `root`, for a source inside the
/// repository: anything but a regular file of bounded size is refused.
pub(crate) fn read_judged_source(root: &Path, file: &Path) -> Option<String> {
    super::leading_comments::judged_text(&root.join(file)).or_else(|| {
        crate::analysis::committed_source::read_source_bytes(root, file)
            .ok()
            .flatten()
            .and_then(decode_source_bytes)
    })
}

/// The file on disk, within the size limit. Never the committed copy: for files
/// a build wrote, which no commit holds.
pub(super) fn read_on_disk_capped(path: &Path) -> Result<String, CappedReadError> {
    read_source_capped(path, ts_file_read_limit(), None)
}

/// Bounded read mirroring `edit_cage.rs`: metadata check → regular-file open
/// → `take(limit + 1)` → reject on excess.
fn read_source_capped(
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
        .map_err(|err| CappedReadError::Io(format!("inspect {}: {err}", path.display())))?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() || !file_type.is_file() {
        return Err(CappedReadError::Io(format!(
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
    file.take(file_limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| CappedReadError::Io(format!("read {}: {err}", path.display())))?;
    if bytes.len() as u64 > file_limit {
        return Err(CappedReadError::OverFileLimit { limit: file_limit });
    }
    observe(&bytes);
    let text = String::from_utf8(bytes)
        .map(without_utf8_bom)
        .map_err(|err| CappedReadError::Io(format!("decode {}: {err}", path.display())))?;
    if let Some(remaining) = budget {
        *remaining = remaining.saturating_sub(text.len() as u64);
    }
    Ok(text)
}

/// Open `path` for reading without following symlinks and without blocking on
/// FIFO or device replacement. Mirrors the edit_cage capture-open flags so a
/// concurrent path swap cannot stall the bounded read between the metadata
/// check above and the open; the opened handle is then validated as a regular
/// file before any bytes are read.
pub(super) fn open_source_read_no_follow(path: &Path) -> Result<std::fs::File, CappedReadError> {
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
        return Err(CappedReadError::Io(format!(
            "safe no-follow open unsupported on this target: {}",
            path.display()
        )));
    }
    let file = options
        .open(path)
        .map_err(|err| CappedReadError::Io(format!("open {}: {err}", path.display())))?;
    // `File::metadata` describes the opened handle itself (fstat on the fd),
    // so a reparse point or swapped non-regular file is rejected here even
    // when the pre-open path check raced.
    let opened = file
        .metadata()
        .map_err(|err| CappedReadError::Io(format!("inspect opened {}: {err}", path.display())))?;
    if !opened.file_type().is_file() {
        return Err(CappedReadError::Io(format!(
            "not a regular file after open: {}",
            path.display()
        )));
    }
    Ok(file)
}

#[cfg(test)]
mod tests;
