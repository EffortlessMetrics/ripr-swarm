use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core_error::CoreError;
use crate::domain::LanguageId;

mod base_advice;
mod editor_next_step;
pub(crate) use editor_next_step::{
    editor_next_step_for_unresolved_base, editor_next_step_outside_git,
};
mod outside_git;
pub(crate) use outside_git::root_is_outside_git;
mod binary_rendering;
#[cfg(test)]
mod contract_tests;
mod section_heading;

/// A loaded diff together with the base ref that produced it (#3940).
///
/// `effective_base` is the explicit base when one was given, the resolved
/// default base when the loader chose one, and `None` when the text came
/// from a diff file or stdin (where `base` is ignored by contract).
///
/// A reported base is always one that resolved, because the field only exists
/// on a successful load: `resolve_effective_base` rejects an unresolvable
/// explicit `--base` before the diff runs, and a base that slipped past that
/// probe still fails in `run_git_diff`.
pub struct LoadedDiff {
    pub text: String,
    pub effective_base: Option<String>,
    /// The commit id the loader itself already resolved for
    /// `effective_base`, captured from its own base-verification probe
    /// (the explicit `--base` path peels `<ref>^{commit}` and has the id
    /// in hand; the identity-probe path carries the probed `base_sha` it
    /// derived the origin from, a single source of truth that cannot name
    /// a base other than the one the diff used). `None` when the loader
    /// resolved the base by name only (the default-base search verifies
    /// candidates without keeping the id) or when the load involves no
    /// base (`--diff`/stdin). The analyzed-revisions naming reuses this id
    /// instead of spawning the identical `rev-parse` again (#7716).
    pub resolved_base_commit: Option<String>,
    /// The merge-base commit the working-tree diff actually starts from —
    /// the value `worktree_diff_origin` computed to load this diff.
    /// `None` for every other load shape, which never computed one. Naming
    /// the analyzed revisions from this value names the exact origin the
    /// diff used, rather than re-deriving a merge base that could differ
    /// from it if `HEAD` moved mid-analysis (#7716).
    pub merge_base_origin: Option<String>,
    /// The commit id of `HEAD` the loader already resolved while loading
    /// this diff (identity-probe `head_sha`, or a successful `HEAD^{commit}`
    /// probe after a live-repository load). `None` when the load shape never
    /// established one (diff file/stdin input, an unborn-`HEAD` worktree
    /// bootstrap). The analyzed-revisions naming reuses this id instead of
    /// spawning the identical `rev-parse` again (#7716, #20783).
    pub resolved_head_commit: Option<String>,
}

/// Decode a supplied diff the same way the git-run path decodes its stdout
/// (`run_git_diff_with_unified`). A diff carries the raw bytes of every
/// changed file, so one Latin-1 or binary-ish text file in the change made
/// `--diff` refuse the whole diff that `ripr check` itself accepts.
///
/// Hunk payloads decode lossily. Path identity must not: the git route pins
/// `core.quotePath=true`, so non-UTF-8 path bytes arrive C-quoted, but a
/// supplied diff made with `quotePath=false` carries them raw, and a lossy
/// decode would merge distinct names onto one U+FFFD path (#3601). A
/// file-header line that is not UTF-8 therefore fails closed, naming the
/// regeneration command.
fn decode_diff_text(source: &str, bytes: Vec<u8>) -> Result<String, String> {
    if let Some(decoded) = decode_utf16_diff_text(source, &bytes) {
        return decoded;
    }
    let error = match String::from_utf8(bytes) {
        Ok(text) => return Ok(text),
        Err(error) => error,
    };
    let bytes = error.as_bytes();
    let lines = bytes.split(|byte| *byte == b'\n').collect::<Vec<_>>();
    let not_utf8 = |line: &[u8]| std::str::from_utf8(line).is_err();
    // A `---`/`+++` pair is a file header in a plain unified diff too.
    let raw_marker_pair = lines.windows(2).any(|pair| {
        matches!(pair, [old, new] if old.starts_with(b"--- ")
            && new.starts_with(b"+++ ")
            && (not_utf8(old) || not_utf8(new)))
    });
    let raw_header = lines.iter().any(|line| {
        not_utf8(line)
            && DIFF_PATH_HEADER_PREFIXES
                .iter()
                .any(|prefix| line.starts_with(prefix))
    });
    if raw_marker_pair || raw_header {
        return Err(format!(
            "failed to read {source}: a file header names a path that is not UTF-8 and \
             not C-quoted, so distinct paths cannot be told apart; regenerate the diff \
             with `git -c core.quotePath=true diff ...`"
        ));
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// Decode a diff that opens with a UTF-16 byte-order mark; `None` when it does
/// not. Windows PowerShell 5.1 writes `git diff > change.diff` as UTF-16LE with
/// a BOM, and read as UTF-8 that file holds no diff line at all, so the
/// redirect most Windows users type first was refused as "not a valid unified
/// diff" (#15907).
///
/// The BOM declares the encoding, so the decode is exact or it fails: an odd
/// byte count or an unpaired surrogate is refused rather than replaced, which
/// keeps the path-identity rule above (no lossy decode may merge two names).
fn decode_utf16_diff_text(source: &str, bytes: &[u8]) -> Option<Result<String, String>> {
    let (payload, little_endian) = match bytes {
        [0xFF, 0xFE, payload @ ..] => (payload, true),
        [0xFE, 0xFF, payload @ ..] => (payload, false),
        _ => return None,
    };
    if payload.is_empty() {
        // A mark with no text after it decodes to an empty diff, which the
        // run would report as "nothing was in scope (analysis complete)": a
        // misleading-clean result for a file that holds no diff at all
        // (#17739). A zero-byte file stays the explicit empty diff.
        return Some(Err(format!(
            "failed to read {source}: the input is only a UTF-16 byte-order mark with no \
             diff text after it, so nothing can be analyzed; regenerate the diff as UTF-8 \
             with `git diff --output=<file> ...` and pass that file"
        )));
    }
    let (pairs, trailing) = payload.as_chunks::<2>();
    let units = pairs.iter().map(|pair| {
        if little_endian {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        }
    });
    let decoded = char::decode_utf16(units).collect::<Result<String, _>>();
    Some(match decoded {
        Ok(text) if trailing.is_empty() => Ok(text),
        _ => Err(format!(
            "failed to read {source}: the input starts with a UTF-16 byte-order mark but is \
             not complete UTF-16 text (a truncated final unit or an unpaired surrogate), so \
             it cannot be decoded exactly; write the diff as UTF-8 with \
             `git diff --output=<file> ...`"
        )),
    })
}

/// Git file-header lines that carry a path. None can be a hunk line, which
/// always starts with `+`, `-`, a space or a backslash.
const DIFF_PATH_HEADER_PREFIXES: &[&[u8]] = &[
    b"diff --git ",
    b"rename from ",
    b"rename to ",
    b"copy from ",
    b"copy to ",
];

pub fn load_diff(
    root: &Path,
    base: Option<&str>,
    diff_file: Option<&PathBuf>,
    git_timeout: Option<Duration>,
) -> Result<String, String> {
    load_diff_core(root, base, diff_file, git_timeout).map_err(Into::into)
}

pub(crate) fn load_diff_core(
    root: &Path,
    base: Option<&str>,
    diff_file: Option<&PathBuf>,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    load_diff_with_effective_base_core(root, base, diff_file, git_timeout).map(|loaded| loaded.text)
}

/// String compatibility wrapper around [`load_diff_with_effective_base_core`].
/// Production analysis uses the typed core; tests pin Display parity here.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "public String boundary for LoadedDiff; production analysis uses load_diff_with_effective_base_core"
    )
)]
pub fn load_diff_with_effective_base(
    root: &Path,
    base: Option<&str>,
    diff_file: Option<&PathBuf>,
    git_timeout: Option<Duration>,
) -> Result<LoadedDiff, String> {
    load_diff_with_effective_base_core(root, base, diff_file, git_timeout).map_err(Into::into)
}

pub(crate) fn load_diff_with_effective_base_core(
    root: &Path,
    base: Option<&str>,
    diff_file: Option<&PathBuf>,
    git_timeout: Option<Duration>,
) -> Result<LoadedDiff, CoreError> {
    if let Some(diff_file) = diff_file {
        if diff_file == std::path::Path::new("-") {
            // #4319: this read blocks until EOF. On an attached terminal that
            // looks like a silent hang, so the CLI adapters disclose the read
            // before dispatching here; the loader itself stays silent so
            // library callers never receive CLI-branded stderr text.
            // #4480: stdin is bounded by the shared CLI input cap, so a
            // producer that never closes the pipe cannot grow memory forever.
            let buffer = crate::bounded_input::read_reader(std::io::stdin().lock())
                .map_err(|err| format!("failed to read diff from stdin: {err}; check that the command feeding stdin writes a complete unified diff under the input limit, then rerun"))?;
            return Ok(LoadedDiff {
                text: decode_diff_text("diff from stdin", buffer)?,
                effective_base: None,
                resolved_base_commit: None,
                merge_base_origin: None,
                resolved_head_commit: None,
            });
        }
        // #4376(c): a directory is the common wrong `--diff` argument. On
        // Windows its read fails as "Access is denied", which sends the user
        // chasing ACLs; name the real cause. Genuine permission failures on a
        // file still surface the OS error below.
        if diff_file.is_dir() {
            return Err(format!(
                "failed to read diff file {}: the path is a directory, not a unified diff file; pass a diff file path, or `-` to read the diff from stdin",
                diff_file.display()
            )
            .into());
        }
        // #4480: bounded, so `--diff /dev/zero` or a multi-GB log fails with
        // the input limit instead of reading until memory is exhausted.
        let bytes = crate::bounded_input::read(diff_file)
            .map_err(|err| {
                // `--diff HEAD` reads a revision name as a file path; point at
                // `--base` when the path does not exist.
                // Only a confirmed absence: a permission error on an existing
                // path keeps the bare read error.
                let revision_hint = if matches!(diff_file.try_exists(), Ok(false)) {
                    " (to compare against a revision instead, use `--base REV`, for example `--base HEAD~1`)"
                } else {
                    ""
                };
                format!(
                    "failed to read diff file {}: {err}; pass the path of an existing unified diff file, or `-` to read the diff from stdin{revision_hint}",
                    diff_file.display()
                )
            })?;
        return Ok(LoadedDiff {
            text: decode_diff_text(&format!("diff file {}", diff_file.display()), bytes)?,
            effective_base: None,
            resolved_base_commit: None,
            merge_base_origin: None,
            resolved_head_commit: None,
        });
    }

    // #3952: a missing root must fail as a missing root, not as an
    // unresolvable base. Default-base resolution would otherwise turn a
    // typo'd --root into "could not resolve a default base", misdirecting
    // the caller toward --base.
    if !root.is_dir() {
        return Err(format!(
            "repository root {} does not exist or is not a directory; pass `--root <dir>` naming an existing repository",
            root.display()
        )
        .into());
    }

    warn_if_git_operation_in_progress(root, git_timeout);

    let (base, resolved_base_commit) =
        resolve_effective_base_core_with_commit(root, base, git_timeout)?;

    let text = run_git_diff(
        root,
        &format!("{base}...HEAD"),
        &["--no-ext-diff", "--submodule=short", "--unified=0"],
        git_timeout,
        None,
    )?;
    let resolved_head_commit = probe_head_commit_sha(root, git_timeout);
    Ok(LoadedDiff {
        text,
        effective_base: Some(base),
        resolved_base_commit,
        merge_base_origin: None,
        resolved_head_commit,
    })
}

/// Load the diff from `base` to the live working tree.
///
/// This is the explicit `ripr check --worktree` path: it includes committed
/// changes since `base` plus staged and unstaged tracked edits. Untracked files
/// are intentionally not included by plain `git diff <base>`.
pub fn load_worktree_diff(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<String, String> {
    load_worktree_diff_core(root, base, git_timeout).map_err(Into::into)
}

pub(crate) fn load_worktree_diff_core(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    load_worktree_diff_with_effective_base_core(root, base, git_timeout).map(|loaded| loaded.text)
}

/// String compatibility wrapper around [`load_worktree_diff_with_effective_base_core`].
/// Production analysis uses the typed core; tests pin Display parity here.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "public String boundary for LoadedDiff; production analysis uses load_worktree_diff_with_effective_base_core"
    )
)]
pub fn load_worktree_diff_with_effective_base(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<LoadedDiff, String> {
    load_worktree_diff_with_effective_base_core(root, base, git_timeout).map_err(Into::into)
}

pub(crate) fn load_worktree_diff_with_effective_base_core(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<LoadedDiff, CoreError> {
    // The configured base argument the entry must be cached under; `base` is
    // shadowed by the resolved base below.
    let base_arg = base;
    // #10083: an origin the process already resolved, re-validated by ONE
    // probe per save, replaces the three-spawn resolution (operation-marker
    // probe, base resolve, merge-base) on every subsequent save. Explicit
    // bases re-validate on the `(HEAD, base)` identity pair; a default base
    // re-validates on the re-derived candidate-ref SELECTION (#10095), so a
    // candidate appearing mid-session always misses. The diff itself always
    // runs — the cache covers only the resolution. A miss or any unexpected
    // probe answer falls through to the full path below, which re-probes the
    // identity pair first so a cached origin is a pure function of the
    // identities it is validated against. Failures are never cached.
    if let Some(cached) = cached_worktree_origin(root, base_arg, git_timeout) {
        let text = run_git_diff(
            root,
            &cached.merge_base_origin,
            &["--submodule=short"],
            git_timeout,
            None,
        )?;
        return Ok(LoadedDiff {
            text,
            effective_base: Some(cached.effective_base),
            resolved_base_commit: cached.resolved_base_commit,
            merge_base_origin: Some(cached.merge_base_origin),
            resolved_head_commit: Some(cached.head_sha.clone()),
        });
    }
    warn_if_git_operation_in_progress(root, git_timeout);

    let (base, resolved_base_commit) =
        match resolve_effective_base_core_with_commit(root, base, git_timeout) {
            Ok(resolved) => resolved,
            Err(error) => {
                return match unborn_head_worktree_diff(root, base_arg, git_timeout) {
                    Some(loaded) => loaded,
                    None => Err(error),
                };
            }
        };

    // Bind the origin to the probed identity pair BEFORE deriving it, so the
    // cached tuple is a pure function of `(head_sha, base_sha)`: the hit
    // probe re-verifies exactly the pair the origin was computed from. When
    // the probe cannot run, fall back to the pre-cache ref-based sequence,
    // byte-identical and simply uncached.
    if let Some((head_sha, base_sha)) = probe_worktree_identity_shas(root, &base, git_timeout) {
        let origin =
            worktree_diff_origin_from_shas(root, &base, &head_sha, &base_sha, git_timeout)?;
        let text = run_git_diff(root, &origin, &["--submodule=short"], git_timeout, None)?;
        // `resolved_base_commit` is the PROBED `base_sha`, not the earlier
        // resolve result: the two are separate Git reads, and an explicit
        // base that moved A→B between them would otherwise leave the returned
        // diff naming A while its origin was derived from B — and let the
        // entry serve the stale A on every later hit (#10083 review).
        // Default-base entries validate on the re-derived SELECTION (name +
        // commit), not one ref's identity, so a candidate appearing
        // mid-session always misses (see `cached_worktree_origin`, #10095).
        let resolved_head_commit = Some(head_sha.clone());
        store_worktree_origin(
            root,
            base_arg,
            WorktreeOriginCacheEntry {
                effective_base: base.clone(),
                resolved_base_commit: Some(base_sha.clone()),
                merge_base_origin: origin.clone(),
                head_sha,
                base_sha: base_sha.clone(),
            },
        );
        return Ok(LoadedDiff {
            text,
            effective_base: Some(base),
            resolved_base_commit: Some(base_sha),
            // The origin IS the merge base of `base` and `HEAD` (see
            // `worktree_diff_origin`); naming it again from a fresh probe
            // would spawn the identical command and could even name a
            // different merge base than the one this diff used (#7716).
            merge_base_origin: Some(origin),
            resolved_head_commit,
        });
    }

    let origin = worktree_diff_origin(root, &base, git_timeout)?;
    let text = run_git_diff(root, &origin, &["--submodule=short"], git_timeout, None)?;
    let resolved_head_commit = probe_head_commit_sha(root, git_timeout);
    Ok(LoadedDiff {
        text,
        effective_base: Some(base),
        resolved_base_commit,
        // The origin IS the merge base of `base` and `HEAD` (see
        // `worktree_diff_origin`); naming it again from a fresh probe would
        // spawn the identical command and could even name a different merge
        // base than the one this diff used (#7716).
        merge_base_origin: Some(origin),
        resolved_head_commit,
    })
}

/// The empty tree is the only "before" a first commit has. `git hash-object`
/// derives it for the repository's object format (SHA-1 or SHA-256) instead of
/// hardcoding either id. It hashes the spawn's empty (null) stdin rather than
/// `/dev/null`, so no platform-specific path is involved.
fn empty_tree_id(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["hash-object", "-t", "tree", "--stdin"],
        git_timeout,
    )
    .ok()
    .filter(|output| output.status.success())?;
    let id = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(id)
}

/// `--worktree --base HEAD` while `HEAD` is unborn (the first commit, e.g. the
/// `pre-commit` hook): the staged and worktree content IS the change being
/// committed, so it is diffed against the empty tree instead of refusing with
/// "base HEAD does not resolve" and blocking a new project's first commit.
/// Narrow on purpose: only the literal base `HEAD` (the one revision whose
/// "before" is exactly the empty tree) and only when Git establishes the
/// branch is unborn. Any other base, an unreadable HEAD or a probe that cannot
/// answer keeps the original refusal. No base or merge-base commit is
/// reported, because none exists.
fn unborn_head_worktree_diff(
    root: &Path,
    base_arg: Option<&str>,
    git_timeout: Option<Duration>,
) -> Option<Result<LoadedDiff, CoreError>> {
    if base_arg != Some("HEAD")
        || !matches!(
            probe_head_ref_state(root, git_timeout),
            HeadRefState::Unborn
        )
    {
        return None;
    }
    let empty_tree = empty_tree_id(root, git_timeout)?;
    Some(
        run_git_diff(root, &empty_tree, &["--submodule=short"], git_timeout, None).map(|text| {
            LoadedDiff {
                text,
                effective_base: Some("HEAD".to_string()),
                resolved_base_commit: None,
                merge_base_origin: None,
                resolved_head_commit: None,
            }
        }),
    )
}

/// One resolved worktree-diff origin, cached under the repository identity it
/// was validated against (#10083). `merge_base_origin` is derived from the
/// SAME `(head_sha, base_sha)` pair the hit probe re-verifies (see
/// `worktree_diff_origin_from_shas`), so the cached tuple is a pure function
/// of verified identities: commit objects are immutable, so fetched objects
/// can never move an existing merge base and a rewrite always changes a
/// ref's sha. A ref move, branch switch, rebase, or rewritten history always
/// misses and takes the full path. Default-base (`None`) entries instead
/// validate on the re-derived candidate selection (name + commit + HEAD):
/// the selection can move when a higher-priority candidate ref appears
/// without moving any single ref's sha (#10095).
#[derive(Clone)]
struct WorktreeOriginCacheEntry {
    effective_base: String,
    resolved_base_commit: Option<String>,
    merge_base_origin: String,
    head_sha: String,
    base_sha: String,
}

/// Process-lifetime origin cache. The LSP is long-lived and saves repeatedly;
/// CLI invocations are one-shot misses, which only pays the one extra
/// capture probe. A small bound keeps a long-lived multi-root consumer (MCP)
/// from accumulating entries; clearing is correctness-neutral (a miss just
/// re-resolves).
const WORKTREE_ORIGIN_CACHE_MAX_ENTRIES: usize = 32;

/// Cache-slot key: the workspace root plus the configured base argument (the
/// LSP may carry a session-configured base; `None` means default-base
/// resolution). The tuple key keeps non-UTF-8 roots distinct (`Path::display`
/// would lossily collapse them); the stored entry, not the key, carries the
/// identity shas, so a stale entry can only be served after its shas verify.
type WorktreeOriginCache =
    std::collections::HashMap<(PathBuf, Option<String>), WorktreeOriginCacheEntry>;

static WORKTREE_ORIGIN_CACHE: std::sync::Mutex<Option<WorktreeOriginCache>> =
    std::sync::Mutex::new(None);

/// Verified serves, counted per cache slot (the workspace root plus the
/// configured base argument). The count is attributed to the slot, not to the
/// process: a serve on another root must not move the number a test reads for
/// its own root, because the suite runs the loader from many threads at once
/// (#19232).
#[cfg(test)]
type WorktreeOriginCacheHit = (PathBuf, Option<String>);

/// The verified serves recorded for each cache slot.
#[cfg(test)]
type WorktreeOriginCacheHits = Vec<(WorktreeOriginCacheHit, usize)>;

#[cfg(test)]
static WORKTREE_ORIGIN_CACHE_HITS: std::sync::Mutex<WorktreeOriginCacheHits> =
    std::sync::Mutex::new(Vec::new());

/// The verified serves recorded for one cache slot.
#[cfg(test)]
pub(crate) fn worktree_origin_cache_hits(root: &Path, base: Option<&str>) -> usize {
    let key = (root.to_path_buf(), base.map(str::to_string));
    WORKTREE_ORIGIN_CACHE_HITS
        .lock()
        .ok()
        .and_then(|hits| {
            hits.iter()
                .find(|(slot, _)| slot == &key)
                .map(|(_, count)| *count)
        })
        .unwrap_or(0)
}

/// Record one verified serve for a cache slot.
#[cfg(test)]
fn record_worktree_origin_cache_hit(key: &WorktreeOriginCacheHit) {
    if let Ok(mut hits) = WORKTREE_ORIGIN_CACHE_HITS.lock() {
        match hits.iter().position(|(slot, _)| slot == key) {
            Some(index) => hits[index].1 += 1,
            None => hits.push((key.clone(), 1)),
        }
    }
}

#[cfg(test)]
static WORKTREE_ORIGIN_CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serializes the origin-cache tests against each other: they share the
/// process-global cache, so one test's store must not land inside another's
/// assertion window.
#[cfg(test)]
pub(crate) fn worktree_origin_cache_test_lock() -> std::sync::MutexGuard<'static, ()> {
    WORKTREE_ORIGIN_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether every stdout line is a full lowercase object id. Anything else —
/// an unresolved ref's echoed argument, a warning, an ambiguous short sha —
/// fails closed to the full resolution path. Parses the bytes in place and
/// returns `None` on the first non-sha line instead of collecting first.
fn rev_parse_sha_lines(stdout: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut lines = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let is_sha = (40..=64).contains(&line.len())
            && line
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_sha {
            return None;
        }
        lines.push(line.to_string());
    }
    Some(lines)
}

/// Fast path: serve the cached origin only when a probe re-verifies the
/// identities the entry was captured under. An explicit base names one ref,
/// so ONE `git rev-parse` on the `(HEAD, base)` pair covers every change. A
/// default base (`None`) selects the first existing candidate ref
/// (`resolve_default_base`), and the selection can move when a
/// higher-priority candidate APPEARS without moving any cached ref's sha — so
/// `None` entries are validated by re-deriving the whole selection from one
/// `git for-each-ref` plus a `HEAD` rev-parse (two spawns, still cheaper than
/// the five-spawn full resolution). `None` on miss, probe failure, poisoned
/// lock, or any unexpected output — every `None` falls through to the full
/// path.
fn cached_worktree_origin(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Option<WorktreeOriginCacheEntry> {
    let key = (root.to_path_buf(), base.map(str::to_string));
    let entry = {
        let cache = WORKTREE_ORIGIN_CACHE.lock().ok()?;
        cache.as_ref()?.get(&key)?.clone()
    };
    let verified = match base {
        Some(_) => {
            let (head_sha, base_sha) =
                probe_worktree_identity_shas(root, &entry.effective_base, git_timeout)?;
            head_sha == entry.head_sha && base_sha == entry.base_sha
        }
        None => {
            // A broken ripr.toml is a miss: the full path reports it.
            let configured = crate::config::configured_base_ref(root).ok()?;
            if let Some(configured) = configured {
                // #17771: a configured `analysis.base_ref` replaces the
                // candidate search, so the entry is valid only when it was
                // captured under that ref and both identities still match.
                let (head_sha, base_sha) =
                    probe_worktree_identity_shas(root, &configured, git_timeout)?;
                configured == entry.effective_base
                    && head_sha == entry.head_sha
                    && base_sha == entry.base_sha
            } else {
                // Re-derive the default-base selection from fresh candidate
                // existence + commits; hit only when the selection (name AND
                // commit) and HEAD all match what the entry was captured under.
                let (selected, selected_sha) = probe_default_base_selection(root, git_timeout)?;
                let head_sha = probe_head_commit_sha(root, git_timeout)?;
                selected == entry.effective_base
                    && selected_sha == entry.base_sha
                    && head_sha == entry.head_sha
            }
        }
    };
    if verified {
        #[cfg(test)]
        record_worktree_origin_cache_hit(&key);
        Some(entry)
    } else {
        None
    }
}

/// Re-derive `resolve_default_base`'s selection from ONE `git for-each-ref`
/// over the whole `refs/remotes/origin` namespace plus the two local
/// fallbacks (`%(symref)` replaces the symbolic-ref probe; a missing
/// candidate simply prints no line, so candidate disappearance is as visible
/// as appearance). The origin namespace — not just the five static
/// candidates — must be visible because an `origin/HEAD` symref may target
/// ANY `origin/*` branch; a probe that only listed static candidates could
/// fall back to a different ref than `resolve_default_base` would select and
/// falsely validate a stale entry. Returns the selected short ref name
/// (`origin/main`, `main`, …) and its commit id, or `None` when nothing
/// selects or the output cannot be parsed — every `None` fails closed to the
/// full resolution path.
fn probe_default_base_selection(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Option<(String, String)> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%1f%(objectname)%1f%(symref)",
            // Prefix patterns match the namespace and its sub-paths only;
            // unrelated refs cannot widen the query.
            "refs/remotes/origin",
            "refs/heads/main",
            "refs/heads/master",
        ],
        git_timeout,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let mut refs: std::collections::HashMap<&str, (&str, Option<&str>)> =
        std::collections::HashMap::new();
    for line in text.lines() {
        let mut fields = line.split('\x1f');
        let (Some(name), Some(object), symref) = (fields.next(), fields.next(), fields.next())
        else {
            return None;
        };
        if name.is_empty() || object.is_empty() || fields.next().is_some() {
            return None;
        }
        refs.insert(name, (object, symref.filter(|target| !target.is_empty())));
    }
    // Step 1, mirroring `resolve_default_base`: the `origin/HEAD` symref
    // target wins while its stripped tracking ref exists.
    if let Some((_, Some(target))) = refs.get("refs/remotes/origin/HEAD")
        && let Some(stripped) = target.strip_prefix("refs/remotes/")
    {
        let full = format!("refs/remotes/{stripped}");
        if let Some((object, _)) = refs.get(full.as_str()) {
            return Some((stripped.to_string(), (*object).to_string()));
        }
    }
    // Steps 2-5: first existing fallback.
    for (candidate, short) in [
        ("refs/remotes/origin/main", "origin/main"),
        ("refs/remotes/origin/master", "origin/master"),
        ("refs/heads/main", "main"),
        ("refs/heads/master", "master"),
    ] {
        if let Some((object, _)) = refs.get(candidate) {
            return Some((short.to_string(), (*object).to_string()));
        }
    }
    None
}

/// `HEAD` peeled to a commit id, or `None` on any failure (an unborn HEAD
/// fails closed to the full path, which names that state).
fn probe_head_commit_sha(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        git_timeout,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let shas = rev_parse_sha_lines(&output.stdout)?;
    if shas.len() != 1 {
        return None;
    }
    Some(shas[0].clone())
}

/// Probe the identity pair `(HEAD^{commit}, <base>^{commit})` in ONE git
/// spawn. The pair is the cache's validity authority: a cached origin was
/// derived from exactly this pair (see `worktree_diff_origin_from_shas`), and
/// a hit requires the probe to return the same two shas, so a served origin
/// is a pure function of verified identities — commit objects are immutable,
/// so fetched objects can never move an existing merge base and a rewrite
/// always changes a ref's sha. `None` on any spawn failure, non-zero exit,
/// or unexpected output: the caller falls back to the ref-based sequence,
/// which is the pre-cache behavior with no entry stored.
fn probe_worktree_identity_shas(
    root: &Path,
    base: &str,
    git_timeout: Option<Duration>,
) -> Option<(String, String)> {
    let base_probe = format!("{base}^{{commit}}");
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "HEAD^{commit}", base_probe.as_str()],
        git_timeout,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let shas = rev_parse_sha_lines(&output.stdout)?;
    if shas.len() != 2 {
        return None;
    }
    Some((shas[0].clone(), shas[1].clone()))
}

fn store_worktree_origin(root: &Path, base_arg: Option<&str>, entry: WorktreeOriginCacheEntry) {
    let Ok(mut cache) = WORKTREE_ORIGIN_CACHE.lock() else {
        return;
    };
    let cache = cache.get_or_insert_with(std::collections::HashMap::new);
    if cache.len() >= WORKTREE_ORIGIN_CACHE_MAX_ENTRIES {
        cache.clear();
    }
    cache.insert((root.to_path_buf(), base_arg.map(str::to_string)), entry);
}

/// The commit a working-tree diff starts from: the merge base of `base` and
/// `HEAD`, the same origin the committed `<base>...HEAD` form uses. Diffing
/// from the base tip instead would report every commit the base gained after
/// the branch forked, reversed, as a change in this branch, so a worktree
/// re-check after a test edit would not cover the same PR changes as the
/// check it is compared with.
///
/// Without a merge base (a shallow clone, unrelated histories, an unborn
/// `HEAD`) there is no origin to diff from, so this fails closed with the
/// same cause and repair the committed path reports (#7076) instead of
/// diffing from the base tip: `git diff <base-tip>` exits 0 and reports the
/// base tip's content reversed as local changes. A merge-base invocation that
/// never ran (a spawn failure, timeout, cancellation) keeps its own error —
/// an unanswered probe must not assert a cause — and a success that prints no
/// commit names that state rather than inventing an origin.
fn worktree_diff_origin(
    root: &Path,
    base: &str,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    run_worktree_merge_base(root, base, base, "HEAD", git_timeout)
}

/// Run `git merge-base <left> <right>` for the working-tree diff origin with
/// the shared success/empty-output/failure classification. `display_base` is
/// the resolved ref name for the #7076 error messages; the shas variant
/// passes commit ids and keeps its own display name.
fn run_worktree_merge_base(
    root: &Path,
    display_base: &str,
    left: &str,
    right: &str,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    let output =
        crate::git::run_git_output_with_deadline(root, &["merge-base", left, right], git_timeout)?;
    if output.status.success() {
        if let Ok(text) = String::from_utf8(output.stdout) {
            let commit = text.trim();
            if !commit.is_empty() {
                return Ok(commit.to_string());
            }
        }
        return Err(CoreError::message(format!(
            "git merge-base `{display_base}` HEAD succeeded but printed no commit (the analysis \
             did not run). Re-run the command."
        )));
    }
    Err(no_worktree_merge_base_error(
        root,
        display_base,
        &output,
        git_timeout,
    ))
}

/// The cached-origin arm of [`worktree_diff_origin`]: same merge-base
/// derivation, same fail-closed classifications, but run against the
/// identity pair the entry was validated against instead of re-reading the
/// refs. Deriving the origin FROM the probed shas (rather than probing shas
/// after a ref-based merge-base) is what makes the cached tuple a pure
/// function of `(head_sha, base_sha)`: the hit probe re-verifies exactly the
/// pair this origin was computed from, so a served origin can never diverge
/// from a fresh resolution under the verified identities. `display_base` is
/// the resolved ref name, kept for the #7076 error messages; the shas came
/// from `probe_worktree_identity_shas` in the same call, so they always name
/// commits and the object-damage/unborn-HEAD probes below run only on a
/// genuine no-merge-base or a concurrently-pruned object.
fn worktree_diff_origin_from_shas(
    root: &Path,
    display_base: &str,
    head_sha: &str,
    base_sha: &str,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    run_worktree_merge_base(root, display_base, base_sha, head_sha, git_timeout)
}

/// The fail-closed error when the working-tree diff origin cannot be
/// established because the object store is damaged: either `merge-base` said
/// so itself, or `HEAD` resolves to a ref whose commit object is missing
/// (#7076). Both keep the object-restoration repair with Git's own reason.
fn worktree_damage_error(base: &str, merge_base_stderr: &[u8]) -> CoreError {
    let reason = git_reason_line(merge_base_stderr)
        .map(|reason| format!("{reason}. "))
        .unwrap_or_default();
    CoreError::message(format!(
        "the working-tree diff from `{base}` cannot start: {reason}{OBJECT_DAMAGE_REPAIR}"
    ))
}

/// Whether a `rev-parse --verify --quiet` probe ran and answered "no": exit
/// 1 without a message. A refusal answers another nonzero exit with a
/// `fatal:` line, and must not read as a missing ref or object (#7076).
fn rev_parse_answered_no(output: &std::process::Output) -> bool {
    output.status.code() == Some(1) && String::from_utf8_lossy(&output.stderr).trim().is_empty()
}

/// The fail-closed error when `git merge-base <base> HEAD` ran and found no
/// origin for the working-tree diff (#7076). The failure is classified before
/// any cause is named, because a wrong actionable repair is worse than a
/// missed advisory one: a damaged object store keeps the object-restoration
/// repair; a `HEAD` that provably resolves to no commit keeps the committed
/// path's unknown-revision vocabulary; and only Git's genuine no-merge-base
/// result — exit 1 without a message — takes [`no_merge_base_diagnosis`],
/// shared with the committed path and the first-pr range preflight. Any other
/// nonzero failure (cyclic `refs/replace`, an unreadable ref) preserves Git's
/// own bounded reason with the generic named-file repair instead of
/// asserting unrelated histories, whose `--base` repair cannot fix it.
fn no_worktree_merge_base_error(
    root: &Path,
    base: &str,
    merge_base: &std::process::Output,
    git_timeout: Option<Duration>,
) -> CoreError {
    let stderr = String::from_utf8_lossy(&merge_base.stderr);
    if git_stderr_names_promisor_fetch_failure(&stderr) {
        return CoreError::message(format!(
            "the working-tree diff from `{base}` cannot start: {}",
            promisor_fetch_repair(&stderr)
        ));
    }
    if git_stderr_names_object_damage(&stderr) {
        return worktree_damage_error(base, &merge_base.stderr);
    }
    // A missing ref and a missing object both answer exit 1 without a
    // message; a refusal (cyclic `refs/replace`, an unreadable ref database)
    // answers another nonzero exit with a `fatal:` line, and must keep the
    // classifications below instead of reading as unborn or damaged. A probe
    // that cannot complete proves nothing either.
    let head_ref = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        git_timeout,
    );
    if matches!(&head_ref, Ok(output) if rev_parse_answered_no(output)) {
        return CoreError::message(format!(
            "the working-tree diff from `{base}` cannot start: HEAD does not resolve to a commit \
             (HEAD may be unborn or point at a missing branch; the analysis did not run). Commit \
             the working tree or check out an existing branch, then re-run."
        ));
    }
    // The ref resolves, but an unpeeled `rev-parse` returns the stored ID
    // without reading the object: when the tip commit itself is missing,
    // `merge-base` refuses with `Not a valid commit name`, which is object
    // damage, not an unborn branch and not a named-file repair. The peel only
    // runs when the ref resolves, so an unborn branch can never read as
    // damage here.
    let head_ref_resolves = matches!(&head_ref, Ok(output) if output.status.success());
    let head_object_proven_missing = head_ref_resolves
        && matches!(
            crate::git::run_git_output_with_deadline(
                root,
                &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
                git_timeout,
            ),
            Ok(output) if rev_parse_answered_no(&output)
        );
    if head_object_proven_missing {
        return worktree_damage_error(base, &merge_base.stderr);
    }
    // Git's genuine no-merge-base result is exit 1 without a message — a
    // shallow clone and unrelated histories both answer this way — where a
    // refusal answers another nonzero exit with a `fatal:`/`error:` line
    // (the same split the ref probes use in
    // [`unreadable_repository_message`]).
    let genuine_no_merge_base = merge_base.status.code() == Some(1)
        && stderr.trim().is_empty()
        && String::from_utf8_lossy(&merge_base.stdout)
            .trim()
            .is_empty();
    if !genuine_no_merge_base {
        let reason = git_reason_line(&merge_base.stderr)
            .map(|reason| format!("{reason}. "))
            .unwrap_or_default();
        return CoreError::message(format!(
            "the working-tree diff from `{base}` cannot start: \
             {reason}{CORRECT_NAMED_REPOSITORY_FILE_REPAIR}"
        ));
    }
    let (diagnosis, _) = no_merge_base_diagnosis(root, base, "HEAD", git_timeout);
    CoreError::message(format!(
        "the working-tree diff from `{base}` has no merge base with `HEAD`: {diagnosis}"
    ))
}

/// Resolve the base ref the diff will actually run against, which is also
/// the value reported as [`LoadedDiff::effective_base`].
///
/// RIPR-SPEC-0084: an explicit `--base` is never substituted. It is only
/// verified, so an unresolvable ref fails in ripr's own voice — naming the ref
/// the user chose and saying the analysis did not run — instead of reaching
/// `git diff` and surfacing git's `ambiguous argument` usage advice, which
/// recommends `--` path separation for a mistake the user did not make. The
/// zero-config path (no `--base`) still resolves the repository's real default
/// branch below.
///
/// Both of those failures ask the git-root probe first. Missing git is named
/// ahead of "not a work tree", because the default-base search treats any
/// spawn failure as "ref absent" and would otherwise tell the user to pass
/// `--base` (#4735). A root that is not a repository is named next: no ref
/// resolves there, so blaming the chosen ref or the default-base search sends
/// the user to a repair that cannot work. When that probe answers, its
/// message replaces theirs; otherwise they stand.
///
/// The probe is evidence, not an assumption: only a `rev-parse` that actually
/// ran and reported the ref absent produces the named failure above. When the
/// probe cannot complete at all — the spawn fails, or it exceeds `git_timeout`
/// — this returns the base unverified and `run_git_diff` decides, exactly as
/// before this check existed.
///
/// That fallback is deliberately unconditional about *why* the probe failed,
/// so it also carries the case where the ref really is absent but nothing
/// could establish it. Git's raw `ambiguous argument` advice can therefore
/// still reach the user on that path; the trade is that a probe which never
/// ran is never allowed to assert a bad ref, and an unusable root keeps
/// producing the `failed to run git diff: ...` text that the `context` and
/// `explain` invalid-root contract pins.
///
/// This is the one base authority for every command that diffs committed
/// history (#3952, #3886): `check`, `diff`, `first-pr` and `pr-evidence` all
/// resolve an omitted `--base` here instead of assuming `origin/main`.
///
/// String compatibility wrapper around [`resolve_effective_base_core`].
/// Production analysis uses the typed core; tests pin Display parity here.
pub fn resolve_effective_base(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<String, String> {
    resolve_effective_base_core(root, base, git_timeout).map_err(Into::into)
}

/// Typed core of [`resolve_effective_base`]: the same authority, with each
/// failure branch constructing its [`CoreError`] family directly (#6834).
/// A base that does not resolve is `BaseUnresolvable`; a root Git cannot
/// work with (not a work tree, unreadable, refused) is
/// `RepositoryRootUnusable`. Consumers match those variants structurally —
/// never message text — and every message stays byte-identical to the
/// legacy wording, so the wrapper above is a pure projection.
pub(crate) fn resolve_effective_base_core(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    resolve_effective_base_core_with_commit(root, base, git_timeout)
        .map(|(base, _resolved_commit)| base)
}

/// Typed core of [`resolve_effective_base_core`] that also returns the
/// commit id the base verification itself produced, so the analyzed-revisions
/// naming can reuse it instead of spawning the identical `rev-parse` probe
/// again (#7716). `Some` only on the explicit-base arm's success, where the
/// probe's stdout is the peeled commit id. The default-base arm resolves by
/// name and carries no id, and a verification probe that could not run
/// proves nothing, so both stay `None`.
pub(crate) fn resolve_effective_base_core_with_commit(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Result<(String, Option<String>), CoreError> {
    let Some(explicit) = base else {
        return resolve_default_base_typed(root, git_timeout)
            .map(|resolved| (resolved, None))
            .map_err(|err| {
                if err.is_git_invocation_timeout() {
                    return err;
                }
                let probe = probe_git_root(root, git_timeout);
                // An unreadable ref store answers the root probe "inside a
                // work tree", so only the HEAD probe sees the damage; type it
                // as an unusable root, not an unresolved base, so structured
                // consumers do not offer a base repair (#10566).
                if matches!(probe, GitRootProbe::Unanswered)
                    && let Some(message) = damaged_head_message(root, git_timeout)
                {
                    return CoreError::repository_root_unusable(message);
                }
                core_error_for_git_root_probe(probe, root, err.to_string())
            });
    };

    // No revision starts with `-`, and `git diff` would parse one as an option
    // (`--output=<path>...HEAD` writes a file) if the probe below cannot run.
    // The LSP takes this value from its client's settings.
    if explicit.starts_with('-') {
        return Err(CoreError::base_unresolvable(format!(
            "the base `{explicit}` starts with `-`, which no Git revision does (the analysis \
             did not run). Choose a ref this repository has (`git branch --all` lists its branches)."
        )));
    }
    if explicit.trim().is_empty() {
        return Err(CoreError::base_unresolvable(
            "the base is empty (the analysis did not run). Pass `--base <ref>` with a branch, \
             tag or commit hash, or omit `--base` to use the default base."
                .to_string(),
        ));
    }
    let commit = format!("{explicit}^{{commit}}");
    match git_ref_output(root, &commit, git_timeout) {
        Some(output) if !output.status.success() => {
            if let Some(message) = not_a_work_tree(root, git_timeout) {
                return Err(CoreError::repository_root_unusable(message));
            }
            if let Some(message) = unreadable_repository_message(root, &output) {
                return Err(CoreError::repository_root_unusable(message));
            }
            let fetch = missing_ref_repair(root, explicit, "--base", git_timeout);
            // An unborn HEAD has no other ref to choose, so the route stands alone.
            let alternative = if fetch.starts_with(UNBORN_NO_COMMITS_PREFIX) {
                "."
            } else {
                ", or choose another ref this repository has (`git branch --all` lists its \
                 branches)."
            };
            Err(CoreError::base_unresolvable(format!(
                "the base `{explicit}` does not resolve to a commit (the analysis did not \
                 run). {fetch}{alternative}"
            )))
        }
        Some(output) => {
            let resolved = String::from_utf8(output.stdout)
                .ok()
                .map(|commit| commit.trim().to_string())
                .filter(|commit| !commit.is_empty());
            Ok((explicit.to_string(), resolved))
        }
        // The probe could not run; the loader's `git diff` decides, exactly
        // as before this capture existed — and there is no id to carry.
        None => Ok((explicit.to_string(), None)),
    }
}

/// Classify a default-base failure from the Git root probe (#6834).
///
/// Same messages as [`message_for_git_root_probe`] — which stays the single
/// message constructor — with the probe enum selecting the typed variant
/// structurally. A root Git cannot work with is `RepositoryRootUnusable`;
/// missing git stays an untyped message (environmental, not a root or ref
/// verdict); a timed-out probe keeps its timeout identity (#6956); an
/// unanswered probe keeps the default-base error as `BaseUnresolvable`.
/// The `None` arms are defensive: these probes always render, but a silent
/// change there must keep the default-base error, never panic.
fn core_error_for_git_root_probe(
    probe: GitRootProbe,
    root: &Path,
    default_base_error: String,
) -> CoreError {
    match probe {
        GitRootProbe::NotAWorkTree
        | GitRootProbe::DubiousOwnership(_)
        | GitRootProbe::Unreadable(_) => match message_for_git_root_probe(probe, root) {
            Some(message) => CoreError::repository_root_unusable(message),
            None => CoreError::base_unresolvable(default_base_error),
        },
        GitRootProbe::GitNotFoundOnPath => match message_for_git_root_probe(probe, root) {
            Some(message) => CoreError::message(message),
            None => CoreError::base_unresolvable(default_base_error),
        },
        GitRootProbe::TimedOut {
            operation,
            timeout_ms,
            spawned,
        } => CoreError::git_invocation_timeout(operation, timeout_ms, spawned),
        GitRootProbe::Unanswered => CoreError::base_unresolvable(default_base_error),
    }
}

/// What `rev-parse --is-inside-work-tree` established on a failed base path.
///
/// Default-base probes preserve timeouts but treat other invocation failures
/// as "ref absent". This classification distinguishes missing Git, a
/// non-repository root, dubious ownership, and an unanswered root probe.
#[derive(Debug, PartialEq, Eq)]
enum GitRootProbe {
    GitNotFoundOnPath,
    NotAWorkTree,
    /// Git ran and refused the repository because another user owns it; the
    /// message carries the `safe.directory` repair rendered from Git's stderr.
    DubiousOwnership(String),
    /// Git ran and could not read the repository (a bad `.git/config`, a
    /// damaged ref store); the message carries Git's own reason and a repair.
    Unreadable(String),
    /// The probe exceeded its deadline and was terminated (#6956). A
    /// stalled probe established nothing about refs or roots, so the
    /// refusal names `git_invocation_timeout`, never `base_unresolvable`.
    TimedOut {
        operation: String,
        timeout_ms: u128,
        spawned: bool,
    },
    Unanswered,
}

fn classify_git_root_probe(spawn: Result<bool, &str>) -> GitRootProbe {
    match spawn {
        Err(err) if crate::git::is_git_not_found_on_path(err) => GitRootProbe::GitNotFoundOnPath,
        Ok(false) => GitRootProbe::NotAWorkTree,
        Ok(true) | Err(_) => GitRootProbe::Unanswered,
    }
}

/// The command-line remedy for a root outside a Git work tree. `ripr lsp`
/// has no `--root`; [`editor_root_remedies`] swaps it for the editor one.
const CLI_NOT_A_WORK_TREE_REMEDY: &str =
    "Run from inside a repository or pass `--root <path>` to one";
const EDITOR_NOT_A_WORK_TREE_REMEDY: &str =
    "Open a folder inside a Git repository as the editor workspace";
/// The command-line remedy for a bare repository root.
const CLI_BARE_WORK_TREE_REMEDY: &str = "then pass `--root <path>` to that work tree";
const EDITOR_BARE_WORK_TREE_REMEDY: &str = "then open that work tree as the editor workspace";

pub(crate) fn not_a_work_tree_message(root: &Path) -> String {
    // The remedy leads and the root path trails: clients that bound this text
    // (the LSP `window/showMessage` warning keeps 240 characters) then shorten
    // the cause, never the remedy.
    format!(
        "This root is not inside a Git work tree (the analysis did not run). \
         {CLI_NOT_A_WORK_TREE_REMEDY}; `{}` works without Git history. Root: `{}`",
        crate::domain::WHOLE_REPO_PILOT_COMMAND,
        root.display(),
    )
}

/// The language server takes its root from `initialize`, not `--root`
/// (#16964): rewrite this module's root remedies for an editor reader.
/// Other text, including the terminal pilot command, is unchanged.
pub(crate) fn editor_root_remedies(message: &str) -> String {
    message
        .replace(CLI_NOT_A_WORK_TREE_REMEDY, EDITOR_NOT_A_WORK_TREE_REMEDY)
        .replace(CLI_BARE_WORK_TREE_REMEDY, EDITOR_BARE_WORK_TREE_REMEDY)
}

/// The refusal for a bare repository: it is a repository, but it has no
/// checked-out source for the analysis to read, so the next action is a
/// work tree, not "run inside a repository" (#14104). The work-tree route
/// has one owner: bound to the repository, and aware of an empty repository.
pub(crate) fn bare_repository_message(root: &Path) -> String {
    format!(
        "This root is a bare Git repository with no work tree (the analysis did not run). \
         {}, {CLI_BARE_WORK_TREE_REMEDY}. Root: `{}`",
        crate::work_tree_route::bare_root_work_tree_route_or_plain(root),
        root.display(),
    )
}

/// Git says "must be run in a work tree" both for a bare repository and for
/// a non-bare one whose `core.worktree` names a directory it cannot use
/// (#17408). Only the first is fixed by checking out a work tree; the second
/// is a broken setting, so name it. Anything Git does not confirm (a failed
/// probe, no `core.worktree`) keeps the bare-repository message.
pub(crate) fn no_work_tree_message(root: &Path, deadline: Option<Duration>) -> String {
    let probe = |args: &[&str]| {
        crate::git::run_git_output_with_deadline(root, args, deadline)
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    if probe(&["rev-parse", "--is-bare-repository"]).as_deref() == Some("false")
        && let Some(worktree) =
            probe(&["config", "--get", "core.worktree"]).filter(|worktree| !worktree.is_empty())
    {
        return broken_core_worktree_message(root, &worktree);
    }
    bare_repository_message(root)
}

/// The most characters of a repository-supplied `core.worktree` value the
/// message quotes; a longer value is cut with `...`.
const MAX_QUOTED_CORE_WORKTREE_CHARS: usize = 200;

/// The refusal for a non-bare repository whose `core.worktree` setting
/// points at a missing or unusable directory (#17408). The value is
/// repository configuration, so it is quoted on one line and bounded.
pub(crate) fn broken_core_worktree_message(root: &Path, worktree: &str) -> String {
    let mut quoted: String = worktree
        .chars()
        .take(MAX_QUOTED_CORE_WORKTREE_CHARS)
        .collect();
    if worktree.chars().count() > MAX_QUOTED_CORE_WORKTREE_CHARS {
        quoted.push_str("...");
    }
    let root_text = root.to_string_lossy();
    format!(
        "This repository's `core.worktree` setting points at `{}`, which Git cannot use as \
         a work tree, so there is no source to read (the analysis did not run). Fix that \
         path, or remove the setting with `git -C '{}' config --unset core.worktree`, then \
         re-run. Root: `{}`",
        crate::terminal_text::single_line(&quoted),
        crate::terminal_text::single_line(&root_text.replace('\'', "'\\''")),
        root.display(),
    )
}

fn message_for_git_root_probe(probe: GitRootProbe, root: &Path) -> Option<String> {
    match probe {
        GitRootProbe::GitNotFoundOnPath => {
            Some(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.to_string())
        }
        GitRootProbe::NotAWorkTree => Some(not_a_work_tree_message(root)),
        GitRootProbe::DubiousOwnership(message) | GitRootProbe::Unreadable(message) => {
            Some(message)
        }
        GitRootProbe::TimedOut {
            operation,
            timeout_ms,
            spawned,
        } => Some(CoreError::git_invocation_timeout(operation, timeout_ms, spawned).to_string()),
        GitRootProbe::Unanswered => None,
    }
}

/// The cause and repair when Git reports a damaged object store, shared by
/// the committed-diff failure text and the working-tree origin failure
/// (#7076) so both name one repair.
const OBJECT_DAMAGE_REPAIR: &str = "Git reports a damaged object store; run `git fsck`, restore \
    the missing objects (for example `git fetch`), then re-run.";

/// The cause and repair when a partial clone (`--filter=blob:none` and
/// similar) needs objects it never downloaded and Git could not fetch them
/// from the promisor remote, usually because the machine is offline or the
/// remote is unreachable. ripr makes no network requests itself; this is
/// Git's own on-demand fetch. Checked before [`git_stderr_names_object_damage`]:
/// Git's transport text ("Could not read from remote repository") otherwise
/// reads as local object damage, whose `git fsck` repair cannot help.
const PROMISOR_FETCH_REPAIR: &str = "This is a partial clone (for example \
    `--filter=blob:none`): the file contents for this range were never downloaded, and Git \
    could not fetch them from the clone's remote, which is unreachable (offline), refused access, \
    or no longer has them (the analysis did not run; ripr itself makes no network requests). \
    Re-run where Git can reach and authenticate to that remote, or analyze a full clone (in \
    GitHub Actions, remove `filter:` from actions/checkout).";

/// [`PROMISOR_FETCH_REPAIR`] for a transport Git was not allowed to use. ripr
/// limits on-demand fetches to HTTP and SSH (`git::LAZY_FETCH_PROTOCOLS`), and
/// Git's own default refuses `file://` for them, so a remote that `git fetch`
/// reaches fine is refused here (#21185).
const PROMISOR_TRANSPORT_REPAIR: &str = "This is a partial clone (for example \
    `--filter=blob:none`): the file contents for this range were never downloaded, and they \
    are fetched on demand only over HTTP or SSH, not over this remote's transport (the analysis \
    did not run). Download them once with `git fetch --refetch --no-filter origin` (name your \
    remote if it is not `origin`), then re-run, or analyze a full clone.";

/// The repair for a failed on-demand fetch, by the reason Git gave.
fn promisor_fetch_repair(stderr: &str) -> &'static str {
    let refused = stderr.lines().map(str::trim_start).any(|line| {
        line.starts_with("fatal: transport '") && line.trim_end().ends_with("' not allowed")
    });
    if refused {
        PROMISOR_TRANSPORT_REPAIR
    } else {
        PROMISOR_FETCH_REPAIR
    }
}

/// Whether Git's stderr reports a failed on-demand fetch from a partial
/// clone's promisor remote. Git words it `could not fetch <oid> from promisor
/// remote`; anchored to `fatal:`/`error:` lines like the damage markers.
fn git_stderr_names_promisor_fetch_failure(stderr: &str) -> bool {
    stderr
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("fatal:") || line.starts_with("error:"))
        .any(|line| line.contains("from promisor remote"))
}

/// The generic repair when Git failed for a reason that names repository
/// state the user must correct, shared by the ref-probe failure text and the
/// working-tree origin failure (#7076) so both name one repair.
const CORRECT_NAMED_REPOSITORY_FILE_REPAIR: &str = "If Git names a config or ref file, correct or restore it (`.git/config`, `.git/packed-refs`); \
     `git fsck` checks the object store only. Then re-run.";

/// Whether a `fatal:`/`error:` line of Git's stderr reports a damaged object
/// store. Anchored to those lines so a path or branch that merely contains
/// "corrupt" does not read as damage.
fn git_stderr_names_object_damage(stderr: &str) -> bool {
    const MARKERS: [&str; 7] = [
        "unable to read",
        "Could not read",
        "unable to unpack",
        "inflate:",
        "bad object",
        "loose object",
        "object file",
    ];
    stderr
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("fatal:") || line.starts_with("error:"))
        .any(|line| MARKERS.into_iter().any(|marker| line.contains(marker)))
}

/// Whether Git rejected `GIT_CONFIG_*` configuration from the environment.
/// Matched as the diagnostics' own line prefixes: a bad-config line can name a
/// file whose path merely contains `GIT_CONFIG`.
fn git_stderr_rejects_environment_config(stderr: &str) -> bool {
    const PREFIXES: [&str; 3] = [
        "error: bogus count in GIT_CONFIG",
        "error: missing config key GIT_CONFIG",
        "fatal: unable to parse command-line config",
    ];
    stderr
        .lines()
        .map(str::trim_start)
        .any(|line| PREFIXES.into_iter().any(|prefix| line.starts_with(prefix)))
}

/// Git's first `fatal:`/`error:` line, made terminal-safe and bounded: the
/// text can quote repository content (a `packed-refs` line, a config key).
fn git_reason_line(stderr: &[u8]) -> Option<String> {
    let stderr = String::from_utf8_lossy(stderr);
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))?;
    // Escape first, then bound, so the displayed reason is what is limited.
    let escaped = crate::terminal_text::terminal_safe(line.to_string());
    if escaped.chars().count() <= GIT_REASON_MAX_CHARS {
        return Some(escaped);
    }
    let mut bounded: String = escaped.chars().take(GIT_REASON_MAX_CHARS).collect();
    bounded.push('…');
    Some(bounded)
}

/// Displayed length limit for Git's reason line, after escaping.
const GIT_REASON_MAX_CHARS: usize = 300;

/// Git's gitfile format (`setup.c` `read_gitfile_gently`): a trailing
/// newline, then the prefix `gitdir: ` and the remainder as the path.
/// A lone CR before that newline is stripped so a Windows CRLF gitfile
/// parses the same as an LF one. Extra lines stay in the path. Empty
/// targets and a missing space after the colon are invalid gitfiles,
/// not this case (#6911).
fn parse_gitfile_gitdir(contents: &str) -> Option<&str> {
    let body = contents
        .strip_suffix("\r\n")
        .or_else(|| contents.strip_suffix('\n'))?;
    let target = body.strip_prefix("gitdir: ")?;
    if target.is_empty() {
        return None;
    }
    Some(target)
}

/// Follow the gitdir path the way Git does. A dangling symlink and a
/// path blocked by a non-directory component are both a missing gitdir;
/// other filesystem errors stay on the existing fallback.
fn gitdir_target_is_missing(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
        Ok(_) => false,
    }
}

/// A checkout whose `.git` is a gitfile pointing at a vanished gitdir
/// (deleted worktree admin dir, or a submodule whose `.git/modules/<name>`
/// was removed). Detected on disk, not by matching Git's stderr (#6927).
/// A plain directory, an invalid gitfile, and a gitfile whose target still
/// exists keep the work-tree or damaged-repo messages (#6908, #6911).
fn missing_gitdir_target_message(root: &Path) -> Option<String> {
    let gitfile = root.join(".git");
    let meta = std::fs::symlink_metadata(&gitfile).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let contents = std::fs::read_to_string(&gitfile).ok()?;
    let target = parse_gitfile_gitdir(&contents)?;
    // `join` replaces the base when the gitdir is absolute, including a
    // Windows drive-letter spelling, so relative and absolute gitfiles
    // resolve against the gitfile's directory the way Git does.
    let resolved = root.join(target);
    if !gitdir_target_is_missing(&resolved) {
        return None;
    }
    Some(format!(
        "The checkout at `{}` points at a gitdir that is missing (`{}`) (the analysis \
         did not run). Re-add the worktree (`git worktree repair`) or re-init the \
         submodule (`git submodule update --init`), then re-run.",
        crate::terminal_text::terminal_safe(root.display().to_string()),
        crate::terminal_text::terminal_safe(resolved.display().to_string()),
    ))
}

/// The repair message when Git itself failed (exit 128) for a reason that is
/// not an absent ref: a damaged repository answers a ref probe with `fatal:`,
/// where an absent ref answers exit 1 without a message. Without this a
/// corrupt `packed-refs` read as a missing remote, and a bad `.git/config` as
/// "not inside a Git work tree" (#6908).
fn unreadable_repository_message(root: &Path, output: &std::process::Output) -> Option<String> {
    unreadable_repository_message_with_ref_repair(
        root,
        output,
        CORRECT_NAMED_REPOSITORY_FILE_REPAIR,
    )
}

/// When `.git` is present but Git treats the tree as having no repository.
fn present_git_marker_unreadable_message(root: &Path, output: &std::process::Output) -> String {
    let reason = git_reason_line(&output.stderr)
        .unwrap_or_else(|| "Git could not read the repository".to_string());
    format!(
        "A `.git` repository marker is present but Git cannot read the repository at `{}` \
         (the analysis did not run): {reason}. Inspect `.git` (for example `HEAD`, \
         configuration, and ref storage), restore the repository metadata, then re-run.",
        crate::terminal_text::terminal_safe(root.display().to_string())
    )
}

fn unreadable_repository_message_with_ref_repair(
    root: &Path,
    output: &std::process::Output,
    ref_repair: &str,
) -> Option<String> {
    // Disk check first: Git names a missing gitdir as "not a git repository"
    // or "invalid gitfile", which #6911 left on the work-tree message.
    if let Some(message) = missing_gitdir_target_message(root) {
        return Some(message);
    }
    if output.status.code() != Some(128) {
        return None;
    }
    let reason = git_reason_line(&output.stderr)?;
    if git_reason_means_no_repository(&reason) {
        return None;
    }
    // The whole stderr, not the displayed line: an `error:` line about a ref
    // can precede the `fatal:` line that names the object damage.
    let stderr = String::from_utf8_lossy(&output.stderr);
    let repair = if git_stderr_rejects_environment_config(&stderr) {
        // Git rejected configuration inherited from the environment, before
        // reading any repository file.
        "Git rejected configuration from the environment (`GIT_CONFIG_*`); correct or unset \
         it, then re-run."
    } else if git_stderr_names_promisor_fetch_failure(&stderr) {
        promisor_fetch_repair(&stderr)
    } else if git_stderr_names_object_damage(&stderr) {
        "Repair the object store: run `git fsck`, restore the missing objects (for example \
         `git fetch`), then re-run."
    } else {
        ref_repair
    };
    Some(format!(
        "Git could not read the repository at `{}` (the analysis did not run): {reason}. \
         {repair}",
        crate::terminal_text::terminal_safe(root.display().to_string())
    ))
}

/// Whether a failed work-tree probe should name unreadable marker metadata
/// rather than the plain outside-repository message (#22108).
fn stderr_supports_damaged_git_marker_message(stderr: &[u8]) -> bool {
    let Some(reason) = git_reason_line(stderr) else {
        return true;
    };
    if !git_reason_means_no_repository(&reason) {
        return true;
    }
    // Invalid or non-repo gitfiles keep the work-tree refusal; corrupt
    // metadata at a present marker uses Git's parent-walk discovery line.
    reason.contains("(or any of the parent directories)")
}

/// Whether Git's reason line says "no repository here" rather than "a damaged
/// one": the work-tree message already tells the user to run from, or point
/// `--root` at, one. Matched as the diagnostic's own prefix: a bad-config line
/// can name a file whose path happens to contain those words. Newer Git names
/// a gitfile whose existing target is not a repository with "gitfile does not
/// point to a valid repository" where older Git said "not a git repository"
/// (seen on hosted Windows, #9661).
fn git_reason_means_no_repository(reason: &str) -> bool {
    [
        "fatal: not a git repository",
        "fatal: invalid gitfile",
        "fatal: no path in gitfile",
        "fatal: gitfile does not point to a valid repository",
    ]
    .iter()
    .any(|prefix| reason.starts_with(prefix))
}

fn probe_git_root(root: &Path, git_timeout: Option<Duration>) -> GitRootProbe {
    match crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--is-inside-work-tree"],
        git_timeout,
    ) {
        Err(CoreError::GitInvocationTimeout {
            operation,
            timeout_ms,
            spawned,
        }) => GitRootProbe::TimedOut {
            operation,
            timeout_ms,
            spawned,
        },
        Err(err) => classify_git_root_probe(Err(&err.to_string())),
        Ok(output) => {
            let inside =
                output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true";
            if !inside
                && let Some(message) = crate::git::dubious_ownership_message(
                    root,
                    &output.stderr,
                    " (the analysis did not run)",
                )
            {
                return GitRootProbe::DubiousOwnership(message);
            }
            if !inside && let Some(message) = unreadable_repository_message(root, &output) {
                return GitRootProbe::Unreadable(message);
            }
            if !inside
                && !output.status.success()
                && outside_git::enclosing_git_marker_present(root)
                && stderr_supports_damaged_git_marker_message(&output.stderr)
            {
                return GitRootProbe::Unreadable(present_git_marker_unreadable_message(
                    root, &output,
                ));
            }
            classify_git_root_probe(Ok(inside))
        }
    }
}

/// The accurate failure when no base could resolve because `root` is not a Git
/// work tree, or `None` when it is one.
///
/// Every base failure above reads as a ref problem and sends the user to
/// `git fetch` or to a different `--base`. Outside a repository neither repair
/// applies: no ref can resolve there, so `git fetch` fails for the same
/// reason the base did. Only this probe tells the two apart, and it runs on the
/// failure path alone, so the ordinary run still costs one `rev-parse`.
///
/// It is evidence on the same terms as the base probe: `None` when the command
/// could not run at all or never answered (missing git, timeout, or an
/// unanswered probe), because a probe that never established anything may not
/// assert that a directory is not a repository any more than it may assert a
/// ref is absent.
/// `--is-inside-work-tree` prints `true` only inside a work tree, so a run that
/// printed anything else — or failed, which is what it does outside a
/// repository — is the case this names. Missing git is not this message; the
/// omitted-`--base` path reads [`message_for_git_root_probe`] so PATH is named
/// instead of "pass `--base`". A repository Git refuses because another user
/// owns it fails the same way, so that refusal is named with its
/// `safe.directory` repair instead (#4530).
fn not_a_work_tree(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    match probe_git_root(root, git_timeout) {
        GitRootProbe::NotAWorkTree => Some(not_a_work_tree_message(root)),
        GitRootProbe::DubiousOwnership(message) | GitRootProbe::Unreadable(message) => {
            Some(message)
        }
        GitRootProbe::GitNotFoundOnPath
        | GitRootProbe::TimedOut { .. }
        | GitRootProbe::Unanswered => None,
    }
}

/// Resolve the best available base ref for `ripr check` when none was
/// explicitly given by the caller.
///
/// Tries in order, verifying each candidate with `git rev-parse --verify`:
/// 1. `git symbolic-ref --quiet refs/remotes/origin/HEAD` — the remote's own
///    default branch pointer (works for `master`-default, renamed, etc.).
/// 2. `origin/main` — common explicit remote-tracking fallback.
/// 3. `origin/master` — common explicit remote-tracking fallback.
/// 4. `main` — local branch fallback.
/// 5. `master` — local branch fallback.
///
/// Returns `Err` with a named, actionable message when none of the above
/// resolves (e.g. bare repo, no commits, no remote, detached with no
/// branches). The message does NOT claim an empty analysis result — it
/// explicitly says "could not resolve a base (the analysis did not run)".
fn resolve_default_base(root: &Path, git_timeout: Option<Duration>) -> Result<String, String> {
    resolve_default_base_typed(root, git_timeout).map_err(|err| err.to_string())
}

fn resolve_default_base_typed(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    // #17771: `[analysis] base_ref` is the persistent choice of the repository
    // and outranks the automatic search. It never falls through to it: a
    // configured ref that does not resolve is refused with the key named.
    if let Some(configured) =
        crate::config::configured_base_ref(root).map_err(CoreError::base_unresolvable)?
    {
        if default_base_ref_exists(root, &format!("{configured}^{{commit}}"), git_timeout)? {
            return Ok(configured);
        }
        return Err(CoreError::base_unresolvable(
            configured_base_unresolved_message(root, &configured),
        ));
    }

    // Only advance past a higher-priority ref after its probe answers. A
    // deadline cannot establish that a different comparison base is correct.
    if let Some(output) = default_base_probe(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        git_timeout,
    )? {
        let head = String::from_utf8_lossy(&output.stdout);
        if let Some(candidate) = head.trim().strip_prefix("refs/remotes/")
            && default_base_ref_exists(root, candidate, git_timeout)?
        {
            return Ok(candidate.to_string());
        }
    }

    // Steps 2-5: explicit fallbacks verified with rev-parse.
    for candidate in &["origin/main", "origin/master", "main", "master"] {
        if default_base_ref_exists(root, candidate, git_timeout)? {
            return Ok((*candidate).to_string());
        }
    }

    // Fail closed: nothing resolves — emit a named, actionable message.
    // This is distinct from "analyzed and found nothing": the analysis did
    // not run because there was no base to diff against.
    Err(CoreError::base_unresolvable(format!(
        "could not resolve a default base (no origin/main, origin/master, or local main/master \
         found).{} Pass `--base <ref>` to diff against a specific ref, set `analysis.base_ref` under \
         `[analysis]` in ripr.toml to keep one, or run `{}` for whole-repository exploration.",
        default_base_failure_context(root, git_timeout),
        crate::domain::WHOLE_REPO_PILOT_COMMAND,
    )))
}

/// The refusal for a configured `analysis.base_ref` that names no commit
/// here (#17771). Names the key and file, and gives literal next steps. The
/// fetch command is offered only for a plain branch spelling, so the advice
/// never carries shell metacharacters.
fn configured_base_unresolved_message(root: &Path, configured: &str) -> String {
    let git = base_advice::git_in_root_prefix(root);
    let qualified = configured.strip_prefix("origin/");
    let branch = qualified.unwrap_or(configured);
    let plain = !branch.is_empty()
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'));
    // A plain `git fetch origin <b>` only writes FETCH_HEAD in a single-branch
    // clone, so every advised fetch names its destination explicitly.
    let fetch = if !plain {
        String::new()
    } else if qualified.is_some() {
        format!(
            "Run `{git}fetch origin refs/heads/{branch}:refs/remotes/origin/{branch}` to fetch it, or "
        )
    } else if branch.contains('/') {
        // `upstream/main` or `refs/heads/x` is not a branch on `origin`;
        // a guessed fetch would be wrong advice.
        String::new()
    } else {
        format!(
            "Run `{git}fetch origin refs/heads/{branch}:refs/heads/{branch}` to create a local \
             `{branch}` branch, or set `analysis.base_ref = \"origin/{branch}\"` after \
             `{git}fetch origin refs/heads/{branch}:refs/remotes/origin/{branch}`, or "
        )
    };
    format!(
        "could not resolve `analysis.base_ref = \"{}\"` from ripr.toml to a commit \
         (the analysis did not run). {fetch}correct `analysis.base_ref` in ripr.toml to a ref \
         this repository has (`git branch --all` lists them), or remove the key. Pass \
         `--base <ref>` to override it for one run.",
        crate::terminal_text::terminal_safe(configured.to_string())
    )
}

/// The check-time default-base failure, for doctor: `Some(message)` when a
/// bare `ripr check` here would stop because no default base resolves (a
/// shallow CI checkout that fetched only its own commit, a repository whose
/// default branch is neither `main` nor `master` and has no `origin/HEAD`).
/// The message is the one `ripr check` prints, from the same candidate
/// search, so doctor can never name a different base than the loader uses.
///
/// Callers establish first that `HEAD` resolves. An unanswered candidate
/// probe still names its timeout; it cannot certify a different base.
pub(crate) fn default_base_unresolved_message(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Option<String> {
    resolve_default_base(root, git_timeout).err()
}

/// Check only fetched history and preserve the loader's repair for Git's
/// quiet exit 1. Other failures do not establish unrelated histories.
pub(crate) fn doctor_base_history(
    root: &Path,
    base: &str,
    timeout: Option<Duration>,
) -> Result<(), CoreError> {
    let output = crate::git::local_merge_base(root, base, timeout)?;
    if output.status.success() && !output.stdout.trim_ascii().is_empty() {
        return Ok(());
    }
    if output.status.code() == Some(1)
        && output.stdout.trim_ascii().is_empty()
        && output.stderr.trim_ascii().is_empty()
    {
        let (diagnosis, _) = no_merge_base_diagnosis(root, base, "HEAD", timeout);
        return Err(CoreError::message(format!(
            "Default base `{base}` has no merge base with HEAD. {diagnosis}"
        )));
    }
    let reason =
        git_reason_line(&output.stderr).unwrap_or_else(|| "Git did not return a merge base".into());
    Err(CoreError::message(format!(
        "Could not verify history between `{base}` and HEAD: {reason}"
    )))
}

/// A quiet failed HEAD lookup is not enough to establish an unborn branch:
/// loose-ref damage and inaccessible ref targets can also return silent exit 1.
/// Git's recursive symbolic lookup distinguishes those without assuming a ref
/// storage layout (including linked worktrees and reftable).
pub(crate) enum HeadRefState {
    Resolved,
    Unborn,
    Unreadable(String),
    Unknown,
}

fn classify_failed_head(
    root: &Path,
    head: &std::process::Output,
    git_timeout: Option<Duration>,
) -> HeadRefState {
    if let Some(message) = unreadable_repository_message(root, head) {
        return HeadRefState::Unreadable(message);
    }
    if head.status.code() != Some(1) || !head.stdout.is_empty() || !head.stderr.is_empty() {
        return HeadRefState::Unknown;
    }
    let Ok(symbolic) = crate::git::run_git_output_with_deadline(
        root,
        &["symbolic-ref", "--quiet", "HEAD"],
        git_timeout,
    ) else {
        return HeadRefState::Unknown;
    };
    if symbolic.status.success()
        && symbolic.stderr.is_empty()
        && symbolic.stdout.starts_with(b"refs/heads/")
        && symbolic.stdout.len() > b"refs/heads/\n".len()
    {
        return HeadRefState::Unborn;
    }
    const HEAD_REF_REPAIR: &str = "Inspect `HEAD` and the ref it names with `git symbolic-ref HEAD`; \
        correct or restore the ref metadata and its read access, then re-run.";
    match unreadable_repository_message_with_ref_repair(root, &symbolic, HEAD_REF_REPAIR) {
        Some(message) => HeadRefState::Unreadable(message),
        None => HeadRefState::Unknown,
    }
}

/// Shared HEAD diagnosis for default-base failures and doctor. A failed or
/// unanswered lookup cannot by itself justify the first-commit recovery.
pub(crate) fn probe_head_ref_state(root: &Path, git_timeout: Option<Duration>) -> HeadRefState {
    let Ok(head) = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        git_timeout,
    ) else {
        return HeadRefState::Unknown;
    };
    if head.status.success() {
        return HeadRefState::Resolved;
    }
    classify_failed_head(root, &head, git_timeout)
}

/// The repair message when Git establishes unreadable HEAD metadata.
fn damaged_head_message(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    match probe_head_ref_state(root, git_timeout) {
        HeadRefState::Unreadable(message) => Some(message),
        HeadRefState::Resolved | HeadRefState::Unborn | HeadRefState::Unknown => None,
    }
}

/// True when `HEAD~1` resolves to a commit in `root`.
fn head_parent_commit_resolves(root: &Path, git_timeout: Option<Duration>) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD~1^{commit}"],
        git_timeout,
    )
    .is_ok_and(|output| output.status.success())
}

/// The shared first-commit route for an unborn `HEAD`, bound to `root`.
fn unborn_route(root: &Path) -> String {
    use crate::agent::loop_commands::{bound_root, shell_arg};
    crate::domain::unborn_first_commit_route(&crate::domain::unborn_first_commit_check_command(
        &shell_arg(&bound_root(&root.to_string_lossy())),
    ))
}

/// The branches `ripr check` can suggest when no default base resolves.
struct BaseBranches {
    /// The checked-out branch, empty on a detached `HEAD`.
    current: Vec<String>,
    /// Other branches sharing history with `HEAD`, likeliest first, up to
    /// the caller's cap.
    related: Vec<String>,
    /// Probed branches with no merge base with `HEAD`.
    unrelated: Vec<String>,
    /// False when more branches exist than the bounded probe covers.
    all_checked: bool,
    /// False when any probe of the search got no answer from Git, so the
    /// lists may be missing branches. The refusal text does not read it.
    answered: bool,
}

/// Branches offered by `ripr check`'s refusal.
const REFUSAL_BRANCH_CAP: usize = 5;

/// Branches whose merge base with `HEAD` is probed.
const MERGE_BASE_PROBE_CAP: usize = 64;

/// Git gave no answer: a spawn or wait failure, a deadline, cancellation or
/// a signal. A non-zero exit is an answer.
#[derive(Debug)]
struct Unanswered;

fn probe_git(
    root: &Path,
    args: &[&str],
    git_timeout: Option<Duration>,
) -> Result<std::process::Output, Unanswered> {
    match crate::git::run_git_output_with_deadline(root, args, git_timeout) {
        Ok(output) if output.status.code().is_some() => Ok(output),
        Ok(_) | Err(_) => Err(Unanswered),
    }
}

/// Local and remote-tracking branch names offered for a base, excluding the
/// checkout branch and sorted likeliest-first.
struct BranchNameListing {
    current: Vec<String>,
    others: Vec<String>,
    answered: bool,
}

fn list_branch_names(root: &Path, git_timeout: Option<Duration>) -> BranchNameListing {
    let answered = std::cell::Cell::new(true);
    let probe = |args: &[&str]| {
        let output = probe_git(root, args, git_timeout);
        if output.is_err() {
            answered.set(false);
        }
        output.ok()
    };
    let git_lines = |args: &[&str]| -> Vec<String> {
        probe(args)
            .filter(|output| output.status.success())
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let current = git_lines(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let refs = git_lines(&[
        "for-each-ref",
        "--format=%(refname) %(symref)",
        "refs/heads",
        "refs/remotes",
    ]);
    let short_branch = |name: &str| {
        name.strip_prefix("refs/heads/")
            .or_else(|| name.strip_prefix("refs/remotes/"))
            .map(str::to_string)
    };
    // A remote's `HEAD` names that remote's default branch (`upstream/HEAD`
    // -> `upstream/main` when the clone's remote is not called `origin`).
    let remote_defaults = refs
        .iter()
        .filter_map(|line| line.split_once(' '))
        .filter(|(name, _)| name.ends_with("/HEAD"))
        .filter_map(|(_, target)| short_branch(target))
        .collect::<Vec<_>>();
    // A conventional default branch: a local `main`/`master`, or a remote's
    // `main`/`master` (the branch after the remote name). A name that only
    // ends in `/main`, such as a local `feature/main`, is not one.
    let is_default_named = |refname: &str| {
        let branch = refname.strip_prefix("refs/heads/").or_else(|| {
            refname
                .strip_prefix("refs/remotes/")
                .and_then(|rest| rest.split_once('/'))
                .map(|(_, branch)| branch)
        });
        matches!(branch, Some("main" | "master"))
    };
    let mut others = refs
        .iter()
        .map(|line| line.split_once(' ').map_or(line.as_str(), |(name, _)| name))
        // Full ref names, shortened here: `%(refname:short)` abbreviates any
        // remote's `HEAD` pointer to the bare remote name, which is no branch.
        .filter(|name| !name.ends_with("/HEAD"))
        .filter_map(|refname| short_branch(refname).map(|name| (name, is_default_named(refname))))
        // The current branch cannot be its own base.
        .filter(|(name, _)| !current.contains(name))
        .collect::<Vec<_>>();
    // Offer the likeliest base first: a remote's default branch, then a
    // `main`/`master`, then the rest in ref order. Alphabetical order alone
    // made `upstream/base` the example ahead of `upstream/main`.
    others.sort_by_key(|(name, default_named)| {
        if remote_defaults.contains(name) {
            0
        } else if *default_named {
            1
        } else {
            2
        }
    });
    let others = others.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    BranchNameListing {
        current,
        others,
        answered: answered.get(),
    }
}

/// Short branch names that collide with a local tag ref. Git reads a tag
/// before a branch of the same spelling.
fn tag_short_names(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<HashSet<String>, Unanswered> {
    let output = probe_git(
        root,
        &["for-each-ref", "--format=%(refname)", "refs/tags"],
        git_timeout,
    )?;
    if !output.status.success() {
        return Ok(HashSet::new());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().strip_prefix("refs/tags/").map(str::to_string))
        .collect())
}

/// The one branch search behind both the check-time refusal and doctor's
/// recommended first command.
fn base_branches(root: &Path, git_timeout: Option<Duration>, related_cap: usize) -> BaseBranches {
    let BranchNameListing {
        current,
        others,
        answered,
    } = list_branch_names(root, git_timeout);
    let answered = std::cell::Cell::new(answered);
    let probe = |args: &[&str]| {
        let output = probe_git(root, args, git_timeout);
        if output.is_err() {
            answered.set(false);
        }
        output.ok()
    };
    // `base...HEAD` needs a merge base, so only a branch that shares history
    // with HEAD is offered as a working `--base`. The probe is bounded; past
    // the cap, "no branch shares history" would be unproven, so it stays
    // unsaid.
    let all_checked = others.len() <= MERGE_BASE_PROBE_CAP;
    let mut related = Vec::new();
    let mut unrelated = Vec::new();
    for name in others.into_iter().take(MERGE_BASE_PROBE_CAP) {
        let shares_history = probe(&["merge-base", name.as_str(), "HEAD"])
            .is_some_and(|output| output.status.success());
        if shares_history {
            related.push(name);
            if related.len() == related_cap {
                break;
            }
        } else {
            unrelated.push(name);
        }
    }
    BaseBranches {
        current,
        related,
        unrelated,
        all_checked,
        answered: answered.get(),
    }
}

/// What can be run next when no default base resolves (#17363 item 10), so
/// a recommendation never carries a placeholder base.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum NoDefaultBaseStep {
    /// Another branch shares history with `HEAD` and lacks `commits` of it:
    /// the current branch's upstream, else the closest such branch.
    OtherBranch { name: String, commits: u64 },
    /// No such branch; `HEAD` has a parent commit.
    LastCommit,
    /// `HEAD` is the first commit: only uncommitted edits can be compared.
    FirstCommit,
    /// The base branch was not fetched into this shallow clone.
    ShallowClone,
    /// `analysis.base_ref` is set; the repair is to the configuration.
    ConfiguredBase,
    /// Git did not answer, so no command is established.
    Unknown,
}

/// The branch to compare `HEAD` with, and how many commits of `HEAD` it
/// lacks. A branch lacking none contains `HEAD`, so `name...HEAD` is empty and
/// it is no first command even though `ripr check` accepts it.
///
/// The current branch's upstream wins when it qualifies. Otherwise the
/// candidate lacking the fewest commits wins, ties kept in candidate order:
/// a long-merged leftover branch loses to any closer one. When the closest
/// branch is several commits back it is still the answer, since comparing with
/// a branch is what `ripr check` does with a default base; doctor says how
/// many commits that covers. An unanswered probe is an error, never a missing
/// candidate.
fn base_branch_for_head(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<Option<(String, u64)>, Unanswered> {
    let git_line = |args: &[&str]| -> Result<Option<String>, Unanswered> {
        let output = probe_git(root, args, git_timeout)?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string()))
    };
    let commits_lacking = |name: &str| -> Result<Option<u64>, Unanswered> {
        Ok(
            git_line(&["rev-list", "--count", &format!("{name}..HEAD")])?
                .and_then(|count| count.parse().ok())
                .filter(|commits| *commits > 0),
        )
    };
    // Exits non-zero with no upstream or a detached `HEAD`.
    if let Some(upstream) = git_line(&["rev-parse", "--abbrev-ref", "@{upstream}"])?
        && git_line(&["merge-base", &upstream, "HEAD"])?.is_some()
        && let Some(commits) = commits_lacking(&upstream)?
    {
        return Ok(Some((upstream, commits)));
    }
    // Every probed branch is a candidate: the refusal's short list is in ref
    // order, which would hide a closer branch behind older ones.
    let tag_names = tag_short_names(root, git_timeout)?;
    let branches = list_branch_names(root, git_timeout);
    if !branches.answered {
        return Err(Unanswered);
    }
    let mut closest: Option<(String, u64)> = None;
    for name in branches.others.into_iter().take(MERGE_BASE_PROBE_CAP) {
        // Git reads a short name as the tag before the branch, so a branch
        // that shares its name with a tag would be counted, and recommended,
        // as the tag's commit. Such a name is never offered.
        // Only tags are covered: a name shadowed by another `refs/` namespace
        // (`refs/notes/..`) is still read by its short spelling.
        if tag_names.contains(&name) {
            continue;
        }
        if git_line(&["merge-base", &name, "HEAD"])?.is_none() {
            continue;
        }
        let Some(commits) = commits_lacking(&name)? else {
            continue;
        };
        if closest.as_ref().is_none_or(|(_, best)| commits < *best) {
            closest = Some((name, commits));
            // One commit is the minimum positive distance; no later branch can
            // improve it, and an equal distance keeps the earlier candidate.
            if commits == 1 {
                break;
            }
        }
    }
    Ok(closest)
}

/// Classify the next step from the same facts `ripr check`'s refusal reports.
pub(crate) fn no_default_base_step(
    root: &Path,
    git_timeout: Option<Duration>,
) -> NoDefaultBaseStep {
    if !matches!(
        probe_head_ref_state(root, git_timeout),
        HeadRefState::Resolved
    ) {
        return NoDefaultBaseStep::Unknown;
    }
    if !matches!(crate::config::configured_base_ref(root), Ok(None)) {
        return NoDefaultBaseStep::ConfiguredBase;
    }
    match shallow_probe(root, git_timeout) {
        Ok(true) => return NoDefaultBaseStep::ShallowClone,
        Ok(false) => {}
        Err(Unanswered) => return NoDefaultBaseStep::Unknown,
    }
    match base_branch_for_head(root, git_timeout) {
        Ok(Some((name, commits))) => return NoDefaultBaseStep::OtherBranch { name, commits },
        Ok(None) => {}
        Err(Unanswered) => return NoDefaultBaseStep::Unknown,
    }
    // `--verify --quiet` exits 1 for a parent that does not exist; only that
    // answer establishes a first commit.
    match crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD~1^{commit}"],
        git_timeout,
    ) {
        Ok(output) if output.status.success() => NoDefaultBaseStep::LastCommit,
        Ok(output) if output.status.code() == Some(1) => NoDefaultBaseStep::FirstCommit,
        Ok(_) | Err(_) => NoDefaultBaseStep::Unknown,
    }
}

/// Repository facts that explain why no default base resolved and which
/// `--base` would work: an unborn HEAD has nothing to diff, a shallow CI
/// checkout never fetched its base branch, and a repository whose default
/// branch is not `main`/`master` (`trunk`, `develop`) names its branches.
/// Empty when none applies or Git cannot answer.
fn default_base_failure_context(root: &Path, git_timeout: Option<Duration>) -> String {
    match probe_head_ref_state(root, git_timeout) {
        HeadRefState::Unreadable(message) => return format!(" {message}"),
        HeadRefState::Unborn => {
            return format!(
                " This repository has no commits yet; {}.",
                unborn_route(root)
            );
        }
        HeadRefState::Unknown => return String::new(),
        HeadRefState::Resolved => {}
    }
    let single_branch = origin_tracks_a_single_branch(root, git_timeout);
    if is_shallow_repository(root, git_timeout) {
        if single_branch {
            // `git clone --depth N` is single-branch: `--unshallow` deepens
            // the one tracked branch and fetches no base branch at all.
            return format!(
                " This is a shallow clone that tracks a single branch, so it never fetched a \
                 base branch; widen it with `{WIDEN_ORIGIN_COMMAND}`, then fetch with \
                 `git fetch --unshallow origin`."
            );
        }
        return " This is a shallow clone that did not fetch a base branch; fetch it with \
                `git fetch --unshallow origin` (in GitHub Actions, set `fetch-depth: 0` on \
                actions/checkout)."
            .to_string();
    }
    // A full single-branch clone has the same hole: the base branch was
    // never fetched, and the branches listed below are only this one.
    let single_branch_note = if single_branch {
        format!(
            " This clone tracks a single branch; fetch the others with \
             `{WIDEN_ORIGIN_COMMAND}` and `git fetch origin`."
        )
    } else {
        String::new()
    };
    let BaseBranches {
        current,
        related,
        unrelated,
        all_checked,
        answered,
    } = base_branches(root, git_timeout, REFUSAL_BRANCH_CAP);
    let listed = |names: &[String]| {
        names
            .iter()
            .take(5)
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let branch_context = if !answered {
        String::new()
    } else {
        match (related.first(), unrelated.is_empty(), current.first()) {
            (Some(first), _, _) => format!(
                " Other branches here: {}; for example `--base {first}`.",
                listed(&related)
            ),
            (None, false, _) if all_checked => {
                let parent_recovery = if head_parent_commit_resolves(root, git_timeout) {
                    ", or use `--base HEAD~1` for the last commit"
                } else {
                    ""
                };
                format!(
                    " No other branch here shares history with HEAD ({}), so none can be a base; \
                 fetch the branch this work started from{parent_recovery}.",
                    listed(&unrelated)
                )
            }
            (None, true, Some(only)) => {
                if head_parent_commit_resolves(root, git_timeout) {
                    format!(
                        " `{only}` is the only branch, so there is no separate base to compare; use \
                     `--base HEAD~1` for the last commit or `--base HEAD --worktree` for \
                     uncommitted edits."
                    )
                } else {
                    format!(
                        " `{only}` is the only branch, so there is no separate base to compare; use \
                     `--base HEAD --worktree` for uncommitted edits."
                    )
                }
            }
            (None, false, _) | (None, true, None) => String::new(),
        }
    };
    let set_head_note = if origin_lacks_head_pointer(root, git_timeout) {
        " `git fetch origin` followed by `git remote set-head origin --auto` records the \
         remote's default branch as `origin/HEAD`, which a bare check then uses."
    } else {
        ""
    };
    format!("{single_branch_note}{branch_context}{set_head_note}")
}

/// True when an `origin` remote exists but `refs/remotes/origin/HEAD` does
/// not: a repository set up with `git remote add` + `git fetch` never gets the
/// pointer `git clone` writes, so a default branch like `trunk` stays
/// unresolved for a hook that cannot pass `--base`. `git remote set-head
/// origin --auto` creates it once the default branch's tracking ref exists,
/// hence the `git fetch origin` before it. False when there is no `origin` or
/// Git cannot answer, so the advice is only given where it can apply.
pub(crate) fn origin_lacks_head_pointer(root: &Path, git_timeout: Option<Duration>) -> bool {
    let succeeds = |args: &[&str]| {
        crate::git::run_git_output_with_deadline(root, args, git_timeout)
            .ok()
            .map(|output| output.status.success())
    };
    succeeds(&["remote", "get-url", "origin"]) == Some(true)
        && (succeeds(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]) == Some(false)
            || crate::git::run_git_output_with_deadline(
                root,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    "refs/remotes/origin/HEAD",
                ],
                git_timeout,
            )
            .is_ok_and(|output| output.status.code() == Some(1)))
}

/// Widens a single-branch clone so a fetch brings every branch of `origin`.
/// Double quotes keep the `*` literal in Bash, PowerShell and cmd alike.
const WIDEN_ORIGIN_COMMAND: &str = "git remote set-branches origin \"*\"";

/// True when `origin` is configured to fetch named branches only, which is
/// what `git clone --single-branch` (implied by `--depth`) writes. A fetch
/// or `--unshallow` there never creates another branch's `origin/<name>`,
/// so advice to "fetch the base" needs the widening step first. False when
/// there is no `origin`, when any refspec carries a wildcard, or when Git
/// cannot answer: the note is added only on an established single-branch
/// configuration.
fn origin_tracks_a_single_branch(root: &Path, git_timeout: Option<Duration>) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        &["config", "--get-all", "remote.origin.fetch"],
        git_timeout,
    )
    .is_ok_and(|output| {
        let refspecs = String::from_utf8_lossy(&output.stdout);
        let mut lines = refspecs
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .peekable();
        output.status.success() && lines.peek().is_some() && lines.all(|line| !line.contains('*'))
    })
}

/// Resolve the diff loader's default base for `root` together with the
/// commit it currently points at, in one authority call.
///
/// This is the export for consumers that need the loader's default-base
/// decision *and* its commit identity without re-running the candidate
/// search — the LSP refresh Git-input record (#2261, RIPR-SPEC-0142
/// amendment) resolves the default base once per refresh through this helper
/// so default-base workspaces dedup on the same commit authority as the
/// explicit-base path. Returns `(effective base ref, resolved commit)`, or
/// the same named, actionable error as the default-base candidate search
/// when nothing resolves; an unresolvable workspace is never fabricated
/// into an empty commit identity.
pub fn resolve_default_base_commit(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<(String, String), String> {
    let base = resolve_default_base(root, git_timeout)?;
    let commit = resolve_base_commit(root, Some(&base), git_timeout).ok_or_else(|| {
        format!(
            "could not resolve a commit for the default base {base} (the analysis did not run). \
             Pass `--base <ref>` to diff against a specific ref."
        )
    })?;
    Ok((base, commit))
}

/// Propagate the original deadline evidence. Genuine absent refs still
/// fall through, and non-timeout launch errors retain the root diagnostics
/// produced by the caller (e.g. Git missing from PATH).
fn default_base_probe(
    root: &Path,
    args: &[&str],
    git_timeout: Option<Duration>,
) -> Result<Option<std::process::Output>, CoreError> {
    match crate::git::run_git_output_with_deadline(root, args, git_timeout) {
        Ok(output) if output.status.success() => Ok(Some(output)),
        Err(err) if err.is_git_invocation_timeout() => Err(err),
        _ => Ok(None),
    }
}

fn default_base_ref_exists(
    root: &Path,
    refname: &str,
    git_timeout: Option<Duration>,
) -> Result<bool, CoreError> {
    Ok(default_base_probe(
        root,
        &["rev-parse", "--verify", "--quiet", refname],
        git_timeout,
    )?
    .is_some())
}

fn git_ref_output(
    root: &Path,
    refname: &str,
    git_timeout: Option<Duration>,
) -> Option<std::process::Output> {
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", refname],
        git_timeout,
    )
    .ok()
}

/// Resolve a requested base to the commit that the next analysis will use.
///
/// Tracking the commit rather than only the ref name keeps moving refs such as
/// `origin/main` from being mistaken for the same analysis input after they
/// advance. An unresolved ref remains `None`; the analysis path will report
/// the named base failure instead of manufacturing a commit identity.
pub fn resolve_base_commit(
    root: &Path,
    base: Option<&str>,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let base = base.filter(|base| !base.starts_with('-'))?;
    let commit = format!("{base}^{{commit}}");
    let output = git_ref_output(root, &commit, git_timeout)?;
    if !output.status.success() {
        return None;
    }
    let commit = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!commit.is_empty()).then_some(commit)
}

/// #13644 / #14423: the one git-identity rule for "this empty range is the
/// checked-out base branch compared with itself, and `--base HEAD~1` names
/// the last commit". True when HEAD is on a branch, `base` resolves to HEAD's
/// own commit, `HEAD~1` resolves, and `base` names that branch, either as
/// `<branch>` or, in a clone, as `origin/<branch>` when the branch is a
/// conventional default or no other base candidate exists (#7644: a
/// feature-branch clone whose `origin/HEAD` tracks the feature branch has its
/// real base elsewhere). The bare human check's last-commit rescope and the
/// machine formats' last-commit route both read this decision.
pub fn base_is_checked_out_head_with_parent(
    root: &Path,
    base: &str,
    git_timeout: Option<Duration>,
) -> bool {
    base_names_checked_out_head(root, base, git_timeout, true)
}

/// The same rule as [`base_is_checked_out_head_with_parent`] without the
/// `HEAD~1` requirement: whether the empty range is the checked-out base
/// branch compared with itself, so the human Start-here line can say "you are
/// on the comparison base" for a root commit too (#15326).
pub(crate) fn base_is_checked_out_head(
    root: &Path,
    base: &str,
    git_timeout: Option<Duration>,
) -> bool {
    base_names_checked_out_head(root, base, git_timeout, false)
}

fn base_names_checked_out_head(
    root: &Path,
    base: &str,
    git_timeout: Option<Duration>,
    require_parent: bool,
) -> bool {
    let git = |args: &[&str]| {
        crate::git::run_git_output_with_deadline(
            root,
            args,
            // `--git-timeout` bounds these probes like any other git call.
            Some(git_timeout.unwrap_or(Duration::from_secs(5))),
        )
        .ok()
        .filter(|out| out.status.success())
    };
    let Some(branch) = git(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    else {
        return false;
    };
    let commit = |rev: &str| {
        git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    // Both spellings below require the base to name HEAD's own commit: an
    // empty range by construction, not a branch that is merely behind.
    let same_commit = commit(base).is_some_and(|base_commit| commit("HEAD") == Some(base_commit));
    if !same_commit || (require_parent && commit("HEAD~1").is_none()) {
        return false;
    }
    if base == branch {
        return true;
    }
    // A clone resolves the default base to `origin/<branch>` while HEAD is
    // `<branch>`. That is also the shape of a feature-branch clone whose
    // `origin/HEAD` tracks the feature branch, where the real base is
    // elsewhere and the existing hedge names it (#7644); only narrow to the
    // last commit when the branch is a conventional default or no other base
    // candidate exists (a full clone of `main` usually carries other remote
    // branches, which must not disable the fallback).
    base.strip_prefix("origin/") == Some(branch.as_str())
        && (matches!(branch.as_str(), "main" | "master")
            || another_base_candidate(root, git_timeout).is_none())
}

/// Whether some branch other than the current one could serve as a
/// `--base`: a local or remote-tracking branch (never a remote's `HEAD`
/// pointer) for which `<branch>...HEAD` actually contains changed files.
/// An alias at `HEAD`'s own commit (a fresh clone's `origin/<branch>` next
/// to `<branch>`, or a `git branch` copy) is not a candidate, and neither
/// is a branch whose resulting tree matches `HEAD`'s despite distinct
/// commits: advising either would reproduce the empty result. Bounded like
/// the default-base failure context; any Git failure answers `None`, so
/// callers never advise a `--base` repair that this probe could not
/// support (#7644).
/// The branch with the smallest root-scoped changed-line count whose
/// Rust lines stay within the changed-line guard and whose admitted
/// enabled-preview-language lines stay within those languages' budgets,
/// named as a usable `--base` value (`main`, `origin/main`); ref order
/// breaks ties. A branch whose diff exceeds the Rust, Python, or TypeScript
/// changed-line limit is not a candidate (#9013, #10821). Since #13641 such
/// a diff is no longer refused — it runs as a `limited_partial_scope`
/// partition — so this screen is deliberately conservative: the advice names
/// only a base whose run would be analyzed in full. Callers that advise a
/// `--base` repair must name this probed ref, never a hardcoded example, and
/// must not name the base already in use.
pub fn another_base_candidate(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    // #9013 / #10821: a candidate is only advice ripr can stand behind
    // when the advised run would itself be analyzed (in full scope, #13641:
    // an over-limit diff now degrades to a partial run). An unreadable or
    // invalid line guard — Rust always, and each enabled preview language
    // — yields no advice rather than advice the guard would refuse.
    let rust_line_limit = crate::analysis::language::diff_changed_rust_line_limit().ok()?;
    let file_limit = super::parse::diff_file_limit_from_env();
    let language_config = crate::config::load_for_root(root).ok()?.languages;
    let python_line_limit = if language_config.enabled.contains(&LanguageId::Python) {
        super::super::pipeline::diff_changed_python_line_limit().ok()?
    } else {
        0
    };
    let typescript_line_limit = if language_config.enabled.contains(&LanguageId::TypeScript)
        || language_config.enabled.contains(&LanguageId::JavaScript)
    {
        super::super::pipeline::diff_changed_typescript_line_limit().ok()?
    } else {
        0
    };
    another_base_candidate_with_limits(
        root,
        git_timeout,
        AnotherBaseCandidateLimits {
            rust_line_limit,
            python_line_limit,
            typescript_line_limit,
            file_limit,
            language_config: &language_config,
        },
    )
}

/// Explicit budgets for [`another_base_candidate_with_limits`]. Tests pass
/// values directly so they do not mutate process environment.
struct AnotherBaseCandidateLimits<'a> {
    rust_line_limit: usize,
    python_line_limit: usize,
    typescript_line_limit: usize,
    file_limit: usize,
    language_config: &'a crate::config::LanguagesConfig,
}

fn another_base_candidate_with_limits(
    root: &Path,
    git_timeout: Option<Duration>,
    limits: AnotherBaseCandidateLimits<'_>,
) -> Option<String> {
    let git_lines = |args: &[&str]| -> Vec<String> {
        crate::git::run_git_output_with_deadline(root, args, git_timeout)
            .ok()
            .filter(|output| output.status.success())
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let current = git_lines(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let others = git_lines(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/heads",
        "refs/remotes",
    ])
    .into_iter()
    .filter(|name| !name.ends_with("/HEAD"))
    .filter_map(|name| {
        name.strip_prefix("refs/heads/")
            .or_else(|| name.strip_prefix("refs/remotes/"))
            .map(str::to_string)
    })
    .filter(|name| !current.contains(name));
    let head_commit = resolve_base_commit(root, Some("HEAD"), git_timeout)?;
    const MERGE_BASE_PROBE_CAP: usize = 64;
    let python_enabled = limits.language_config.enabled.contains(&LanguageId::Python);
    let typescript_enabled = limits
        .language_config
        .enabled
        .contains(&LanguageId::TypeScript)
        || limits
            .language_config
            .enabled
            .contains(&LanguageId::JavaScript);
    let mut best: Option<(bool, usize, String)> = None;
    for name in others.take(MERGE_BASE_PROBE_CAP) {
        let merge_base_differs = crate::git::run_git_output_with_deadline(
            root,
            &["merge-base", name.as_str(), "HEAD"],
            git_timeout,
        )
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| {
            String::from_utf8_lossy(&output.stdout).trim() != head_commit.as_str()
        });
        if !merge_base_differs {
            continue;
        }
        // A distinct historical range can still restore the merge-base
        // tree; only a non-empty three-dot diff makes the advice useful.
        // `--relative` scopes that diff to `root` like the analysis
        // loader, so a branch differing only outside the analyzed root
        // does not count.
        let numstat = crate::git::run_git_output_with_deadline(
            root,
            &[
                // Pin quoting like the analysis loader (#3601): ambient
                // `quotePath=false` would emit raw non-UTF-8 bytes that
                // the lossy decode below collapses, and the default-true
                // C-quoted form must decode to the same native identity
                // `language_admits_changed_path` compares against
                // `handwritten_files` (#10821 Devin review).
                "-c",
                "core.quotePath=true",
                "diff",
                "--relative",
                crate::git::SUBMODULE_POINTERS_ONLY,
                "--numstat",
                &format!("{name}...HEAD"),
                "--",
            ],
            git_timeout,
        );
        let Ok(output) = numstat else { continue };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() {
            continue;
        }
        let mut total_lines = 0usize;
        let mut rust_lines = 0usize;
        let mut python_lines = 0usize;
        let mut typescript_lines = 0usize;
        let mut changed_files = 0usize;
        for line in text.lines() {
            let mut fields = line.split('\t');
            let (Some(added), Some(deleted), Some(path)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            changed_files = changed_files.saturating_add(1);
            let changed = added
                .parse::<usize>()
                .unwrap_or(0)
                .saturating_add(deleted.parse::<usize>().unwrap_or(0));
            total_lines = total_lines.saturating_add(changed);
            let dest_path = native_numstat_dest(path);
            if dest_path.extension().is_some_and(|ext| ext == "rs") {
                rust_lines = rust_lines.saturating_add(changed);
            }
            if python_enabled
                && super::super::pipeline::language_admits_changed_path(
                    &dest_path,
                    LanguageId::Python,
                    limits.language_config,
                )
            {
                python_lines = python_lines.saturating_add(changed);
            }
            if typescript_enabled
                && super::super::pipeline::language_admits_changed_path(
                    &dest_path,
                    LanguageId::TypeScript,
                    limits.language_config,
                )
            {
                typescript_lines = typescript_lines.saturating_add(changed);
            }
        }
        // The advised run must also survive the parser's changed-file
        // guard, the Rust changed-line guard, and each enabled preview
        // language's admitted-line budget (#9013, #10821).
        if rust_lines > limits.rust_line_limit
            || changed_files > limits.file_limit
            || (python_enabled && python_lines > limits.python_line_limit)
            || (typescript_enabled && typescript_lines > limits.typescript_line_limit)
        {
            continue;
        }
        // Nearest first: a Rust-bearing diff before a non-Rust one, then
        // the smallest analyzable diff; ref order only breaks ties.
        let candidate = (rust_lines == 0, total_lines, name);
        if best.as_ref().is_none_or(|current| candidate < *current) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, name)| name)
}

/// Native destination path of one `--numstat` field under
/// `core.quotePath=true`. Rename forms still take the new path; C-quoted
/// tokens then decode to the same identity the unified-diff parser uses
/// so `handwritten_files` admission cannot miss a declared non-ASCII
/// path (#10821).
fn native_numstat_dest(path: &str) -> PathBuf {
    let dest = numstat_new_path(path);
    let unquoted = dest.trim().trim_matches('"');
    if unquoted.is_empty() {
        return PathBuf::new();
    }
    super::path::native_path_from_git_token(&format!("\"{unquoted}\""))
}

/// The destination path of one `--numstat` entry. Rename forms are
/// `old => new` and `prefix/{old => new}/suffix`; Git also quotes paths
/// with special characters. Anything else is already the plain path.
fn numstat_new_path(path: &str) -> String {
    let unquoted = path.trim().trim_matches('"');
    let Some((before, after)) = unquoted.split_once(" => ") else {
        return unquoted.to_string();
    };
    if let Some(open) = before.rfind('{')
        && let Some(close) = after.find('}')
    {
        return format!(
            "{}{}{}",
            &before[..open],
            &after[..close],
            &after[close + 1..]
        );
    }
    after.to_string()
}

/// Load `<base>...<head>` for the commands that name both revisions (`diff`,
/// `review-comments`). Callers verify `base` through
/// `resolve_effective_base` first; this verifies `head` the same way, so an
/// unresolvable revision fails in ripr's own voice instead of git's
/// `ambiguous argument` advice (#4538). The range then goes through the same
/// pinned presentation as every analysis loader (#3850, #4086), including
/// `--submodule=short`, so ambient `color.diff` or `diff.submodule` config
/// cannot empty or widen the parsed change set.
pub fn load_diff_range(root: &Path, base: &str, head: &str) -> Result<String, String> {
    // No deadline on the public CLI/xtask range path (#1921 migration scope
    // note): the invocation stays unbounded like the pre-#2303 behavior.
    load_diff_range_with_deadline(root, base, head, None)
}

/// [`load_diff_range`] under a caller's cooperative git deadline.
pub(crate) fn load_diff_range_with_deadline(
    root: &Path,
    base: &str,
    head: &str,
    git_timeout: Option<Duration>,
) -> Result<String, String> {
    load_diff_range_with_deadline_core(root, base, head, git_timeout).map_err(Into::into)
}

pub(crate) fn load_diff_range_with_deadline_core(
    root: &Path,
    base: &str,
    head: &str,
    git_timeout: Option<Duration>,
) -> Result<String, CoreError> {
    load_diff_range_with_deadline_and_git_stdout_limit_core(root, base, head, git_timeout, None)
}

/// Like [`load_diff_range_with_deadline_core`], but caps captured Git stdout
/// while the child is running (#5000 / #4388 review-comments ingress).
pub(crate) fn load_diff_range_with_deadline_and_git_stdout_limit_core(
    root: &Path,
    base: &str,
    head: &str,
    git_timeout: Option<Duration>,
    max_git_stdout_bytes: Option<usize>,
) -> Result<String, CoreError> {
    verify_head_revision(root, head, git_timeout)?;
    run_git_diff(
        root,
        &format!("{base}...{head}"),
        &["--unified=0", "--no-ext-diff", "--submodule=short"],
        git_timeout,
        max_git_stdout_bytes,
    )
}

/// Fail with a named message when `head` does not resolve to a commit. Like
/// the base probe in [`resolve_effective_base`], only a `rev-parse` that ran
/// and reported the revision absent produces the message; a probe that could
/// not run leaves the decision to `git diff`.
fn verify_head_revision(
    root: &Path,
    head: &str,
    git_timeout: Option<Duration>,
) -> Result<(), String> {
    let commit = format!("{head}^{{commit}}");
    match git_ref_output(root, &commit, git_timeout) {
        Some(output) if !output.status.success() => Err(not_a_work_tree(root, git_timeout)
            .or_else(|| unreadable_repository_message(root, &output))
            .unwrap_or_else(|| {
                format!(
                    "the head `{head}` does not resolve to a commit (the analysis did not \
                     run). {}, or pass `--head <ref>` for a ref this repository has.",
                    missing_ref_repair(root, head, "--head", git_timeout)
                )
            })),
        _ => Ok(()),
    }
}

/// The configured remotes, or `None` when Git cannot answer. A failed
/// probe never invents a remote list: callers fall back to the
/// default-remote advice.
fn configured_remotes(root: &Path, git_timeout: Option<Duration>) -> Option<Vec<String>> {
    let output = crate::git::run_git_output_with_deadline(root, &["remote"], git_timeout).ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Some(
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Whether a remote name is safe to interpolate into a suggested command.
/// Remote names cannot contain whitespace, but a hostile or exotic name
/// must still never turn the advice into a flag, a path, or a second
/// command: a leading `-` would parse as a flag and a leading `.` (such as
/// `..`) would make git read the argument as a path instead of the
/// configured remote.
fn remote_name_is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.starts_with('.')
        && name
            .chars()
            .all(|cell| cell.is_ascii_alphanumeric() || matches!(cell, '_' | '.' | '-'))
}

/// Lead of the unborn-HEAD refusal; the `--base` error keys its tail on it.
const UNBORN_NO_COMMITS_PREFIX: &str = "This repository has no commits yet";

/// The repair for a revision that does not resolve. `git fetch` never
/// deepens a shallow clone, so an ancestor such as `HEAD~5` needs the
/// unshallow repair there. Otherwise the advice follows the repo's own
/// remote configuration instead of prescribing `origin`: a remote-qualified
/// ref (`origin/main`) names its own remote when that remote is configured
/// (fetching it restores the ref even when the branch tracks elsewhere) and
/// names the add-remote step when it is not; an unqualified ref with no
/// remote names the add-remote step, with exactly one remote names that
/// remote, and with several remotes (or a probe that cannot answer) falls
/// back to plain `git fetch`, which follows the default remote. Before that,
/// locally present remote-tracking refs (`refs/remotes/<remote>/<ref>`) are
/// probed for every configured remote — a local probe, no network: exactly
/// one names the followable advice, several are all named without picking.
fn missing_ref_repair(
    root: &Path,
    missing_ref: &str,
    flag: &str,
    git_timeout: Option<Duration>,
) -> String {
    // #14238: a range can never resolve, in any repository state, so it is
    // answered before the probes below can blame spelling, depth or a remote.
    if let Some(advice) = revision_range_repair(missing_ref, flag) {
        return advice;
    }
    // An unborn HEAD has no commit for any ref, `HEAD` included: spelling and
    // remote advice would blame a name that is not the problem.
    // Only when no other ref exists either: an orphan branch in a repository
    // with history can still have a mistyped ref worth the spelling advice.
    let has_any_ref = crate::git::run_git_output_with_deadline(
        root,
        &["for-each-ref", "--count=1", "--format=%(refname)"],
        git_timeout,
    )
    .map_or(true, |output| {
        !output.status.success() || !output.stdout.iter().all(u8::is_ascii_whitespace)
    });
    if !has_any_ref
        && matches!(
            probe_head_ref_state(root, git_timeout),
            HeadRefState::Unborn
        )
    {
        // `--base HEAD` is the one base `--worktree` can still analyze (the
        // `git add`-ed files as they are now); any other ref needs a commit
        // first (#16959).
        if flag == "--base" && missing_ref == "HEAD" {
            return format!(
                "{UNBORN_NO_COMMITS_PREFIX}, so no revision can resolve: {}",
                unborn_route(root)
            );
        }
        return format!(
            "{UNBORN_NO_COMMITS_PREFIX}, so no revision can resolve: commit once, then re-run"
        );
    }
    // #15484: a commit id or a version tag is never brought in by a branch
    // fetch, so it gets its own fetch before the shallow and branch arms.
    if let Some(advice) = base_advice::non_branch_ref_repair(root, missing_ref, flag, git_timeout) {
        return advice;
    }
    if is_shallow_repository(root, git_timeout) {
        // An ancestor offset of a present commit (`HEAD~5`) needs depth
        // only. A branch, or an offset of one that is absent
        // (`origin/main~1`), needs its ref fetched, which `--unshallow`
        // alone never does in a single-branch clone.
        let needs_a_branch = ancestor_anchor(missing_ref).is_none_or(|anchor| {
            !git_ref_output(root, &format!("{anchor}^{{commit}}"), git_timeout)
                .is_some_and(|output| output.status.success())
        });
        // #16955: a plain name that matches no local or remote ref is most
        // likely a typo, so a close match leads as a did-you-mean. A plain
        // name with no close match gets the spelling verdict first. In a
        // single-branch clone either one keeps the widening, but only as the
        // conditional repair for a branch that lives upstream; a
        // remote-qualified name with no close match (`origin/main`) keeps
        // the widening advice as before.
        let plain_name = needs_a_branch && base_advice::is_plain_ref_name(missing_ref);
        // A present ref that peels to no commit (a tag on a tree) is not a
        // typo: say what it is instead of claiming no ref has the name.
        if plain_name && base_advice::names_a_ref(root, missing_ref, git_timeout) {
            return format!("`{missing_ref}` exists here but does not name a commit");
        }
        let plain_typo_candidate = plain_name && !missing_ref.contains('/');
        if plain_name && let Some(near) = base_advice::near_miss_ref(root, missing_ref, git_timeout)
        {
            // A close local match does not prove the name is a typo: in a
            // single-branch clone a real upstream branch (`main2` beside
            // `main`) was never fetched, so the widening stays as the
            // conditional repair.
            // The widening fetches from origin, so a name qualified by
            // another configured remote (`upstream/fea`) gets no widening.
            let other_remote = missing_ref.split_once('/').is_some_and(|(head, _)| {
                head != "origin"
                    && configured_remotes(root, git_timeout)
                        .is_some_and(|remotes| remotes.iter().any(|remote| remote == head))
            });
            if !other_remote && origin_tracks_a_single_branch(root, git_timeout) {
                let prefix = base_advice::git_in_root_prefix(root);
                // `origin/fea` names the branch `fea` on origin.
                let upstream = missing_ref.strip_prefix("origin/").unwrap_or(missing_ref);
                return format!(
                    "No ref named `{missing_ref}` exists here; did you mean `{near}`. If \
                     `{upstream}` is a branch on origin, this shallow clone tracks a single \
                     branch and never fetched it: widen it with `{prefix}remote set-branches \
                     origin \"*\"`, then fetch the missing history with `{prefix}fetch \
                     --unshallow origin` and rerun with `{flag} origin/{upstream}`"
                );
            }
            return format!("No ref named `{missing_ref}` exists here; did you mean `{near}`");
        }
        if plain_typo_candidate && origin_tracks_a_single_branch(root, git_timeout) {
            // Bound to the selected root like the other printed probes, so
            // the cure runs against this repository from any directory.
            let prefix = base_advice::git_in_root_prefix(root);
            return format!(
                "No ref named `{missing_ref}` exists here (check the spelling). If it is a branch \
                 on origin, this shallow clone tracks a single branch and never fetched it: widen \
                 it with `{prefix}remote set-branches origin \"*\"`, then fetch the missing \
                 history with `{prefix}fetch --unshallow origin` and rerun with `{flag} \
                 origin/{missing_ref}` (the fetch creates the remote-tracking ref, not a local \
                 branch)"
            );
        }
        if needs_a_branch && origin_tracks_a_single_branch(root, git_timeout) {
            // The widened remote is `origin`, so the fetch names it: an
            // unqualified fetch follows the current branch's remote.
            return format!(
                "This is a shallow clone that tracks a single branch: widen it with \
                 `{WIDEN_ORIGIN_COMMAND}`, then fetch the missing history with `git fetch \
                 --unshallow origin`"
            );
        }
        return "This is a shallow clone: fetch the missing history with `git fetch \
         --unshallow` (in GitHub Actions, set `fetch-depth: 0` on actions/checkout)"
            .to_string();
    }
    if ancestor_anchor(missing_ref).is_some_and(|anchor| {
        git_ref_output(root, &format!("{anchor}^{{commit}}"), git_timeout)
            .is_some_and(|output| output.status.success())
    }) {
        return format!(
            "`{missing_ref}` is relative to a commit, so fetching cannot supply it: this \
             repository's history is shorter than that. Run `git log --oneline` to see how \
             many commits it has and use a smaller offset"
        );
    }
    let remotes = configured_remotes(root, git_timeout);
    // A branch name can gain a remote-tracking form; rev expressions
    // (`main~1`, `topic@{0}`), explicit `refs/...` paths, and option-shaped
    // names never name a fetched branch. Slashes stay eligible: a nested
    // branch (`feature/topic`) is not necessarily a remote qualifier.
    let branch_like = !missing_ref.starts_with('-')
        && !missing_ref.starts_with("refs/")
        && !missing_ref.contains(['~', '^', ':', '?', '*', '[', '\\'])
        && !missing_ref.contains("@{");
    // #8652: a missing ref may already live in remote-tracking form. A
    // fetch creates `refs/remotes/<remote>/<ref>`, never a local `<ref>`,
    // so when that form resolves it is the followable advice;
    // re-prescribing the fetch loops on the same failure. This probe runs
    // before the qualified-remote arm so a nested branch name is not
    // mistaken for an unconfigured remote.
    if branch_like
        && let Some(advice) =
            remote_tracking_advice(root, missing_ref, flag, remotes.as_deref(), git_timeout)
    {
        return advice;
    }
    let plain_branch = branch_like && !missing_ref.contains('/');
    // A clone that fetches one branch never gains another by `git fetch`
    // alone, so the fetch advice below would repeat itself (#21185). Only a
    // name that would come from `origin` counts: `origin/<ref>`, or a branch
    // name when `origin` is the only remote.
    let qualified = missing_ref.starts_with("origin/");
    let single_branch = (qualified
        || (branch_like && matches!(remotes.as_deref(), Some([only]) if only == "origin")))
        && origin_tracks_a_single_branch(root, git_timeout);
    if qualified && single_branch {
        return single_branch_fetch_advice(missing_ref, plain_branch);
    }
    if let Some(advice) = qualified_remote_advice(missing_ref, remotes.as_deref()) {
        return advice;
    }
    let fetch_advice = if single_branch {
        single_branch_fetch_advice(missing_ref, plain_branch)
    } else {
        remote_fetch_advice(missing_ref, remotes.as_deref(), plain_branch)
    };
    // A first run often guesses the wrong default branch name (`main` in a
    // `master` repository) or mistypes a branch. A close local name leads as
    // the did-you-mean; a remote branch stays the conditional alternative.
    if plain_branch
        && base_advice::is_plain_ref_name(missing_ref)
        && let Some(near) = base_advice::near_miss_ref(root, missing_ref, git_timeout)
            .or_else(|| base_advice::default_branch_counterpart(root, missing_ref, git_timeout))
    {
        let did_you_mean = format!(
            "No ref named `{missing_ref}` exists here; did you mean `{near}` (`{flag} {near}`)"
        );
        return match remotes.as_deref() {
            Some([]) => did_you_mean,
            _ => format!(
                "{did_you_mean}. If `{missing_ref}` is a branch on a remote instead: {fetch_advice}"
            ),
        };
    }
    fetch_advice
}

/// The fetch repair in a full clone whose `origin` fetches one branch.
fn single_branch_fetch_advice(missing_ref: &str, plain_branch: bool) -> String {
    let widen = format!(
        "This clone fetches a single branch of `origin`, so `git fetch` alone does not bring in \
         another one: widen it with `{WIDEN_ORIGIN_COMMAND}`, then run `git fetch origin`"
    );
    if plain_branch {
        format!(
            "{widen}; the fetched branch is named `origin/{missing_ref}`, not a local `{missing_ref}`"
        )
    } else {
        widen
    }
}

/// The fetch or add-remote repair for a missing ref, by the configured
/// remotes (`None` when the probe could not answer).
fn remote_fetch_advice(
    missing_ref: &str,
    remotes: Option<&[String]>,
    plain_branch: bool,
) -> String {
    match remotes {
        Some([]) if !plain_branch => format!(
            "Check the spelling of `{missing_ref}` (`git branch --list` shows this repository's local branches). No git remote is configured: if it lives on a remote, add that remote (for example `git remote add <name> <url>`), then fetch it"
        ),
        Some([]) => format!(
            "Check the spelling of `{missing_ref}` (`git branch --list` shows this repository's local branches). No git remote is configured: if it lives on a remote, add that remote (for example `git remote add <name> <url>`), then fetch it; the fetched branch is named `<name>/{missing_ref}`, not a local `{missing_ref}`"
        ),
        Some([only]) if remote_name_is_plain(only) => {
            if plain_branch {
                format!(
                    "Fetch the ref (for example `git fetch {only}`); the fetched branch is named `{only}/{missing_ref}`, not a local `{missing_ref}`"
                )
            } else {
                format!("Fetch the ref (for example `git fetch {only}`)")
            }
        }
        _ => {
            // #5252 item 8: plain `git fetch` follows the repo's own default
            // remote; naming `origin` prescribed a remote the repo may lack.
            // A probe that cannot answer lands here too: `None` must never
            // collapse into `Some([])` and report "no remote" unobserved.
            "Fetch the ref (for example `git fetch`)".to_string()
        }
    }
}

/// The repair for a revision range (`main..HEAD`, `main...HEAD`, `main..`)
/// passed where one revision is expected (#14238). Git forbids `..` inside a
/// ref name, so such a value is never a misspelt or unfetched branch: the
/// reader typed the range `git diff` takes, and the flag wants one end of
/// it. `--base` gets the range's start, `--head` its end. An end is quoted
/// as a command only when [`range_end_is_plain`] holds; otherwise, and for
/// an open range that lacks the wanted end, the advice names the end in
/// words. `None` when [`split_revision_range`] finds no range separator.
fn revision_range_repair(missing_ref: &str, flag: &str) -> Option<String> {
    let (start, end) = split_revision_range(missing_ref)?;
    let (wanted, wanted_name, forms) = if flag == "--head" {
        (
            end,
            "end",
            "ripr builds the range itself, from `--base` to that revision",
        )
    } else {
        (
            start,
            "start",
            "ripr builds the range itself, from that revision's merge base to the head it \
             analyzes",
        )
    };
    let pass = if range_end_is_plain(wanted) {
        format!("Pass the range's {wanted_name}: `{flag} {wanted}`")
    } else {
        format!("Pass the range's {wanted_name} revision alone")
    };
    Some(format!(
        "`{missing_ref}` is a revision range, and `{flag}` takes one revision: {forms}. {pass}"
    ))
}

/// Split a revision range at its first separator (`...` or `..`), reading
/// the separator only where Git would. Dots inside a commit-message search
/// are free text, not a separator: `<rev>^{/text}` ends at its closing
/// brace, so `HEAD^{/wip..done}` is one revision while `HEAD^{/fix}..HEAD`
/// is a range whose start is the search; `:/text` runs to the end of the
/// value, and a leading-colon index or tree path (`:../file`) is a path.
/// `None` for anything that holds no separator outside those forms.
fn split_revision_range(revision: &str) -> Option<(&str, &str)> {
    if revision.starts_with(':') {
        return None;
    }
    let mut index = 0;
    while index < revision.len() {
        let rest = &revision[index..];
        if rest.starts_with("^{/") {
            // An unterminated search swallows the rest of the value.
            index += rest.find('}')? + 1;
        } else if let Some(end) = rest.strip_prefix("...") {
            return Some((&revision[..index], end));
        } else if let Some(end) = rest.strip_prefix("..") {
            return Some((&revision[..index], end));
        } else {
            index += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// Whether one end of a range is safe to quote inside a suggested command:
/// non-empty, not option-shaped, and made only of the characters a branch,
/// tag, remote-tracking ref, commit id or ancestor offset is spelled with.
/// Whitespace, quotes, backticks and shell metacharacters all fail, so the
/// advice can never be read as a flag or a second command.
fn range_end_is_plain(end: &str) -> bool {
    !end.is_empty()
        && !end.starts_with('-')
        && !end.contains("..")
        && end.chars().all(|cell| {
            cell.is_ascii_alphanumeric() || matches!(cell, '_' | '.' | '-' | '/' | '~' | '^' | '@')
        })
}

/// The anchor of a revision spelled relative to another commit (`HEAD` in
/// `HEAD~5`, `origin/main` in `origin/main^`). The caller must still confirm
/// the anchor resolves: when it does, the offset overshoots a short history,
/// which a fetch cannot fix; when it does not, the anchor itself is the
/// missing ref. Reflog and upstream forms (`@{...}`) are not offsets.
fn ancestor_anchor(missing_ref: &str) -> Option<&str> {
    let anchor = &missing_ref[..missing_ref.find(['~', '^'])?];
    (!anchor.is_empty() && !anchor.contains("@{")).then_some(anchor)
}

/// Advice naming locally present remote-tracking forms of `missing_ref`.
/// Each candidate is verified as the full `refs/remotes/<remote>/<ref>`
/// ref: the short `<remote>/<ref>` spelling can be shadowed by a tag or
/// local branch of that name, which Git resolves first, so neither the
/// probe nor the suggestion may use it. Exactly one candidate is the
/// followable advice; several are all named without picking one; an
/// unknown remote list invents none.
fn remote_tracking_advice(
    root: &Path,
    missing_ref: &str,
    flag: &str,
    remotes: Option<&[String]>,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let found: Vec<String> = remotes?
        .iter()
        .filter(|remote| remote_name_is_plain(remote))
        .map(|remote| format!("refs/remotes/{remote}/{missing_ref}"))
        .filter(|tracking| {
            git_ref_output(root, &format!("{tracking}^{{commit}}"), git_timeout)
                .is_some_and(|output| output.status.success())
        })
        .collect();
    match found.as_slice() {
        [] => None,
        [only] => {
            // #15484: quote the short `origin/topic` when it resolves to
            // exactly this ref; a shadowing tag or branch keeps the full ref.
            let only = base_advice::tracking_ref_spelling(root, only, git_timeout);
            Some(format!(
                "The fetched branch is `{only}`, not a local `{missing_ref}`: pass `{flag} {only}`"
            ))
        }
        _ => Some(format!(
            "The fetched branch exists as {}, not a local `{missing_ref}`: pass `{flag}` with one of those refs",
            found
                .iter()
                .map(|tracking| base_advice::tracking_ref_spelling(root, tracking, git_timeout))
                .map(|tracking| format!("`{tracking}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Advice for a remote-qualified missing ref (`origin/main`). The qualifier
/// must be both plain (it is interpolated into a suggested command) and
/// configured (otherwise the advice would prescribe a remote the repo
/// lacks). `None` when the ref is unqualified, the qualifier is hostile, or
/// the remote list is unknown: all three fall through to the count-based
/// arms rather than inventing a fetch that cannot restore the ref.
/// Explicit `refs/*` paths are never remote-qualified (`refs/heads/x` has no
/// `refs` remote). An unconfigured qualifier is ambiguous — a missing remote
/// or a mistyped branch — so the add-remote step stays conditional.
fn qualified_remote_advice(missing_ref: &str, remotes: Option<&[String]>) -> Option<String> {
    if missing_ref.starts_with("refs/") {
        return None;
    }
    let (qualifier, _) = missing_ref.split_once('/')?;
    if !remote_name_is_plain(qualifier) {
        return None;
    }
    let configured = remotes?;
    if configured.iter().any(|remote| remote == qualifier) {
        return Some(format!(
            "Fetch the ref (for example `git fetch {qualifier}`)"
        ));
    }
    Some(format!(
        "No `{qualifier}` remote is configured. If it hosts `{missing_ref}`, add it with `git remote add {qualifier} <url>` and fetch it; otherwise, check the local branch name or use an existing ref"
    ))
}

/// Cooperative ceiling for the PR-evidence packet diff (#4363). A `--binary`
/// full-patch diff of a large pull request can take far longer than a
/// revision probe, so this is five minutes, not the one-minute probe ceiling.
const PR_EVIDENCE_DIFF_DEADLINE: Duration = Duration::from_mins(5);

/// PR-evidence range path (issue #3930): the same pinned presentation as
/// the analysis loaders, with `--binary` as the caller extra (the packet
/// artifact keeps binary hunks) and three context lines (the pre-#3930
/// `PR_DIFF` presentation was Git's three-line default). No
/// `--submodule=short`: submodule rendering stays exactly as the
/// PR-evidence path produced it, so ordinary repositories see
/// byte-identical `PR_DIFF`, except that hunk headers end at the closing
/// `@@` since #14230. The packet artifact records evidence, so the
/// decode stays strict like the pre-#3930 helper: non-UTF-8 stdout is a
/// named error, never silently recorded with replacement characters. The
/// diff runs under `PR_EVIDENCE_DIFF_DEADLINE` (#4363), so a hung git ends
/// in the named `git_invocation_timeout` error instead of pinning the packet.
pub fn load_pr_evidence_diff_range(root: &Path, base: &str, head: &str) -> Result<String, String> {
    load_pr_evidence_diff_range_within(root, base, head, PR_EVIDENCE_DIFF_DEADLINE)
}

/// [`load_pr_evidence_diff_range`] with the deadline as a parameter, so a
/// test can prove the deadline reaches the git runner.
fn load_pr_evidence_diff_range_within(
    root: &Path,
    base: &str,
    head: &str,
    deadline: Duration,
) -> Result<String, String> {
    let bytes = run_git_diff_bytes(
        root,
        &format!("{base}...{head}"),
        &["--binary"],
        "3",
        Some(deadline),
        None,
    )?;
    String::from_utf8(bytes).map_err(|err| format!("packet diff is not valid UTF-8: {err}"))
}

/// The `ci-packet` capture of `target/ripr/reports/pr.diff` (#9365): the
/// shared pinned assembly with the PR-evidence presentation (`--binary`,
/// three context lines), so the packet no longer restates the argv and gets
/// every ambient pin this file owns (#15954 rename limit, algorithm, indent
/// heuristic, big-file threshold, full index). The bytes are recorded and
/// hashed as they are, so no UTF-8 decode, and there is no deadline, as
/// before.
pub(crate) fn load_ci_packet_diff_bytes(root: &Path, range: &str) -> Result<Vec<u8>, String> {
    Ok(run_git_diff_bytes(
        root,
        range,
        &["--binary"],
        "3",
        None,
        None,
    )?)
}

/// Return `true` when the working tree at `root` has uncommitted changes to
/// tracked source files (staged or unstaged).
///
/// Runs `git status --porcelain -- .` and treats any non-untracked output line
/// as a change. The pathspec keeps parent-repo changes outside `root` from
/// leaking into nested workspace checks. Untracked files are intentionally
/// excluded because `git diff <base>` does not include them unless the user
/// stages them.
/// Fail-closed: if git cannot be run or the directory is not a git repo,
/// returns `false` (does NOT fabricate a disclosure) — but the probe failure
/// is named on stderr so a broken git install is not mistaken for a clean
/// tree (#2074).
///
/// RIPR-SPEC-0112: used to disclose when `--base` analyzed committed history
/// while uncommitted working-tree changes were silently excluded.
///
/// The probe runs under the caller's git deadline (`None` disables it), so a
/// command that honors `RIPR_GIT_TIMEOUT` (`doctor`, `explain`) bounds it by
/// that value rather than by the fixed one-minute default (#20785).
pub fn working_tree_has_tracked_changes(root: &Path, deadline: Option<Duration>) -> bool {
    match working_tree_probe_within(root, deadline) {
        WorkingTreeProbe::Dirty => true,
        WorkingTreeProbe::Clean => false,
        // Fail-closed on disclosure (unchanged): a probe error never
        // fabricates a positive "uncommitted changes exist" signal. But the
        // error is no longer silent (#2074): name the probe failure so a
        // broken git install is not mistaken for a clean tree.
        WorkingTreeProbe::Error(reason) => {
            eprintln!("{}", working_tree_probe_error_warning(&reason));
            false
        }
    }
}

/// Return `true` when the working tree at `root` holds uncommitted work a
/// working-tree run would read differently from a committed-history run: a
/// staged or unstaged edit to any tracked file.
///
/// This is the dirtiness signal behind `ripr check`'s default diff source
/// (RIPR-SPEC-0116 amendment): a dirty tree is analyzed as a working tree.
/// Untracked files never make a tree dirty, routed or not: the working-tree
/// diff (`git diff <merge-base>`) covers tracked files only, so an
/// untracked-only tree would switch to a read that still cannot see the new
/// file. It stays on committed history, where the RIPR-SPEC-0112 note names
/// the untracked files and the staging repair (#5258). A probe that cannot
/// run (no git, not a repository) reads as clean without a warning of its
/// own: the run then takes the committed-history path, whose diff loader
/// names the same git failure in ripr's voice, and whose committed-content
/// probe still discloses any uncommitted edits it finds (RIPR-SPEC-0112).
/// An unborn or dangling `HEAD` also reads as clean: every staged file there
/// looks like an addition, and the committed-history loader owns that refusal.
pub(crate) fn working_tree_has_uncommitted_changes(
    root: &Path,
    git_timeout: Option<std::time::Duration>,
) -> bool {
    matches!(
        uncommitted_changes_probe(root, git_timeout),
        WorkingTreeProbe::Dirty
    )
}

fn uncommitted_changes_probe(
    root: &Path,
    git_timeout: Option<std::time::Duration>,
) -> WorkingTreeProbe {
    // The caller's `--git-timeout` caps this probe like every other git
    // invocation; without one the probe keeps its own one-minute deadline so
    // a hung git cannot stall source selection forever (#5997: the fixed
    // deadline ignored `--git-timeout 1` and failed
    // check_json_timeout_and_bad_base_have_distinct_identities).
    let result = crate::git::run_git_output_with_deadline(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=no",
            crate::git::SUBMODULE_POINTERS_ONLY,
            "--",
            ".",
        ],
        git_timeout.or(Some(WORKING_TREE_PROBE_DEADLINE)),
    );
    match result {
        Ok(out) if out.status.success() => {
            if porcelain_z_has_uncommitted_source_work(&out.stdout) {
                // An unborn or dangling HEAD reports every staged file as a new
                // addition, which is not uncommitted work on top of a history.
                // Keep it on the committed-history path so the diff loader
                // refuses in ripr's voice instead of completing a worktree run
                // against nothing. Only a `rev-parse` that ran and answered
                // "no" proves this; a probe that could not run stays dirty.
                let head_unresolved = crate::git::run_git_output_with_deadline(
                    root,
                    &["rev-parse", "--verify", "--quiet", "HEAD"],
                    git_timeout.or(Some(WORKING_TREE_PROBE_DEADLINE)),
                )
                .is_ok_and(|head| !head.status.success());
                if head_unresolved {
                    WorkingTreeProbe::Clean
                } else {
                    WorkingTreeProbe::Dirty
                }
            } else {
                WorkingTreeProbe::Clean
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = stderr.lines().next().unwrap_or("unknown git error");
            WorkingTreeProbe::Error(format!("git status exited with {}: {detail}", out.status))
        }
        Err(err) => WorkingTreeProbe::Error(format!("git could not be run: {err}")),
    }
}

/// Decide dirtiness from `git status --porcelain -z` records. Any record that
/// is not untracked (`??`) is a tracked change, which ends the scan before a
/// rename's second NUL-separated path could be misread as a record. The probe
/// asks git for no untracked records; an untracked record that appears anyway
/// is skipped, because the working-tree diff cannot include it.
fn porcelain_z_has_uncommitted_source_work(stdout: &[u8]) -> bool {
    stdout
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .any(|record| !record.starts_with(b"?? "))
}

/// Whether absent `head.commit` is an honest disclosure or an unanswered probe
/// (#20783).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HeadCommitNaming {
    /// `head.commit` is present, or git confirmed a legitimately absent `HEAD`.
    #[default]
    Disclosed,
    /// The `HEAD^{commit}` naming probe never answered; consumers must not
    /// treat the run as complete while `head.commit` is absent.
    ProbeUnanswered,
}

/// The revisions a live-repository diff analyzed, resolved to commits for
/// the check header (base ref and commit, and the head the diff ended at).
///
/// Every commit is `None` when it could not be resolved (an unborn `HEAD`,
/// a probe that timed out); renderers then say so instead of inventing one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AnalyzedRevisions {
    /// The base ref the loader used (explicit `--base` or resolved default).
    pub(crate) base_ref: String,
    /// Full commit id of `base_ref`.
    pub(crate) base_commit: Option<String>,
    /// Full commit id the diff starts from when it differs from
    /// `base_commit`: both live diff sources diff from the merge base of the
    /// base and `HEAD`.
    pub(crate) merge_base_commit: Option<String>,
    /// Exact worktree diff origin captured by the loader, including when equal to the base.
    pub(crate) loaded_diff_origin: Option<String>,
    /// Full commit id of `HEAD`.
    pub(crate) head_commit: Option<String>,
    /// `true` when the diff ended at the working tree (staged and unstaged
    /// tracked edits on top of `HEAD`), `false` when it ended at `HEAD`.
    pub(crate) working_tree: bool,
    /// How the `head_commit` field was established for limitation disclosure.
    pub(crate) head_commit_naming: HeadCommitNaming,
}

fn resolve_head_commit(
    root: &Path,
    git_timeout: Option<Duration>,
    loaded_head_commit: Option<&str>,
) -> (Option<String>, HeadCommitNaming) {
    if let Some(commit) = loaded_head_commit.filter(|commit| !commit.is_empty()) {
        return (Some(commit.to_string()), HeadCommitNaming::Disclosed);
    }
    match git_ref_output(root, "HEAD^{commit}", git_timeout) {
        None => (None, HeadCommitNaming::ProbeUnanswered),
        Some(output) if output.status.success() => {
            let commit = String::from_utf8(output.stdout)
                .ok()
                .map(|commit| commit.trim().to_string())
                .filter(|commit| !commit.is_empty());
            (commit, HeadCommitNaming::Disclosed)
        }
        Some(_output) => {
            let naming = match probe_head_ref_state(root, git_timeout) {
                HeadRefState::Unborn => HeadCommitNaming::Disclosed,
                HeadRefState::Resolved | HeadRefState::Unreadable(_) | HeadRefState::Unknown => {
                    HeadCommitNaming::ProbeUnanswered
                }
            };
            (None, naming)
        }
    }
}

/// Resolve the commits behind a live-repository diff of `base` (already
/// verified by [`resolve_effective_base`]). Resolution is best effort: it
/// only describes the run, so a failed probe leaves a field `None` rather
/// than failing an analysis that already loaded its diff.
///
/// `loaded_base_commit` and `loaded_merge_base` carry the ids the diff
/// loader itself already resolved while loading this diff (see
/// [`LoadedDiff::resolved_base_commit`] and [`LoadedDiff::merge_base_origin`]);
/// when present they are used as-is and the identical `rev-parse`/`merge-base`
/// child processes are not spawned again (#7716). `None` falls back to the
/// original best-effort probe. The loaded merge base is the exact origin the
/// diff started from, so naming it is also more faithful than re-deriving
/// one after the analysis.
pub(crate) fn resolve_analyzed_revisions(
    root: &Path,
    base: &str,
    working_tree: bool,
    git_timeout: Option<Duration>,
    loaded_base_commit: Option<&str>,
    loaded_merge_base: Option<&str>,
    loaded_head_commit: Option<&str>,
) -> AnalyzedRevisions {
    let base_commit = loaded_base_commit
        .map(str::to_string)
        .filter(|commit| !commit.is_empty())
        .or_else(|| resolve_base_commit(root, Some(base), git_timeout));
    let (head_commit, head_commit_naming) =
        resolve_head_commit(root, git_timeout, loaded_head_commit);
    let merge_base_commit = match loaded_merge_base {
        Some(commit) if !commit.is_empty() => Some(commit.to_string()),
        // No loaded origin (or an unusable one): fall back to the original
        // best-effort probe, as before the loaded value existed.
        _ => crate::git::run_git_output_with_deadline(
            root,
            &["merge-base", base, "HEAD"],
            git_timeout,
        )
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|commit| commit.trim().to_string()),
    }
    .filter(|commit| !commit.is_empty() && Some(commit) != base_commit.as_ref());
    AnalyzedRevisions {
        base_ref: base.to_string(),
        base_commit,
        merge_base_commit,
        loaded_diff_origin: loaded_merge_base
            .filter(|origin| !origin.is_empty())
            .map(str::to_string),
        head_commit,
        working_tree,
        head_commit_naming,
    }
}

/// Typed limitation for a live-repository run whose post-analysis `HEAD`
/// naming probe could not run while `head.commit` stayed absent (#20783).
pub(crate) fn head_commit_naming_limitation(
    revisions: &AnalyzedRevisions,
) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    if revisions.head_commit.is_some()
        || revisions.head_commit_naming == HeadCommitNaming::Disclosed
    {
        return Ok(None);
    }
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::AnalysisPipeline,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Re-run the check when git can resolve HEAD (for example after lowering process load or raising the open-file limit).",
            )?,
        )
        .with_detail(
            "ripr could not resolve the HEAD commit id for this result (the HEAD^{commit} naming probe did not answer), so head.commit is absent even though the diff ran against the repository.",
        )?,
    ))
}

/// Attach [`head_commit_naming_limitation`] to a finished diff pipeline result
/// and downgrade a previously complete outcome when needed (#20783).
pub(crate) fn merge_head_commit_naming_limitation(
    result: &mut crate::analysis::AnalysisResult,
) -> Result<(), String> {
    use crate::analysis_outcome::{AnalysisOutcome, AnalysisOutcomeKind};

    let Some(revisions) = result.analyzed_revisions.as_ref() else {
        return Ok(());
    };
    let Some(limitation) = head_commit_naming_limitation(revisions)? else {
        return Ok(());
    };
    let Some(outcome) = result.analysis_outcome.as_mut() else {
        return Ok(());
    };
    let mut limitations = outcome.limitations.clone();
    limitations.push(limitation);
    let kind = if outcome.kind.is_complete() {
        AnalysisOutcomeKind::PartialWithLimitations
    } else {
        outcome.kind
    };
    let language_view = outcome.language_view.clone();
    let changed_lines = outcome.changed_lines.take();
    let check_findings_inputs = outcome.check_findings_inputs.clone();
    *outcome = AnalysisOutcome::new(kind, outcome.identity.clone(), outcome.counts, limitations)?;
    outcome.language_view = language_view;
    outcome.changed_lines = changed_lines;
    outcome.check_findings_inputs = check_findings_inputs;
    Ok(())
}

/// The working-tree probe with its failure kept distinct from a clean tree,
/// for callers that must not read a failed probe as "no uncommitted
/// changes" (pilot's current change records it as unavailable instead).
/// `deadline` is the caller's git deadline (`None` disables it), so a
/// command that honors `RIPR_GIT_TIMEOUT` bounds this probe the same way as
/// its diff loads.
pub fn probe_working_tree_tracked_changes_within(
    root: &Path,
    deadline: Option<Duration>,
) -> Result<bool, String> {
    match working_tree_probe_within(root, deadline) {
        WorkingTreeProbe::Dirty => Ok(true),
        WorkingTreeProbe::Clean => Ok(false),
        WorkingTreeProbe::Error(reason) => Err(reason),
    }
}

/// Whether the tracked working tree under `root` holds exactly the content of
/// one commit (#19023).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorktreeCommitMatch {
    /// Every tracked path under `root` has the commit's content.
    Matches,
    /// Every tracked path has the commit's content, but the tree also holds
    /// untracked or gitignored source files that no commit holds and that the
    /// analysis reads as evidence (#20354). Sorted, at most
    /// [`UNTRACKED_EVIDENCE_FILES_NAMED`] paths, then the total count.
    UntrackedEvidence { files: Vec<String>, total: usize },
    /// At least one tracked path differs: an uncommitted edit, staged or not,
    /// or a checkout of some other commit.
    Differs,
    /// The comparison did not run or did not answer. Never read as a match.
    Unverified(String),
}

/// Compare the tracked working tree under `root` with `commit`.
///
/// A command that takes its diff from commits but reads evidence from files
/// on disk uses this to say when the two are not the same subject. One
/// `git diff --quiet <commit> -- .` answers for both an uncommitted tracked
/// edit and a checkout that is not at `commit`. When the tracked files match,
/// a second call lists untracked and gitignored source files: each is
/// evidence the commit does not hold, so the tree is not that commit either
/// (#20354). `commit` must be a
/// resolved object id; anything else is `Unverified` without spawning git, so
/// an unresolved revision can never be read as an option or as a match.
///
/// `deadline` is the time the caller has left. The comparison waits no longer
/// than that, and never longer than [`WORKING_TREE_PROBE_DEADLINE`]. With no
/// time left git is not started. A comparison that ran out of time is
/// `Unverified` (#19107).
pub(crate) fn worktree_tracked_content_matches_commit(
    root: &Path,
    commit: &str,
    deadline: Option<Duration>,
    languages: &crate::config::LanguagesConfig,
) -> WorktreeCommitMatch {
    let started = std::time::Instant::now();
    let is_object_id =
        matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !is_object_id {
        return WorktreeCommitMatch::Unverified(format!("`{commit}` is not a resolved commit id"));
    }
    if deadline.is_some_and(|left| left.is_zero()) {
        return WorktreeCommitMatch::Unverified(
            "the comparison ran out of time: no time was left in this run".to_string(),
        );
    }
    let result = crate::git::run_git_output_with_deadline(
        root,
        &[
            // Under `core.autocrlf` (the Windows Git default) `core.safecrlf`
            // prints an "LF will be replaced by CRLF" warning for an edited
            // LF file. That stderr text would turn a real difference into
            // Unverified below. The setting only warns; it does not change
            // what is compared (#19665).
            "-c",
            "core.safecrlf=false",
            "diff",
            "--quiet",
            "--no-ext-diff",
            crate::git::SUBMODULE_POINTERS_ONLY,
            commit,
            "--",
            ".",
        ],
        Some(deadline.map_or(WORKING_TREE_PROBE_DEADLINE, |left| {
            left.min(WORKING_TREE_PROBE_DEADLINE)
        })),
    );
    match result {
        Ok(out) => match out.status.code() {
            Some(0) => untracked_evidence_files(
                root,
                deadline.map(|left| left.saturating_sub(started.elapsed())),
                languages,
            ),
            // `--quiet` prints nothing for a real difference. Outside a
            // repository git falls back to its no-index mode and also exits
            // 1, with an error on stderr; that is not an answer.
            Some(1) if out.stderr.iter().all(u8::is_ascii_whitespace) => {
                WorktreeCommitMatch::Differs
            }
            _ => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let detail = stderr.lines().next().unwrap_or("unknown git error");
                WorktreeCommitMatch::Unverified(format!(
                    "git diff exited with {}: {detail}",
                    out.status
                ))
            }
        },
        Err(err) if err.is_git_invocation_timeout() => {
            WorktreeCommitMatch::Unverified(format!("the comparison ran out of time: {err}"))
        }
        Err(err) => WorktreeCommitMatch::Unverified(format!("git could not be run: {err}")),
    }
}

/// How many untracked paths [`WorktreeCommitMatch::UntrackedEvidence`] names.
pub(crate) const UNTRACKED_EVIDENCE_FILES_NAMED: usize = 5;

/// The second half of [`worktree_tracked_content_matches_commit`]: tracked
/// content matches, so ask for the source files this run reads that no commit
/// holds (#20354). The candidates come from the run's own walk
/// ([`discover_enabled_rust_source_files`]), so a file is named only when the
/// Rust analysis reads it; Git then says which of them are untracked.
/// `--others` without an exclude flag lists gitignored files too, because an
/// ignore rule for a single file does not stop the walk reading it. Git
/// prints an untracked nested checkout as one directory entry, and every
/// candidate under it is untracked. Git does not look inside a submodule, so
/// a file added there is not seen. Paths are compared as bytes, so a name
/// that is not UTF-8 is still found. A listing that did not answer is
/// `Unverified`, never a match.
///
/// [`discover_enabled_rust_source_files`]: crate::analysis::workspace::discover_enabled_rust_source_files
fn untracked_evidence_files(
    root: &Path,
    deadline: Option<Duration>,
    languages: &crate::config::LanguagesConfig,
) -> WorktreeCommitMatch {
    let read_by_run: std::collections::BTreeSet<Vec<u8>> =
        crate::analysis::workspace::discover_enabled_rust_source_files(root, languages)
            .iter()
            .map(|relative| {
                let mut bytes = relative.as_os_str().as_encoded_bytes().to_vec();
                if std::path::MAIN_SEPARATOR != '/' {
                    for byte in &mut bytes {
                        if *byte == b'\\' {
                            *byte = b'/';
                        }
                    }
                }
                bytes
            })
            .collect();
    if read_by_run.is_empty() {
        return WorktreeCommitMatch::Matches;
    }
    let listed = crate::git::run_git_output_with_deadline(
        root,
        &["ls-files", "-z", "--others", "--", "."],
        Some(deadline.map_or(WORKING_TREE_PROBE_DEADLINE, |left| {
            left.min(WORKING_TREE_PROBE_DEADLINE)
        })),
    );
    match listed {
        Ok(out) if out.status.success() => {
            let mut untracked: std::collections::BTreeSet<&[u8]> =
                std::collections::BTreeSet::new();
            for entry in out.stdout.split(|byte| *byte == 0) {
                if entry.ends_with(b"/") {
                    untracked.extend(
                        read_by_run
                            .iter()
                            .filter(|path| path.starts_with(entry))
                            .map(Vec::as_slice),
                    );
                } else if let Some(path) = read_by_run.get(entry) {
                    untracked.insert(path.as_slice());
                }
            }
            if untracked.is_empty() {
                return WorktreeCommitMatch::Matches;
            }
            let total = untracked.len();
            let files = untracked
                .into_iter()
                .take(UNTRACKED_EVIDENCE_FILES_NAMED)
                .map(|path| String::from_utf8_lossy(path).into_owned())
                .collect();
            WorktreeCommitMatch::UntrackedEvidence { files, total }
        }
        Ok(out) => WorktreeCommitMatch::Unverified(format!(
            "the untracked files could not be listed: git ls-files exited with {}",
            out.status
        )),
        Err(err) => WorktreeCommitMatch::Unverified(format!(
            "the untracked files could not be listed: {err}"
        )),
    }
}

/// The stderr warning for a failed working-tree probe (#2074). Pure so the
/// exact phrasings ("git could not be run", "git status exited with") are
/// unit-testable without capturing stderr.
fn working_tree_probe_error_warning(reason: &str) -> String {
    format!(
        "ripr: working-tree change probe failed ({reason}); treating the tree as \
         unchanged — the uncommitted-changes disclosure may be incomplete"
    )
}

/// Outcome of the working-tree change probe (#2074): a clean tree is
/// distinguishable from a failed probe.
#[derive(Debug)]
enum WorkingTreeProbe {
    Dirty,
    Clean,
    Error(String),
}

/// Cooperative deadline for the working-tree change probe (#2303, #4363).
/// The probe is a disclosure side channel on the analysis path, not the
/// analysis itself: a hung `git status` must not block the run past the
/// deadline. One minute matches the `GIT_DEADLINE` family used by the other
/// bounded git consumers. It is the deadline a caller of
/// [`working_tree_has_tracked_changes`] passes when it holds no
/// caller-supplied `git_timeout`; callers that hold one
/// (pilot) pass it to [`probe_working_tree_tracked_changes_within`].
pub(crate) const WORKING_TREE_PROBE_DEADLINE: Duration = Duration::from_mins(1);

#[cfg(test)]
fn working_tree_probe(root: &Path) -> WorkingTreeProbe {
    working_tree_probe_within(root, Some(WORKING_TREE_PROBE_DEADLINE))
}

fn working_tree_probe_within(root: &Path, deadline: Option<Duration>) -> WorkingTreeProbe {
    let result = crate::git::run_git_output_with_deadline(
        root,
        &[
            "status",
            "--porcelain",
            crate::git::SUBMODULE_POINTERS_ONLY,
            "--",
            ".",
        ],
        deadline,
    );
    match result {
        Ok(out) if out.status.success() => {
            if String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| !line.starts_with("??"))
            {
                WorkingTreeProbe::Dirty
            } else {
                WorkingTreeProbe::Clean
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = stderr.lines().next().unwrap_or("unknown git error");
            WorkingTreeProbe::Error(format!("git status exited with {}: {detail}", out.status))
        }
        Err(err) => WorkingTreeProbe::Error(format!("git could not be run: {err}")),
    }
}

/// Disclose repository operation state before a live git diff is analyzed.
///
/// During an interrupted rebase, `git am`, merge, cherry-pick, or revert, the
/// worktree can contain conflict markers; a rebase or `git am` may also leave
/// `HEAD` at an ephemeral replay commit. The diff may still be loadable, but
/// presenting its findings without this context would make the result look
/// more authoritative than the input warrants. The probe is fail-closed: an
/// unavailable git invocation does not fabricate an in-progress operation.
fn warn_if_git_operation_in_progress(root: &Path, git_timeout: Option<Duration>) {
    if let Some(operation) = git_operation_in_progress(root, git_timeout) {
        eprintln!("{}", git_operation_warning(operation));
    }
}

/// Return the first active Git operation marker, if one can be resolved.
///
/// `git rev-parse --git-path` is intentional instead of `root/.git/<marker>`:
/// linked worktrees may use a `.git` file and Git can place operation state in
/// a worktree-specific git directory. `rebase-merge/` and `rebase-apply/` are
/// directories and `MERGE_HEAD` is a file under both ref backends, but under
/// reftable `CHERRY_PICK_HEAD` and `REVERT_HEAD` live inside the ref table
/// (#18030, #16653). In a reftable repository those two are therefore also
/// probed as exact root refs with `show-ref --exists`. A ref probe that cannot answer
/// reads as "not in progress", like the marker probe, so this advisory fails
/// open. The marker files are read under both backends.
///
/// `rebase-apply` is shared by `git am` and the apply-backend rebase; Git
/// itself tells them apart by the `applying` file inside it (see
/// `wt-status.c`), so the probe reads the same file. Their finish and abort
/// commands differ, and `git rebase --continue` refuses during an `am`.
fn git_operation_in_progress(root: &Path, git_timeout: Option<Duration>) -> Option<GitOperation> {
    let output = crate::git::run_git_output_with_deadline(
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
            "reftable",
        ],
        git_timeout,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }

    let operations = [
        (GitOperation::RebaseMerge, None),
        (GitOperation::RebaseApply, None),
        // `MERGE_HEAD` stays a file under reftable too, so its file probe
        // suffices under both backends.
        (GitOperation::Merge, None),
        (GitOperation::CherryPick, Some("CHERRY_PICK_HEAD")),
        (GitOperation::Revert, Some("REVERT_HEAD")),
    ];
    let stdout = String::from_utf8_lossy(&output.stdout);
    let paths: Vec<&str> = stdout.lines().map(str::trim).collect();
    // The last row is the reftable stack directory (as in the edit cage's
    // marker probe). Only a reftable repository pays for the ref probes, so
    // the common files-backend run spawns no extra Git process.
    let reftable = paths
        .get(operations.len())
        .is_some_and(|path| !path.is_empty() && root.join(path).is_dir());
    paths
        .iter()
        .zip(operations)
        .find_map(|(path, (operation, pseudoref))| {
            let as_file = !path.is_empty() && root.join(path).exists();
            let as_ref = || {
                reftable
                    && pseudoref.is_some_and(|name| pseudoref_resolves(root, name, git_timeout))
            };
            if !(as_file || as_ref()) {
                return None;
            }
            if operation == GitOperation::RebaseApply && root.join(path).join("applying").exists() {
                return Some(GitOperation::Am);
            }
            Some(operation)
        })
}

/// Whether the root ref `name` itself exists, read through Git's ref
/// machinery so the files and reftable backends answer alike.
///
/// `git show-ref --exists` reads exactly the named ref. `rev-parse` would
/// fall back to `refs/heads/<name>` and `refs/tags/<name>`, so an ordinary
/// branch named `REVERT_HEAD` would fake a revert in progress (#18030).
/// `--exists` needs Git 2.43, older than the 2.45 that reftable needs, and
/// this probe only runs when a reftable stack exists.
fn pseudoref_resolves(root: &Path, name: &str, git_timeout: Option<Duration>) -> bool {
    crate::git::run_git_output_with_deadline(root, &["show-ref", "--exists", name], git_timeout)
        .is_ok_and(|output| output.status.success())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitOperation {
    RebaseMerge,
    RebaseApply,
    Am,
    Merge,
    CherryPick,
    Revert,
}

impl GitOperation {
    /// The operation's name as Git's own status names it, and its finish and
    /// abort commands.
    fn name_and_commands(self) -> (&'static str, &'static str, &'static str) {
        match self {
            GitOperation::RebaseMerge | GitOperation::RebaseApply => {
                ("rebase", "git rebase --continue", "git rebase --abort")
            }
            GitOperation::Am => ("am", "git am --continue", "git am --abort"),
            GitOperation::Merge => ("merge", "git merge --continue", "git merge --abort"),
            GitOperation::CherryPick => (
                "cherry-pick",
                "git cherry-pick --continue",
                "git cherry-pick --abort",
            ),
            GitOperation::Revert => ("revert", "git revert --continue", "git revert --abort"),
        }
    }
}

/// The interrupted Git operation and its finish/abort commands, shared by the
/// doctor advisory and the human `Start here` block so both name one next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GitOperationStep {
    pub(crate) name: &'static str,
    pub(crate) finish: &'static str,
    pub(crate) abort: &'static str,
}

/// The operation in progress with its finish/abort commands, or `None` when
/// none is in progress (or Git did not answer).
pub(crate) fn git_operation_step(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Option<GitOperationStep> {
    let operation = git_operation_in_progress(root, git_timeout)?;
    let (name, finish, abort) = operation.name_and_commands();
    Some(GitOperationStep {
        name,
        finish,
        abort,
    })
}

/// Doctor's advisory for an interrupted Git operation, or `None` when none is
/// in progress (or Git did not answer). It shares the marker probe with the
/// check-time warning so the two surfaces cannot disagree, and states the next
/// step once: finish or abort the operation, then rerun.
pub(crate) fn git_operation_advisory(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    let GitOperationStep {
        name,
        finish,
        abort,
    } = git_operation_step(root, git_timeout)?;
    Some(format!(
        "this repository is mid-{name}: while conflict markers remain, `ripr check` does not read \
         their regions as changes and exits 2 (analysis incomplete); \
         finish it (`{finish}`) or abort it (`{abort}`), then rerun `ripr check`"
    ))
}

fn git_operation_warning(operation: GitOperation) -> String {
    let (name, _, _) = operation.name_and_commands();
    let context = match operation {
        GitOperation::RebaseMerge | GitOperation::RebaseApply | GitOperation::Am => {
            "HEAD may identify an ephemeral replay commit and the working tree may contain conflict markers"
        }
        GitOperation::Merge | GitOperation::CherryPick | GitOperation::Revert => {
            "the working tree may contain conflict markers"
        }
    };
    format!("ripr: git repository is mid-{name}; {context}. Results may be distorted.")
}

fn run_git_diff(
    root: &Path,
    range: &str,
    extra_args: &[&str],
    git_timeout: Option<Duration>,
    max_stdout_bytes: Option<usize>,
) -> Result<String, CoreError> {
    // Analysis loaders consume source-coordinate patches: zero context
    // lines stay the assembly default.
    //
    // `--relative` scopes the diff to `root` and reports paths relative to
    // it (git runs with `current_dir(root)`). Without it, `--root` at a
    // workspace member received repository-relative paths
    // (`tokio-util/src/x.rs` under `tokio-util/`), so every changed file
    // resolved to a path that does not exist, related tests went unfound,
    // and files outside the member entered scope. At the repository top
    // level the flag changes nothing.
    let mut args = Vec::with_capacity(extra_args.len() + 1);
    args.push("--relative");
    args.extend_from_slice(extra_args);
    run_git_diff_with_unified(root, range, &args, "0", git_timeout, max_stdout_bytes)
}

/// Lossy UTF-8 decode for Git diff stdout without retaining a complete byte
/// buffer alongside a complete decoded string on the ordinary accepted path
/// (#5000).
fn lossy_owned_utf8(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }
}

fn run_git_diff_with_unified(
    root: &Path,
    range: &str,
    extra_args: &[&str],
    unified: &str,
    git_timeout: Option<Duration>,
    max_stdout_bytes: Option<usize>,
) -> Result<String, CoreError> {
    // Analysis decodes lossy (unchanged): coordinates come from the
    // C-quoted path contract above, and hunk bodies are parsed, not
    // recorded as evidence.
    Ok(lossy_owned_utf8(run_git_diff_bytes(
        root,
        range,
        extra_args,
        unified,
        git_timeout,
        max_stdout_bytes,
    )?))
}

fn run_git_diff_bytes(
    root: &Path,
    range: &str,
    extra_args: &[&str],
    unified: &str,
    git_timeout: Option<Duration>,
    max_stdout_bytes: Option<usize>,
) -> Result<Vec<u8>, CoreError> {
    let patch = run_git_diff_once(
        root,
        range,
        extra_args,
        unified,
        git_timeout,
        max_stdout_bytes,
        None,
    )?;
    // A source file git printed as binary is read again as text (#14230):
    // the attribute behind it can live outside the repository.
    let binary_sources = binary_rendering::binary_source_sections(&patch);
    if binary_sources.is_empty() {
        return Ok(patch);
    }
    let pathspecs =
        binary_rendering::text_pathspecs(&binary_sources, extra_args.contains(&"--relative"));
    match run_git_diff_once(
        root,
        range,
        extra_args,
        unified,
        git_timeout,
        max_stdout_bytes,
        Some(&pathspecs),
    ) {
        Ok(text_patch) => Ok(binary_rendering::take_text_sections(
            patch,
            &binary_sources,
            &text_patch,
        )),
        Err(err)
            if err.is_git_invocation_timeout()
                || crate::git::is_git_not_found_on_path(&err.to_string())
                || err.is_analysis_cancelled() =>
        {
            Err(err)
        }
        // Any other failure of the second read (the text exceeds the stdout
        // limit, say) leaves the first patch, where the file is disclosed as
        // binary.
        Err(_) => Ok(patch),
    }
}

/// One `git diff` under the pinned presentation. `text_pathspecs`, when
/// given, makes it the second read of [`run_git_diff_bytes`]: `--text`,
/// limited to those paths (to every path when the list is empty).
fn run_git_diff_once(
    root: &Path,
    range: &str,
    extra_args: &[&str],
    unified: &str,
    git_timeout: Option<Duration>,
    max_stdout_bytes: Option<usize>,
    text_pathspecs: Option<&[String]>,
) -> Result<Vec<u8>, CoreError> {
    // Delegate the spawn to the shared git authority (#1921, #2303), which
    // spawns with `current_dir(root)`. A missing root never reaches the
    // spawn: `load_diff_with_effective_base` rejects non-directories up
    // front (#3952), so the wrap arm below only reproduces the
    // `failed to run git diff: ...` text for other invocation failures.
    // The named timeout and cancellation errors pass through
    // unwrapped so the LSP refresh path can match them; the non-zero-exit
    // text below stays byte-identical.
    // `core.quotePath=true` pins the diff input contract (#3601): with the
    // user's `quotePath=false`, non-UTF-8 path bytes reached the lossy
    // stdout decode below and distinct file names collapsed onto one
    // U+FFFD string before any analysis saw them. Git's C-quoting keeps
    // those paths ASCII (`"src/pricing_\376.rs"`), so they survive the
    // decode distinct and the C-quoted parser form applies. ASCII-only
    // paths are unaffected, so existing fixtures and goldens see no
    // change.
    // The range is the one caller-derived argument; one starting with `-`
    // would be parsed as a diff option, so refuse it at the sink.
    if range.starts_with('-') {
        return Err(
            format!("refusing to diff `{range}`: a revision range cannot start with `-`; pass a revision or range such as `origin/main..HEAD`").into(),
        );
    }
    // The shared runner neutralizes ambient diff.orderFile with the
    // platform's null device (#5325, #9375).
    // `diff.renames=true` pins git's own default (#14193). With an ambient
    // `diff.renames=false` a renamed and edited file arrives as a deletion
    // plus a whole new file, so every line of it is read as added and probed
    // and the rename disclosure is lost; with `copies` a new file can arrive
    // as a copy section that carries only its difference from another file.
    // It is a config pin, not a flag, so a caller extra such as
    // `--no-renames` still decides for its own invocation.
    // The next three pins restore git's own defaults so the analyzed patch
    // and its identities do not depend on the machine (#15954):
    // `diff.indentHeuristic` (off, a sliding insertion is reported one line
    // later),
    // `diff.renameLimit` (below the rename count, each rename becomes a
    // deletion plus a whole new file) and `core.bigFileThreshold` (below a
    // source file's size, the file arrives as `Binary files differ`).
    let mut args: Vec<&str> = vec![
        "-c",
        "core.quotePath=true",
        "-c",
        "diff.renames=true",
        "-c",
        "diff.indentHeuristic=true",
        "-c",
        "diff.renameLimit=1000",
        "-c",
        "core.bigFileThreshold=512m",
        "diff",
    ];
    args.extend_from_slice(extra_args);
    // Analysis consumes source-coordinate patches, not human diff views.
    // Pin every caller, including worktree mode: helpers can suppress real
    // changes, textconv can invent source coordinates, and ambient context
    // can expand a one-line edit into a full-file payload (#3850). Git's
    // source/destination prefixes are also parser identity syntax: ambient
    // diff.noprefix can remove them, and the parser can only tell a real
    // b/ directory from a side prefix where the section gives evidence
    // (#4086, #20919). (diff.mnemonicPrefix only rewrites worktree/index
    // comparisons, never the <base>...HEAD range form issued here.) Append canonical
    // side prefixes after caller extras so neither repository config nor a
    // conflicting presentation extra can change file identity.
    // The context-line count is the one caller-selected presentation knob
    // (the appended pin wins over any same-named extra): analysis takes zero,
    // the PR-evidence packet takes three.
    // Ambient submodule ignore settings can hide a changed gitlink before
    // the parser's skipped-content disclosure sees it (#8209). Keep those
    // sections visible without analyzing the child repository's contents.
    // `--full-index` writes whole blob ids on the `index` line (#15954).
    // The abbreviated form follows `core.abbrev` and, unset, an automatic
    // length that grows with the object count, so a shallow CI clone and a
    // full local clone produced different patch bytes for one range.
    // `--diff-algorithm=myers` restores git's default hunk algorithm
    // (#15954): histogram or patience give different hunks, so different
    // changed lines, for an ambiguous edit. It is a flag, not a
    // `diff.algorithm` config pin, because a path's diff driver
    // (`*.rs diff=rust` with `diff.rust.algorithm` set) outranks the config
    // key and only the flag outranks the driver.
    let unified_arg = format!("--unified={unified}");
    args.extend_from_slice(&[
        "--no-ext-diff",
        "--full-index",
        "--diff-algorithm=myers",
        "--no-textconv",
        "--no-color",
        crate::git::SUBMODULE_POINTERS_ONLY,
        "--src-prefix=a/",
        "--dst-prefix=b/",
        unified_arg.as_str(),
        "--inter-hunk-context=0",
    ]);
    // `--text` outranks a `-diff` or `binary` attribute and a driver's
    // `binary` setting; it comes last so it also outranks `--binary`.
    if text_pathspecs.is_some() {
        args.push("--text");
    }
    args.push(range);
    if let Some(pathspecs) = text_pathspecs.filter(|pathspecs| !pathspecs.is_empty()) {
        args.push("--");
        args.extend(pathspecs.iter().map(String::as_str));
    }
    let output = match max_stdout_bytes {
        Some(limit) => crate::git::run_git_output_with_optional_deadline_and_limit(
            root,
            &args,
            git_timeout,
            limit,
        ),
        None => crate::git::run_git_output_with_deadline(root, &args, git_timeout),
    };
    let output = match output {
        Ok(output) => output,
        Err(err)
            if err.is_git_invocation_timeout()
                || crate::git::is_git_not_found_on_path(&err.to_string())
                || err.is_analysis_cancelled() =>
        {
            return Err(err);
        }
        Err(err) => {
            return Err(CoreError::message(format!("failed to run git diff: {err}")));
        }
    };
    if !output.status.success() {
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let raw_stderr = raw_stderr.trim();
        let hint = if raw_stderr.contains("no merge base") {
            no_merge_base_hint(root, range, git_timeout)
        } else if raw_stderr.contains("unknown revision or path not in the working tree") {
            format!(
                " The range `{}` names a revision Git cannot resolve: HEAD may be unborn or \
                 point at a missing branch, or the base is absent. Check `git rev-parse HEAD` \
                 and the base ref, then re-run.",
                crate::terminal_text::terminal_safe(range.to_string())
            )
        } else if git_stderr_names_promisor_fetch_failure(raw_stderr) {
            format!(" {}", promisor_fetch_repair(raw_stderr))
        } else if git_stderr_names_object_damage(raw_stderr) {
            format!(" {OBJECT_DAMAGE_REPAIR}")
        } else {
            // Unclassified failure: name the manual probe so the reader is not
            // left with raw git output and no next step (#9604 batch E).
            format!(
                ". Re-run `git -C {} diff {range}` to see Git's full error.",
                crate::terminal_text::terminal_safe(root.display().to_string())
            )
        };
        // Bound and escape the displayed stderr: it is user-visible, and an
        // unbounded raw dump can flood the terminal (same cap family as
        // `git_reason_line` below).
        let escaped = crate::terminal_text::terminal_safe(raw_stderr.to_string());
        let stderr = if escaped.chars().count() <= GIT_REASON_MAX_CHARS {
            escaped
        } else {
            let mut bounded: String = escaped.chars().take(GIT_REASON_MAX_CHARS).collect();
            bounded.push('…');
            bounded
        };
        return Err(format!("git diff failed: {stderr}{hint}").into());
    }

    // The text after a hunk header's closing `@@` follows the path's diff
    // driver, which no flag above can pin (#14230).
    let mut patch = output.stdout;
    section_heading::strip_hunk_section_headings(&mut patch);
    Ok(patch)
}

/// Name the cause and the repair when `<base>...HEAD` has no merge base.
///
/// Raw `fatal: origin/main...HEAD: no merge base` names neither. The usual
/// cause is a shallow clone, which is what `actions/checkout` produces by
/// default: the base and HEAD tips are present but the history joining
/// them was never fetched. Otherwise the two refs really are unrelated
/// histories and only a different base helps.
fn no_merge_base_hint(root: &Path, range: &str, git_timeout: Option<Duration>) -> String {
    let (base, head) = range.split_once("...").unwrap_or((range, "HEAD"));
    format!(
        ". {}",
        no_merge_base_diagnosis(root, base, head, git_timeout).0
    )
}

/// The cause and repair for a `<base>...<head>` range with no merge base, as
/// one sentence, plus whether the repair is unshallowing. Shared with the
/// first-pr range preflight (#4538) so both name the same cause.
pub(crate) fn no_merge_base_diagnosis(
    root: &Path,
    base: &str,
    head: &str,
    git_timeout: Option<Duration>,
) -> (String, bool) {
    if is_shallow_repository(root, git_timeout) {
        let text = format!(
            "This is a shallow clone, so `{base}` and `{head}` {SHALLOW_NO_MERGE_BASE_REPAIR}"
        );
        (text, true)
    } else {
        let text = format!(
            "`{base}` and `{head}` share no commit (unrelated histories; the analysis did \
             not run). Pass `--base <ref>` for a ref on `{head}`'s history."
        );
        (text, false)
    }
}

/// The fixed tail of the shallow-clone verdict of [`no_merge_base_diagnosis`].
/// Every producer of that verdict ends its error with the diagnosis, so the
/// tail is the verdict's own terminal marker.
const SHALLOW_NO_MERGE_BASE_REPAIR: &str = "share no fetched history (the analysis did not run). \
     Fetch the full history with `git fetch --unshallow` (in GitHub Actions, set `fetch-depth: 0` \
     on actions/checkout), then re-run.";

/// Whether an error's innermost text carries the shallow-clone verdict of
/// [`no_merge_base_diagnosis`] (#15321). This reads the verdict the owner
/// already reached when the failure was produced rather than re-probing the
/// repository later. It is still a text contract, not a typed kind: it holds
/// because every producer ends its error with the diagnosis. The match is
/// anchored to the end, so a root path or ref name embedded earlier in the
/// text (for example in the unclassified `git -C <root> diff` hint, which
/// ends differently) cannot trigger it.
pub(crate) fn names_shallow_no_merge_base(error_text: &str) -> bool {
    error_text.ends_with(SHALLOW_NO_MERGE_BASE_REPAIR)
}

/// Whether `root` is a shallow clone. `false` when Git cannot answer, so a
/// failed probe never invents a shallow-clone diagnosis.
pub(crate) fn is_shallow_repository(root: &Path, git_timeout: Option<Duration>) -> bool {
    matches!(shallow_probe(root, git_timeout), Ok(true))
}

/// [`is_shallow_repository`] with an unanswered probe kept apart from "no".
fn shallow_probe(root: &Path, git_timeout: Option<Duration>) -> Result<bool, Unanswered> {
    let output = probe_git(root, &["rev-parse", "--is-shallow-repository"], git_timeout)?;
    Ok(output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true")
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "Test asserts an expected error variant via `.expect_err(\"why\")`; the closure-style helper makes the expected failure mode part of the assertion message."
)]
mod tests;
