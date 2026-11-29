use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core_error::CoreError;
use crate::domain::LanguageId;

mod base_advice;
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
    Ok(LoadedDiff {
        text,
        effective_base: Some(base),
        resolved_base_commit,
        merge_base_origin: None,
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
        });
    }

    let origin = worktree_diff_origin(root, &base, git_timeout)?;
    let text = run_git_diff(root, &origin, &["--submodule=short"], git_timeout, None)?;
    Ok(LoadedDiff {
        text,
        effective_base: Some(base),
        resolved_base_commit,
        // The origin IS the merge base of `base` and `HEAD` (see
        // `worktree_diff_origin`); naming it again from a fresh probe would
        // spawn the identical command and could even name a different merge
        // base than the one this diff used (#7716).
        merge_base_origin: Some(origin),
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

type WorktreeOriginCache =
    std::collections::HashMap<(PathBuf, Option<String>), WorktreeOriginCacheEntry>;

static WORKTREE_ORIGIN_CACHE: std::sync::Mutex<Option<WorktreeOriginCache>> =
    std::sync::Mutex::new(None);

/// Cache-slot key: the workspace root plus the configured base argument (the
/// LSP may carry a session-configured base; `None` means default-base
/// resolution). The tuple key keeps non-UTF-8 roots distinct (`Path::display`
/// would lossily collapse them); the stored entry, not the key, carries the
/// identity shas, so a stale entry can only be served after its shas verify.
#[cfg(test)]
pub(crate) static WORKTREE_ORIGIN_CACHE_HITS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn worktree_origin_cache_hits() -> usize {
    WORKTREE_ORIGIN_CACHE_HITS.load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
static WORKTREE_ORIGIN_CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serializes the origin-cache tests: the hit counter is process-global, so
/// concurrent cache tests would race each other's deltas.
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
            // Re-derive the default-base selection from fresh candidate
            // existence + commits; hit only when the selection (name AND
            // commit) and HEAD all match what the entry was captured under.
            let (selected, selected_sha) = probe_default_base_selection(root, git_timeout)?;
            let head_sha = probe_head_commit_sha(root, git_timeout)?;
            selected == entry.effective_base
                && selected_sha == entry.base_sha
                && head_sha == entry.head_sha
        }
    };
    if verified {
        #[cfg(test)]
        WORKTREE_ORIGIN_CACHE_HITS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
            "the working-tree diff from `{base}` cannot start: {PROMISOR_FETCH_REPAIR}"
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
        return resolve_default_base(root, git_timeout)
            .map(|resolved| (resolved, None))
            .map_err(|err| {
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
                core_error_for_git_root_probe(probe, root, err)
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
            Err(CoreError::base_unresolvable(format!(
                "the base `{explicit}` does not resolve to a commit (the analysis did not \
                 run). {fetch}, or choose another ref this repository has (`git branch --all` \
                 lists its branches)."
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
/// Default-base probes treat any git spawn failure as "ref absent". This
/// classification is the single place that puts missing git, a non-repository
/// root, Git's dubious-ownership refusal, and an unanswered probe back into
/// distinct messages.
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

pub(crate) fn not_a_work_tree_message(root: &Path) -> String {
    // The remedy leads and the root path trails: clients that bound this text
    // (the LSP `window/showMessage` warning keeps 240 characters) then shorten
    // the cause, never the remedy.
    format!(
        "This root is not inside a Git work tree (the analysis did not run). Run from inside a \
         repository or pass `--root <path>` to one; `{}` works without Git history. \
         Root: `{}`",
        crate::domain::WHOLE_REPO_PILOT_COMMAND,
        root.display(),
    )
}

/// The refusal for a bare repository: it is a repository, but it has no
/// checked-out source for the analysis to read, so the next action is a
/// work tree, not "run inside a repository" (#14104). The work-tree route
/// has one owner: bound to the repository, and aware of an empty repository.
pub(crate) fn bare_repository_message(root: &Path) -> String {
    format!(
        "This root is a bare Git repository with no work tree (the analysis did not run). \
         {}, then pass `--root <path>` to that work tree. Root: `{}`",
        crate::work_tree_route::bare_root_work_tree_route_or_plain(root),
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
        PROMISOR_FETCH_REPAIR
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
    // Step 1: ask the remote itself what its default branch is.
    if let Some(remote_head) = git_symbolic_ref_quiet(root, "refs/remotes/origin/HEAD", git_timeout)
    {
        // symbolic-ref returns e.g. "refs/remotes/origin/master"; convert to
        // the tracking ref form "origin/master".
        if let Some(stripped) = remote_head.strip_prefix("refs/remotes/") {
            let candidate = stripped.to_string();
            if git_ref_exists(root, &candidate, git_timeout) {
                return Ok(candidate);
            }
        }
    }

    // Steps 2-5: explicit fallbacks verified with rev-parse.
    for candidate in &["origin/main", "origin/master", "main", "master"] {
        if git_ref_exists(root, candidate, git_timeout) {
            return Ok((*candidate).to_string());
        }
    }

    // Fail closed: nothing resolves — emit a named, actionable message.
    // This is distinct from "analyzed and found nothing": the analysis did
    // not run because there was no base to diff against.
    Err(format!(
        "could not resolve a default base (no origin/main, origin/master, or local main/master \
         found).{} Pass `--base <ref>` to diff against a specific ref, or run \
         `{}` for whole-repository exploration.",
        default_base_failure_context(root, git_timeout),
        crate::domain::WHOLE_REPO_PILOT_COMMAND,
    ))
}

/// The check-time default-base failure, for doctor: `Some(message)` when a
/// bare `ripr check` here would stop because no default base resolves (a
/// shallow CI checkout that fetched only its own commit, a repository whose
/// default branch is neither `main` nor `master` and has no `origin/HEAD`).
/// The message is the one `ripr check` prints, from the same candidate
/// search, so doctor can never name a different base than the loader uses.
///
/// Callers establish first that `HEAD` resolves: a probe Git never answered
/// reads here as "no candidate", which is only evidence once Git is known to
/// answer for this root.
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

/// Repository facts that explain why no default base resolved and which
/// `--base` would work: an unborn HEAD has nothing to diff, a shallow CI
/// checkout never fetched its base branch, and a repository whose default
/// branch is not `main`/`master` (`trunk`, `develop`) names its branches.
/// Empty when none applies or Git cannot answer.
fn default_base_failure_context(root: &Path, git_timeout: Option<Duration>) -> String {
    match probe_head_ref_state(root, git_timeout) {
        HeadRefState::Unreadable(message) => return format!(" {message}"),
        HeadRefState::Unborn => {
            return " This repository has no commits yet; analyze the staged first \
                commit with `--base HEAD --worktree`, or commit once to get a default base."
                .to_string();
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
    // Full ref names, shortened here: `%(refname:short)` abbreviates any
    // remote's `HEAD` pointer to the bare remote name, which is no branch.
    .filter(|name| !name.ends_with("/HEAD"))
    .filter_map(|name| {
        name.strip_prefix("refs/heads/")
            .or_else(|| name.strip_prefix("refs/remotes/"))
            .map(str::to_string)
    })
    // The current branch cannot be its own base.
    .filter(|name| !current.contains(name))
    .collect::<Vec<_>>();
    // `base...HEAD` needs a merge base, so only a branch that shares history
    // with HEAD is offered as a working `--base`. The probe is bounded; past
    // the cap, "no branch shares history" would be unproven, so it stays
    // unsaid.
    const MERGE_BASE_PROBE_CAP: usize = 64;
    let all_checked = others.len() <= MERGE_BASE_PROBE_CAP;
    let mut related = Vec::new();
    let mut unrelated = Vec::new();
    for name in others.into_iter().take(MERGE_BASE_PROBE_CAP) {
        let shares_history = crate::git::run_git_output_with_deadline(
            root,
            &["merge-base", name.as_str(), "HEAD"],
            git_timeout,
        )
        .is_ok_and(|output| output.status.success());
        if shares_history {
            related.push(name);
            if related.len() == 5 {
                break;
            }
        } else {
            unrelated.push(name);
        }
    }
    let listed = |names: &[String]| {
        names
            .iter()
            .take(5)
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let branch_context = match (related.first(), unrelated.is_empty(), current.first()) {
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

/// Run `git symbolic-ref --quiet <refname>` and return the target on success.
/// Returns `None` when the ref does not exist or is not symbolic (exit ≠ 0),
/// and — fail-closed (#2303) — when the invocation cannot complete within
/// `git_timeout` (a timed-out probe is never mistaken for a resolved ref).
fn git_symbolic_ref_quiet(
    root: &Path,
    refname: &str,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["symbolic-ref", "--quiet", refname],
        git_timeout,
    )
    .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        None
    }
}

/// Return `true` when `git rev-parse --verify --quiet <refname>` succeeds,
/// meaning the ref genuinely exists in the repository.
fn git_ref_exists(root: &Path, refname: &str, git_timeout: Option<Duration>) -> bool {
    git_ref_output(root, refname, git_timeout).is_some_and(|out| out.status.success())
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
        return "This repository has no commits yet, so no revision can resolve: commit once, \
         then re-run"
            .to_string();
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
    if let Some(advice) = qualified_remote_advice(missing_ref, remotes.as_deref()) {
        return advice;
    }
    let plain_branch = branch_like && !missing_ref.contains('/');
    match remotes.as_deref() {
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
pub fn working_tree_has_tracked_changes(root: &Path) -> bool {
    match working_tree_probe(root) {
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
) -> AnalyzedRevisions {
    let base_commit = loaded_base_commit
        .map(str::to_string)
        .filter(|commit| !commit.is_empty())
        .or_else(|| resolve_base_commit(root, Some(base), git_timeout));
    let head_commit = resolve_base_commit(root, Some("HEAD"), git_timeout);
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
    }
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
/// bounded git consumers. It applies to [`working_tree_has_tracked_changes`],
/// which carries no caller-supplied `git_timeout`; callers that hold one
/// (pilot) pass it to [`probe_working_tree_tracked_changes_within`].
const WORKING_TREE_PROBE_DEADLINE: Duration = Duration::from_mins(1);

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
/// During an interrupted rebase, merge, or cherry-pick, the worktree can
/// contain conflict markers; a rebase may also leave `HEAD` at an ephemeral
/// replay commit. The diff may still be loadable, but presenting its findings
/// without this context would make the result look more authoritative than
/// the input warrants. The probe is fail-closed: an unavailable git invocation
/// does not fabricate an in-progress operation.
fn warn_if_git_operation_in_progress(root: &Path, git_timeout: Option<Duration>) {
    if let Some(operation) = git_operation_in_progress(root, git_timeout) {
        eprintln!("{}", git_operation_warning(operation));
    }
}

/// Return the first active Git operation marker, if one can be resolved.
///
/// `git rev-parse --git-path` is intentional instead of `root/.git/<marker>`:
/// linked worktrees may use a `.git` file and Git can place operation state in
/// a worktree-specific git directory.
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
        ],
        git_timeout,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }

    let operations = [
        GitOperation::RebaseMerge,
        GitOperation::RebaseApply,
        GitOperation::Merge,
        GitOperation::CherryPick,
    ];
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .zip(operations)
        .find_map(|(path, operation)| {
            let path = path.trim();
            (!path.is_empty() && root.join(path).exists()).then_some(operation)
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitOperation {
    RebaseMerge,
    RebaseApply,
    Merge,
    CherryPick,
}

/// Doctor's advisory for an interrupted Git operation, or `None` when none is
/// in progress (or Git did not answer). It shares the marker probe with the
/// check-time warning so the two surfaces cannot disagree, and states the next
/// step once: finish or abort the operation, then rerun.
pub(crate) fn git_operation_advisory(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    let operation = git_operation_in_progress(root, git_timeout)?;
    let (name, finish, abort) = match operation {
        GitOperation::RebaseMerge | GitOperation::RebaseApply => {
            ("rebase", "git rebase --continue", "git rebase --abort")
        }
        GitOperation::Merge => ("merge", "git merge --continue", "git merge --abort"),
        GitOperation::CherryPick => (
            "cherry-pick",
            "git cherry-pick --continue",
            "git cherry-pick --abort",
        ),
    };
    Some(format!(
        "this repository is mid-{name}: while conflict markers remain, `ripr check` does not read \
         their regions as changes and exits 2 (analysis incomplete); \
         finish it (`{finish}`) or abort it (`{abort}`), then rerun `ripr check`"
    ))
}

fn git_operation_warning(operation: GitOperation) -> String {
    let (operation, context) = match operation {
        GitOperation::RebaseMerge | GitOperation::RebaseApply => (
            "rebase",
            "HEAD may identify an ephemeral replay commit and the working tree may contain conflict markers",
        ),
        GitOperation::Merge => ("merge", "the working tree may contain conflict markers"),
        GitOperation::CherryPick => (
            "cherry-pick",
            "the working tree may contain conflict markers",
        ),
    };
    format!("ripr: git repository is mid-{operation}; {context}. Results may be distorted.")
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
    // `diff.orderFile=/dev/null` neutralizes ambient file ordering (#5325):
    // a dangling user orderfile otherwise aborts the diff before any
    // analysis runs, and a live one only reorders output the parser does
    // not need ordered. An empty value is NOT an off switch — git fails
    // reading orderfile `''` — while /dev/null holds no patterns on any
    // platform git runs (verified on git-for-Windows 2.47.1, which maps it
    // to NUL; the hostile-config test pins the behavior everywhere it runs).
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
        "diff.orderFile=/dev/null",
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
    // diff.noprefix can remove them, so a real path such as b/identity.rs
    // can collapse onto identity.rs after the parser strips the expected b/
    // side prefix (#4086). (diff.mnemonicPrefix only rewrites worktree/index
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
            format!(" {PROMISOR_FETCH_REPAIR}")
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
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--is-shallow-repository"],
        git_timeout,
    )
    .is_ok_and(|output| {
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
    })
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "Test asserts an expected error variant via `.expect_err(\"why\")`; the closure-style helper makes the expected failure mode part of the assertion message."
)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    #[test]
    fn lossy_owned_utf8_moves_valid_git_diff_bytes() -> Result<(), String> {
        // Valid UTF-8 Git diff bytes use `String::from_utf8` (move) rather than
        // borrowing the full buffer for `from_utf8_lossy` (#5000).
        let bytes = b"diff --git a/x b/x\n".to_vec();
        let expected = String::from_utf8(bytes.clone()).map_err(|err| err.to_string())?;
        assert_eq!(lossy_owned_utf8(bytes), expected);
        Ok(())
    }

    #[test]
    fn lossy_owned_utf8_replaces_invalid_utf8_once() {
        assert_eq!(lossy_owned_utf8(vec![0xff, b'a']), "\u{FFFD}a");
    }

    #[test]
    fn pr_evidence_diff_range_forwards_its_deadline_to_git() -> Result<(), String> {
        // #4363: a zero deadline is refused before spawn with the named
        // timeout error. Dropping the deadline would instead report the
        // missing root as a spawn failure, which this rejects.
        let missing = std::env::temp_dir().join(format!(
            "ripr-pr-evidence-diff-deadline-missing-{}",
            std::process::id()
        ));
        match load_pr_evidence_diff_range_within(&missing, "HEAD~1", "HEAD", Duration::from_mins(5))
        {
            Err(err) if !err.starts_with("git_invocation_timeout:") => {}
            other => return Err(format!("control: expected a spawn failure, got {other:?}")),
        }
        match load_pr_evidence_diff_range_within(&missing, "HEAD~1", "HEAD", Duration::ZERO) {
            Err(err) if err.starts_with("git_invocation_timeout:") => Ok(()),
            other => Err(format!("zero deadline must be refused, got {other:?}")),
        }
    }

    /// Best-effort temp-dir teardown. The `io::Result` is matched with `if let`
    /// so a `#[must_use]` cleanup failure is an explicit ignore.
    fn ignore_remove_dir_all(path: &Path) {
        if let Ok(()) = fs::remove_dir_all(path) {}
    }

    #[test]
    fn git_root_probe_prefers_missing_git_over_unresolved_base() {
        let probe = classify_git_root_probe(Err(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE));
        assert_eq!(probe, GitRootProbe::GitNotFoundOnPath);
        assert_eq!(
            message_for_git_root_probe(probe, Path::new("/repo")).as_deref(),
            Some(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE)
        );
        assert!(
            !crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.contains("could not resolve a default base"),
            "PATH diagnosis must not fall through to the default-base text"
        );
        assert!(
            !crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.contains("Pass `--base"),
            "PATH diagnosis must not send the user to `--base`"
        );
    }

    #[test]
    fn git_root_probe_names_a_non_repo_after_git_ran() {
        assert_eq!(
            classify_git_root_probe(Ok(false)),
            GitRootProbe::NotAWorkTree
        );
        let message =
            message_for_git_root_probe(GitRootProbe::NotAWorkTree, Path::new("/tmp/not-a-repo"));
        assert!(
            message
                .as_deref()
                .is_some_and(|text| text.contains("is not inside a Git work tree")),
            "expected the work-tree diagnosis, got: {message:?}"
        );
        assert!(
            message
                .as_deref()
                .is_some_and(|text| !text.contains("git was not found on PATH")),
            "a git that ran must not steal the PATH diagnosis: {message:?}"
        );
    }

    #[test]
    fn git_root_probe_does_not_invent_a_cause_when_git_ran_inside_a_work_tree() {
        assert_eq!(classify_git_root_probe(Ok(true)), GitRootProbe::Unanswered);
        assert!(
            message_for_git_root_probe(GitRootProbe::Unanswered, Path::new("/repo")).is_none(),
            "an answered work tree must keep the original default-base error"
        );
    }

    #[test]
    fn git_root_probe_does_not_invent_a_cause_on_timeout() {
        let probe = classify_git_root_probe(Err(
            "git_invocation_timeout: git -C /repo [\"rev-parse\"] exceeded 100ms",
        ));
        assert_eq!(probe, GitRootProbe::Unanswered);
        assert!(
            message_for_git_root_probe(probe, Path::new("/repo")).is_none(),
            "a timeout must not be remapped to missing git or a non-repo"
        );
    }

    #[test]
    fn load_diff_from_file_returns_content() -> std::io::Result<()> {
        let dir = unique_fixture_root("load-diff-test")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let diff_file = dir.join("test.diff");
        fs::write(&diff_file, "test content")?;

        let result = load_diff(&dir, None, Some(&diff_file), None);
        assert_eq!(result.as_deref(), Ok("test content"));

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn directory_diff_path_names_the_directory_cause_not_the_os_error() -> std::io::Result<()> {
        // #4376(c): a directory passed as the diff file must be named as a
        // directory, not surfaced as the OS read error ("Access is denied"
        // on Windows, "Is a directory" on Unix).
        let dir = unique_fixture_root("load-diff-directory")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(dir.join("crates"))?;
        let as_diff = dir.join("crates");

        let result = load_diff(&dir, None, Some(&as_diff), None);
        ignore_remove_dir_all(&dir);
        let Err(message) = result else {
            return Err(std::io::Error::other(
                "a directory --diff path must fail to load",
            ));
        };
        assert!(
            message.contains("is a directory, not a unified diff file"),
            "directory cause must be named: {message}"
        );
        assert!(
            message.contains(&as_diff.display().to_string()),
            "the offending path must be named: {message}"
        );
        assert!(
            !message.contains("os error"),
            "the OS error text must not stand in for the cause: {message}"
        );
        Ok(())
    }

    #[test]
    fn diff_file_with_non_utf8_content_loads_like_the_git_route() -> std::io::Result<()> {
        // A Latin-1 line in an unrelated changed file used to refuse the
        // whole `--diff` input ("stream did not contain valid UTF-8") that
        // the git-run route decodes lossily.
        let dir = unique_fixture_root("load-diff-non-utf8")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let diff_path = dir.join("change.diff");
        fs::write(
            &diff_path,
            b"diff --git a/notes.txt b/notes.txt\n--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-caf\xe9\n+caf\xe9s\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-fn a() -> bool { 1 > 0 }\n+fn a() -> bool { 1 >= 0 }\n",
        )?;

        let result = load_diff(&dir, None, Some(&diff_path), None);
        ignore_remove_dir_all(&dir);
        let text = result.map_err(std::io::Error::other)?;
        assert!(text.contains("-caf\u{fffd}\n+caf\u{fffd}s\n"), "{text}");
        let files = crate::analysis::diff::parse_unified_diff(&text);
        let rust = files
            .iter()
            .find(|file| file.path == std::path::Path::new("src/lib.rs"))
            .ok_or_else(|| std::io::Error::other("rust file missing from parsed diff"))?;
        assert_eq!(rust.added_lines[0].text, "fn a() -> bool { 1 >= 0 }");
        Ok(())
    }

    #[test]
    fn diff_file_with_raw_non_utf8_path_fails_closed() -> std::io::Result<()> {
        // `quotePath=false` emits raw path bytes; a lossy decode would merge
        // `p_\xff.rs` and `p_\xfe.rs` onto one U+FFFD path (#3601).
        let git_diff = b"diff --git a/src/p_\xff.rs b/src/p_\xff.rs\n--- a/src/p_\xff.rs\n+++ b/src/p_\xff.rs\n@@ -1 +1 @@\n-a\n+b\n".to_vec();
        let plain_diff = b"--- src/p_\xfe.rs\n+++ src/p_\xfe.rs\n@@ -1 +1 @@\n-a\n+b\n".to_vec();
        for bytes in [git_diff, plain_diff] {
            let Err(message) = decode_diff_text("diff from stdin", bytes) else {
                return Err(std::io::Error::other(
                    "a raw non-UTF-8 path must fail closed",
                ));
            };
            assert!(message.contains("core.quotePath=true"), "{message}");
        }
        // C-quoted paths are ASCII, so only the hunk payload decodes lossily.
        let quoted =
            b"diff --git \"a/src/p_\\377.rs\" \"b/src/p_\\377.rs\"\n@@ -1 +1 @@\n-caf\xe9\n+b\n"
                .to_vec();
        let text = decode_diff_text("diff from stdin", quoted).map_err(std::io::Error::other)?;
        assert!(text.contains("-caf\u{fffd}"), "{text}");
        Ok(())
    }

    /// The bytes Windows PowerShell 5.1 writes for `git diff > change.diff`:
    /// a byte-order mark, UTF-16 units, and CRLF line ends.
    fn utf16_diff_bytes(text: &str, bom: [u8; 2], unit_bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
        let mut bytes = bom.to_vec();
        for unit in text.replace('\n', "\r\n").encode_utf16() {
            bytes.extend(unit_bytes(unit));
        }
        bytes
    }

    const UTF16_CASE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-fn a() -> bool { 1 > 0 }\n+fn a() -> bool { \"caf\u{e9} \u{1d11e}\"; 1 >= 0 }\n";

    #[test]
    fn utf16_diff_with_a_byte_order_mark_decodes_to_its_exact_text() -> std::io::Result<()> {
        // #15907. The astral character proves surrogate pairs decode, not
        // only the ASCII half of each unit. The mark itself is dropped.
        let expected = UTF16_CASE_DIFF.replace('\n', "\r\n");
        for (bom, unit_bytes) in [
            ([0xFF, 0xFE], u16::to_le_bytes as fn(u16) -> [u8; 2]),
            ([0xFE, 0xFF], u16::to_be_bytes),
        ] {
            let bytes = utf16_diff_bytes(UTF16_CASE_DIFF, bom, unit_bytes);
            // Fixture check: these bytes are not the UTF-8 spelling.
            assert_ne!(bytes, expected.as_bytes());
            let text = decode_diff_text("diff from stdin", bytes).map_err(std::io::Error::other)?;
            assert_eq!(text, expected);
        }
        Ok(())
    }

    #[test]
    fn utf16_diff_that_cannot_decode_exactly_fails_closed() -> std::io::Result<()> {
        let whole = utf16_diff_bytes(UTF16_CASE_DIFF, [0xFF, 0xFE], u16::to_le_bytes);
        let truncated = whole[..whole.len() - 1].to_vec();
        // A lone high surrogate in a path: a lossy decode would merge it
        // with every other undecodable name.
        let mut unpaired = vec![0xFF, 0xFE];
        for unit in "--- a/src/p_".encode_utf16().chain([0xD800]) {
            unpaired.extend(unit.to_le_bytes());
        }
        for bytes in [truncated, unpaired] {
            let Err(message) = decode_diff_text("diff file change.diff", bytes) else {
                return Err(std::io::Error::other("inexact UTF-16 must fail closed"));
            };
            assert!(
                message.starts_with("failed to read diff file change.diff: "),
                "{message}"
            );
            assert!(message.contains("git diff --output=<file>"), "{message}");
        }
        Ok(())
    }

    #[test]
    fn utf8_diff_is_not_read_as_utf16() -> std::io::Result<()> {
        // Negative control: a UTF-8 BOM and a first byte that is half of a
        // UTF-16 mark both stay on the byte-preserving UTF-8 route.
        let mut with_utf8_bom = b"\xef\xbb\xbf".to_vec();
        with_utf8_bom.extend(UTF16_CASE_DIFF.as_bytes());
        let text = decode_diff_text("diff from stdin", with_utf8_bom.clone())
            .map_err(std::io::Error::other)?;
        assert_eq!(text.as_bytes(), with_utf8_bom);
        let lone_ff = b"\xff--- not a mark\n".to_vec();
        let text = decode_diff_text("diff from stdin", lone_ff).map_err(std::io::Error::other)?;
        assert_eq!(text, "\u{fffd}--- not a mark\n");
        Ok(())
    }

    #[test]
    fn missing_diff_file_keeps_the_os_read_error() -> std::io::Result<()> {
        // #4376(c) negative control: a path that is not a directory keeps the
        // OS error, so genuine read failures (missing file, ACL denial) are
        // still reported as read failures rather than as the directory cause.
        let dir = unique_fixture_root("load-diff-missing")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let missing = dir.join("absent.diff");

        let result = load_diff(&dir, None, Some(&missing), None);
        ignore_remove_dir_all(&dir);
        let Err(message) = result else {
            return Err(std::io::Error::other("a missing diff file must fail"));
        };
        assert!(
            message.starts_with("failed to read diff file "),
            "{message}"
        );
        assert!(
            message.contains("or `-` to read the diff from stdin"),
            "{message}"
        );
        assert!(message.contains("os error"), "{message}");
        assert!(!message.contains("is a directory"), "{message}");
        Ok(())
    }

    // The ambient side-prefix and caller-extras controls for the loader's
    // `--src-prefix=a/`/`--dst-prefix=b/` identity pins live in
    // `super::contract_tests`, the owner for the Git source-patch contract
    // (#3850, #4086): they need the shared `Repo` fixture, its hostile-config
    // helper and the Windows readonly-bit teardown, none of which this
    // module's local fixture helpers provide.

    #[test]
    #[cfg(unix)]
    fn given_quote_path_disabled_repo_when_diff_loaded_then_non_ascii_paths_keep_identity()
    -> std::io::Result<()> {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // #3601: with the repo's `core.quotePath=false`, two distinct
        // non-UTF-8 file names reached the loader's lossy UTF-8 decode as
        // one U+FFFD-collapsed string and their changes merged. The
        // loader pins `core.quotePath=true`, so git's own C-quoting
        // carries all non-ASCII names through the decode: valid UTF-8
        // names reconstruct their on-disk identity, and distinct
        // invalid-byte names stay distinct.
        let dir = unique_fixture_root("diff-quote-path-distinct")?;
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["config", "core.quotePath", "false"])?;
        fs::write(dir.join("base.rs"), "pub fn base() -> u32 { 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "base", "--quiet"])?;
        let base = {
            let output =
                crate::git::run_git_output_with_deadline(&dir, &["rev-parse", "HEAD"], None)
                    .map_err(std::io::Error::other)?;
            if !output.status.success() {
                return Err(std::io::Error::other("git rev-parse HEAD failed"));
            }
            String::from_utf8(output.stdout)
                .map_err(|err| std::io::Error::other(err.to_string()))?
                .trim()
                .to_string()
        };

        let first = dir.join(OsStr::from_bytes(b"pricing_\xff.rs"));
        let second = dir.join(OsStr::from_bytes(b"pricing_\xfe.rs"));
        fs::write(&first, "pub fn first() -> u32 { 1 }\n")?;
        fs::write(&second, "pub fn second() -> u32 { 2 }\n")?;
        fs::write(dir.join("café.rs"), "pub fn third() -> u32 { 3 }\n")?;
        run_git_checked(&dir, &["add", "-A"])?;
        run_git_checked(&dir, &["commit", "-m", "non-ascii filenames", "--quiet"])?;

        let diff = load_diff_range(&dir, &base, "HEAD").map_err(std::io::Error::other)?;
        let files = super::super::parse::parse_unified_diff(&diff);
        let mut paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
        paths.sort();

        assert_eq!(
            paths.len(),
            3,
            "distinct non-ASCII names must not collapse at decode: {paths:?} from:\n{diff}"
        );
        assert!(
            paths
                .iter()
                .any(|path| path.as_os_str().as_bytes() == "café.rs".as_bytes()),
            "valid UTF-8 names must decode to their on-disk identity: {paths:?}"
        );
        let invalid: Vec<&PathBuf> = paths
            .iter()
            .filter(|path| {
                path.as_os_str().as_bytes().starts_with(b"pricing_")
                    && path.as_os_str().as_bytes().ends_with(b".rs")
            })
            .collect();
        assert_eq!(
            invalid.len(),
            2,
            "distinct invalid-byte names must stay distinct: {paths:?}"
        );
        assert!(
            invalid
                .iter()
                .any(|path| path.as_os_str().as_bytes() == b"pricing_\xff.rs")
                && invalid
                    .iter()
                    .any(|path| path.as_os_str().as_bytes() == b"pricing_\xfe.rs"),
            "raw invalid bytes must remain distinct in parsed paths: {paths:?}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn given_quote_path_disabled_repo_when_diff_loaded_then_raw_byte_and_mimic_names_stay_distinct()
    -> std::io::Result<()> {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // #3609: an invalid-byte file name and a valid-UTF-8 name that
        // literally spells the octal escape text (`pricing_\377.rs`) are two
        // distinct files. A string-contract decoder renders both as the same
        // octal residue, so their changes merge in the parser's path-keyed
        // map. Decoding through the path type keeps the raw byte native on
        // Unix, so both identities stay byte-distinct end to end, and valid
        // UTF-8 names keep their on-disk identity.
        let dir = unique_fixture_root("diff-raw-byte-vs-mimic-distinct")?;
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["config", "core.quotePath", "false"])?;
        fs::write(dir.join("base.rs"), "pub fn base() -> u32 { 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "base", "--quiet"])?;
        let base = {
            let output =
                crate::git::run_git_output_with_deadline(&dir, &["rev-parse", "HEAD"], None)
                    .map_err(std::io::Error::other)?;
            if !output.status.success() {
                return Err(std::io::Error::other("git rev-parse HEAD failed"));
            }
            String::from_utf8(output.stdout)
                .map_err(|err| std::io::Error::other(err.to_string()))?
                .trim()
                .to_string()
        };

        let raw_byte = dir.join(OsStr::from_bytes(b"pricing_\xff.rs"));
        // The mimic's name carries the literal backslash characters, not the
        // escaped byte: `pricing_\377.rs` spelled with ordinary ASCII.
        let mimic = dir.join(OsStr::from_bytes(b"pricing_\\377.rs"));
        fs::write(&raw_byte, "pub fn raw_byte() -> u32 { 1 }\n")?;
        fs::write(&mimic, "pub fn mimic() -> u32 { 2 }\n")?;
        fs::write(dir.join("café.rs"), "pub fn third() -> u32 { 3 }\n")?;
        run_git_checked(&dir, &["add", "-A"])?;
        run_git_checked(
            &dir,
            &[
                "commit",
                "-m",
                "raw byte and residue-mimic filenames",
                "--quiet",
            ],
        )?;

        let diff = load_diff_range(&dir, &base, "HEAD").map_err(std::io::Error::other)?;
        let files = super::super::parse::parse_unified_diff(&diff);
        let mut paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
        paths.sort();

        assert_eq!(
            paths.len(),
            3,
            "the raw-byte name and its residue mimic must stay distinct: {paths:?} from:\n{diff}"
        );
        assert!(
            paths
                .iter()
                .any(|path| path.as_os_str().as_bytes() == b"pricing_\xff.rs"),
            "the raw-byte name must keep byte 0xFF in its decoded identity: {paths:?}"
        );
        assert!(
            paths
                .iter()
                .any(|path| path.as_os_str().as_bytes() == b"pricing_\\377.rs"),
            "the literal mimic name must keep its own text identity: {paths:?}"
        );
        assert!(
            paths
                .iter()
                .any(|path| path.as_os_str().as_bytes() == "café.rs".as_bytes()),
            "valid UTF-8 names must keep their on-disk identity: {paths:?}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn load_diff_with_missing_file_returns_error() -> std::io::Result<()> {
        let result = load_diff(
            &std::env::current_dir()?,
            None,
            Some(&PathBuf::from("/nonexistent/path/to/file")),
            None,
        );
        result.expect_err("expected diff load to fail for missing file");
        Ok(())
    }

    // RIPR-SPEC-0084: resolution tests using real temp git repos.

    /// Helper: initialise a git repo, create an initial commit, and return the
    /// repo root. Uses `--initial-branch` if available; falls back to renaming
    /// the default branch via `git symbolic-ref`.
    /// A unique fixture root, so two concurrent or overlapping suite runs cannot
    /// share a git repo.
    ///
    /// Fixed names are unsafe here beyond the obvious collision: the cleanup
    /// ignores a failed `fs::remove_dir_all`, and on Windows that cannot delete
    /// a git object store whose files are read-only, so a half-deleted repo
    /// would be silently reused by the next run.
    fn unique_fixture_root(name: &str) -> std::io::Result<PathBuf> {
        let dir = unique_fixture_path(name);
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// A unique fixture path that is **not** created, for fixtures that need the
    /// path to be something other than a directory.
    fn unique_fixture_path(name: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "ripr-{name}-{}-{stamp}-{counter}",
            std::process::id()
        ))
    }

    /// Run one git command and fail with its stderr if it does not succeed.
    ///
    /// `Command::output()?` only propagates a *spawn* failure. A git command
    /// that runs and exits nonzero must not be ignored: the fixture would return
    /// `Ok(())` having produced a repo with no commit and no refs, and every
    /// assertion downstream would then fail for a reason unrelated to what it
    /// tests.
    fn run_git_checked(dir: &Path, args: &[&str]) -> std::io::Result<String> {
        // A hook-launched test inherits `GIT_DIR`/`GIT_WORK_TREE`, which
        // would point these fixture commands at the caller's repository.
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
        Err(std::io::Error::other(format!(
            "git {args:?} in {} failed with {:?}: {}{}",
            dir.display(),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        )))
    }

    fn init_git_repo(dir: &Path, branch: &str) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        // Try --initial-branch first (git >= 2.28); fall back to symbolic-ref.
        if run_git_checked(dir, &["init", "--initial-branch", branch]).is_err() {
            run_git_checked(dir, &["init"])?;
            run_git_checked(
                dir,
                &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
            )?;
        }
        run_git_checked(dir, &["config", "user.email", "test@example.com"])?;
        run_git_checked(dir, &["config", "user.name", "Test"])?;
        // Signing would make the fixture depend on host gpg configuration.
        run_git_checked(dir, &["config", "commit.gpgsign", "false"])?;
        // Create an initial commit so rev-parse works.
        fs::write(dir.join("README"), "init")?;
        run_git_checked(dir, &["add", "."])?;
        run_git_checked(dir, &["commit", "-m", "init"])?;
        Ok(())
    }

    #[test]
    fn explicit_base_resolves_to_exact_commit_and_unknown_refs_fail_closed() -> std::io::Result<()>
    {
        let dir = unique_fixture_root("resolve-exact-base")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let expected = String::from_utf8(
            git_ref_output(&dir, "HEAD", None)
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "git HEAD was not resolved")
                })?
                .stdout,
        )
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?
        .trim()
        .to_string();

        assert_eq!(
            resolve_base_commit(&dir, Some("HEAD"), None).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(resolve_base_commit(&dir, Some("missing-base"), None), None);

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_needs_a_history_sharing_other_branch() -> std::io::Result<()> {
        // #7644: the `--base` hedge may only fire when its advice is
        // actionable. A single-branch repository has no candidate; an
        // ancestor branch sharing history is one.
        let dir = unique_fixture_root("another-base-candidate")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        assert!(
            another_base_candidate(&dir, None).is_none(),
            "a lone branch must not count as its own --base candidate"
        );
        assert_eq!(another_base_candidate(&dir, None), None);
        run_git_checked(&dir, &["branch", "base-candidate"])?;
        assert!(
            another_base_candidate(&dir, None).is_none(),
            "an alias at HEAD's own commit must not count as a --base candidate"
        );
        fs::write(dir.join("README"), "second")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;
        assert!(
            another_base_candidate(&dir, None).is_some(),
            "an ancestor branch sharing history must count as a --base candidate"
        );
        assert_eq!(
            another_base_candidate(&dir, None).as_deref(),
            Some("base-candidate"),
            "the probe must name the actual candidate a --base repair would use"
        );
        // A descendant branch has HEAD as its merge base: not a candidate.
        run_git_checked(&dir, &["checkout", "-b", "descendant"])?;
        fs::write(dir.join("README"), "third")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "third"])?;
        run_git_checked(&dir, &["checkout", "master"])?;
        run_git_checked(&dir, &["branch", "-D", "base-candidate"])?;
        assert!(
            another_base_candidate(&dir, None).is_none(),
            "a descendant of HEAD must not count as a --base candidate"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_rejects_a_range_that_restores_the_tree() -> std::io::Result<()> {
        // Distinct commits whose net tree change is empty still reproduce
        // the empty result the hedge advises against (#7644).
        let dir = unique_fixture_root("another-base-restored-tree")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "base-candidate"])?;
        fs::write(dir.join("README"), "second")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;
        fs::write(dir.join("README"), "init")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "restore"])?;
        assert!(
            another_base_candidate(&dir, None).is_none(),
            "a range restoring the merge-base tree must not count as a --base candidate"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_ignores_changes_outside_the_analysis_root() -> std::io::Result<()> {
        // The analysis loader scopes its diff to `root` (`--relative`);
        // the probe must agree, or a branch differing only in a sibling
        // package advises a `--base` that reproduces the empty result
        // for a subdirectory root (#7644).
        let dir = unique_fixture_root("another-base-candidate-subdir")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        let sub = dir.join("sub");
        fs::create_dir_all(&sub)?;
        fs::write(sub.join("lib.txt"), "init")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "seed sub"])?;
        run_git_checked(&dir, &["branch", "base-candidate"])?;
        // The ancestor branch now differs from HEAD only outside `sub`.
        fs::write(dir.join("README"), "outside")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "outside sub"])?;
        assert!(
            another_base_candidate(&sub, None).is_none(),
            "a branch differing only outside the analysis root must not count"
        );
        // A later change inside `sub` makes the same branch a candidate.
        fs::write(sub.join("lib.txt"), "inside")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "inside sub"])?;
        assert!(
            another_base_candidate(&sub, None).is_some(),
            "a branch differing inside the analysis root must count"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_rejects_a_diff_over_the_changed_line_guard() -> std::io::Result<()> {
        // #9013: ripr must not advise `--base <branch>` when following that
        // advice would refuse with `diff_scope_oversized`. The only other
        // branch here differs by more Rust lines than the guard admits.
        let dir = unique_fixture_root("another-base-candidate-oversized")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        let big = (0..2_100)
            .map(|n| format!("fn f{n}() {{}}\n"))
            .collect::<String>();
        fs::write(dir.join("big.rs"), big)?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "big rust change"])?;
        assert_eq!(
            another_base_candidate(&dir, None),
            None,
            "a branch whose diff exceeds the changed-Rust-line guard must not be advised"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_prefers_the_smallest_analyzable_diff() -> std::io::Result<()> {
        // #9013: with several qualifying branches, ref order must not pick
        // an ancient branch over the near branch whose diff ripr can
        // actually analyze and that plausibly parents the current work.
        let dir = unique_fixture_root("another-base-candidate-nearest")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "aaa-ancient"])?;
        let big = (0..300)
            .map(|n| format!("fn g{n}() {{}}\n"))
            .collect::<String>();
        fs::write(dir.join("big.rs"), big)?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "larger change"])?;
        run_git_checked(&dir, &["branch", "zzz-near"])?;
        fs::write(dir.join("small.rs"), "fn only() {}\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "small change"])?;
        assert_eq!(
            another_base_candidate(&dir, None).as_deref(),
            Some("zzz-near"),
            "the smallest analyzable diff must win over first-in-ref-order"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn numstat_new_path_unwraps_rename_and_quote_forms() {
        assert_eq!(numstat_new_path("src/lib.rs"), "src/lib.rs");
        assert_eq!(numstat_new_path("old.rs => new.rs"), "new.rs");
        assert_eq!(
            numstat_new_path("src/{old.rs => new.rs}"),
            "src/new.rs",
            "the brace rename form must not leave a trailing brace"
        );
        assert_eq!(
            numstat_new_path("\"src/{old.rs => new.rs}\""),
            "src/new.rs",
            "quoted rename paths must still classify by destination"
        );
        assert_eq!(
            native_numstat_dest("\"venv/caf\\303\\251.py\""),
            PathBuf::from("venv/café.py"),
            "C-quoted non-ASCII numstat paths must decode before admission"
        );
        assert_eq!(
            native_numstat_dest("src/old.py => \"src/caf\\303\\251.py\""),
            PathBuf::from("src/café.py"),
            "quotePath=true rename destinations quote only the new path"
        );
    }

    #[test]
    fn another_base_candidate_rejects_a_diff_over_the_changed_file_guard() -> std::io::Result<()> {
        // #9013: the parser refuses a diff naming more changed files than
        // RIPR_MAX_DIFF_INDEX_FILES, so such a branch is not advice either.
        let dir = unique_fixture_root("another-base-candidate-file-guard")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        for n in 0..3 {
            fs::write(dir.join(format!("f{n}.rs")), "fn x() {}\n")?;
        }
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "three files"])?;
        assert_eq!(
            another_base_candidate_with_rust_limits(&dir, None, 2_000, 2),
            None,
            "a branch whose diff exceeds the changed-file guard must not be advised"
        );
        assert_eq!(
            another_base_candidate_with_rust_limits(&dir, None, 2_000, 3).as_deref(),
            Some("ancient"),
            "the same branch is a candidate when its diff fits the guard"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_counts_renamed_rust_lines() -> std::io::Result<()> {
        // #9013: a rename-plus-edit numstat entry names both paths; the
        // changed lines belong to the Rust destination, not to no file.
        let dir = unique_fixture_root("another-base-candidate-rename")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        fs::create_dir_all(dir.join("src"))?;
        let original = (0..100)
            .map(|n| format!("fn f{n}() {{}}\n"))
            .collect::<String>();
        fs::write(dir.join("src/old.rs"), original)?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "seed"])?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        run_git_checked(&dir, &["mv", "src/old.rs", "src/new.rs"])?;
        let edited = (0..100)
            .map(|n| {
                if n < 30 {
                    format!("fn f{n}() {{ /* edited */ }}\n")
                } else {
                    format!("fn f{n}() {{}}\n")
                }
            })
            .collect::<String>();
        fs::write(dir.join("src/new.rs"), edited)?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "rename and edit"])?;
        assert_eq!(
            another_base_candidate_with_rust_limits(&dir, None, 10, 10_000),
            None,
            "renamed Rust lines must count toward the changed-line guard"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    fn another_base_candidate_with_rust_limits(
        root: &Path,
        git_timeout: Option<Duration>,
        rust_line_limit: usize,
        file_limit: usize,
    ) -> Option<String> {
        let language_config = crate::config::LanguagesConfig::default();
        another_base_candidate_with_limits(
            root,
            git_timeout,
            AnotherBaseCandidateLimits {
                rust_line_limit,
                python_line_limit: 2_000,
                typescript_line_limit: 2_000,
                file_limit,
                language_config: &language_config,
            },
        )
    }

    fn languages_enabling(enabled: &[LanguageId]) -> crate::config::LanguagesConfig {
        crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            ..crate::config::LanguagesConfig::default()
        }
    }

    fn numbered_source_lines(prefix: &str, count: usize) -> String {
        (0..count)
            .map(|n| format!("{prefix}{n}\n"))
            .collect::<String>()
    }

    fn probe_with_preview_limits(
        root: &Path,
        language_config: &crate::config::LanguagesConfig,
        rust_line_limit: usize,
        python_line_limit: usize,
        typescript_line_limit: usize,
        file_limit: usize,
    ) -> Option<String> {
        another_base_candidate_with_limits(
            root,
            None,
            AnotherBaseCandidateLimits {
                rust_line_limit,
                python_line_limit,
                typescript_line_limit,
                file_limit,
                language_config,
            },
        )
    }

    #[test]
    fn another_base_candidate_rejects_python_over_its_preview_budget() -> std::io::Result<()> {
        // #10821: few Rust lines must not hide an admitted Python diff that
        // the preview budget would refuse. The same ref becomes advice when
        // the explicit Python budget is raised.
        let dir = unique_fixture_root("another-base-candidate-python-budget")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
        fs::write(dir.join("app.py"), numbered_source_lines("value_", 20))?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "small rust, large python"])?;
        let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
        assert_eq!(
            probe_with_preview_limits(&dir, &python_on, 2_000, 5, 2_000, 10_000),
            None,
            "admitted Python lines over a small explicit budget must not be advised"
        );
        assert_eq!(
            probe_with_preview_limits(&dir, &python_on, 2_000, 10_000, 2_000, 10_000).as_deref(),
            Some("ancient"),
            "the same Python diff is a candidate when the budget is raised"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_counts_javascript_against_the_typescript_budget()
    -> std::io::Result<()> {
        // #10821: the TypeScript adapter reads the whole TS/JS family, so a
        // `.js` file consumes the TypeScript budget even when `.ts` lines
        // alone would fit.
        let dir = unique_fixture_root("another-base-candidate-js-budget")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
        fs::write(dir.join("small.ts"), "export const n = 1;\n")?;
        fs::write(dir.join("legacy.js"), numbered_source_lines("const v", 20))?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "small rust, js over ts budget"])?;
        let typescript_on = languages_enabling(&[LanguageId::Rust, LanguageId::TypeScript]);
        assert_eq!(
            probe_with_preview_limits(&dir, &typescript_on, 2_000, 2_000, 10, 10_000),
            None,
            "admitted JavaScript lines must count against the TypeScript budget"
        );
        assert_eq!(
            probe_with_preview_limits(&dir, &typescript_on, 2_000, 2_000, 10_000, 10_000)
                .as_deref(),
            Some("ancient"),
            "the same TS/JS diff is a candidate when the TypeScript budget is raised"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_ignores_disabled_or_excluded_preview_python() -> std::io::Result<()> {
        // #10821: disabled languages and paths the preview adapter excludes
        // are not counted, so they cannot reject a ref the guards would run.
        let dir = unique_fixture_root("another-base-candidate-python-ignored")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
        fs::write(dir.join("app.py"), numbered_source_lines("value_", 20))?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "python over budget, rust only"])?;
        let rust_only = languages_enabling(&[LanguageId::Rust]);
        assert_eq!(
            probe_with_preview_limits(&dir, &rust_only, 2_000, 5, 2_000, 10_000).as_deref(),
            Some("ancient"),
            "Python lines over budget must not reject a ref when Python is disabled"
        );

        run_git_checked(&dir, &["rm", "-f", "app.py"])?;
        fs::create_dir_all(dir.join("venv"))?;
        fs::write(dir.join("venv/pkg.py"), numbered_source_lines("value_", 20))?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "excluded python path"])?;
        let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
        assert_eq!(
            probe_with_preview_limits(&dir, &python_on, 2_000, 5, 2_000, 10_000).as_deref(),
            Some("ancient"),
            "Python lines under an excluded preview path must not reject the ref"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_counts_renamed_python_lines() -> std::io::Result<()> {
        // #10821: rename-plus-edit numstat lines belong to the new path, so
        // a renamed `.py` file consumes the Python budget.
        let dir = unique_fixture_root("another-base-candidate-python-rename")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        fs::create_dir_all(dir.join("pkg"))?;
        fs::write(dir.join("pkg/old.py"), numbered_source_lines("value_", 100))?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "seed python"])?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        run_git_checked(&dir, &["mv", "pkg/old.py", "pkg/new.py"])?;
        let edited = (0..100)
            .map(|n| {
                if n < 30 {
                    format!("value_{n} = {n}\n")
                } else {
                    format!("value_{n}\n")
                }
            })
            .collect::<String>();
        fs::write(dir.join("pkg/new.py"), edited)?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "rename and edit python"])?;
        let python_on = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
        assert_eq!(
            probe_with_preview_limits(&dir, &python_on, 2_000, 10, 2_000, 10_000),
            None,
            "renamed Python lines must count toward the preview budget"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn another_base_candidate_counts_quoted_handwritten_preview_python() -> std::io::Result<()> {
        // #10821 Devin review: a non-ASCII handwritten_files path under an
        // excluded directory is admitted by the guards after C-quote decode.
        // The probe must use that same native identity, or it would advise
        // `--base` for a diff `ripr check` refuses as oversized.
        let dir = unique_fixture_root("another-base-candidate-quoted-handwritten")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
        fs::create_dir_all(dir.join("venv"))?;
        fs::write(
            dir.join("venv").join("café.py"),
            numbered_source_lines("value_", 20),
        )?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "quoted handwritten python"])?;
        let mut declared = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
        declared.python.handwritten_files = vec!["venv/café.py".to_string()];
        assert_eq!(
            probe_with_preview_limits(&dir, &declared, 2_000, 5, 2_000, 10_000),
            None,
            "a C-quoted handwritten Python path over budget must not be advised"
        );
        let undeclared = languages_enabling(&[LanguageId::Rust, LanguageId::Python]);
        assert_eq!(
            probe_with_preview_limits(&dir, &undeclared, 2_000, 5, 2_000, 10_000).as_deref(),
            Some("ancient"),
            "the same excluded path without a handwritten declaration must not count"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn another_base_candidate_yields_no_advice_for_an_invalid_preview_budget() -> std::io::Result<()>
    {
        // #10821: the same fail-closed rule as the Rust limit (#9013): an
        // unreadable preview budget must not become advice. Forced through
        // the shared lookup so the test does not mutate process env.
        // Requires `lang-python`: `load_for_root` refuses
        // `enabled = ["python"]` in a rust-only binary, so the public
        // entry cannot enable the preview budget that this case invalidates.
        let dir = unique_fixture_root("another-base-candidate-invalid-python-budget")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["branch", "ancient"])?;
        fs::write(
            dir.join("ripr.toml"),
            "[languages]\nenabled = [\"rust\", \"python\"]\n",
        )?;
        fs::write(dir.join("tiny.rs"), "fn only() {}\n")?;
        fs::write(dir.join("app.py"), "value = 1\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "python enabled, small diff"])?;
        let invalid = crate::analysis::language::with_forced_diff_limit_env(
            &[(
                crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
                "not-a-number",
            )],
            || another_base_candidate(&dir, None),
        );
        assert_eq!(
            invalid, None,
            "an invalid enabled Python budget must yield no --base advice"
        );
        assert_eq!(
            another_base_candidate(&dir, None).as_deref(),
            Some("ancient"),
            "the same ref is a candidate when the preview budget is readable"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_loader_carries_the_revisions_it_already_resolved() -> std::io::Result<()> {
        let dir = unique_fixture_root("worktree-loaded-revisions")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        // A second commit makes `HEAD~1` a resolvable explicit base.
        fs::write(dir.join("README"), "second")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;

        let loaded = load_worktree_diff_with_effective_base_core(&dir, Some("HEAD~1"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;

        assert_eq!(loaded.effective_base.as_deref(), Some("HEAD~1"));
        let expected_base = run_git_checked(
            &dir,
            &["rev-parse", "--verify", "--quiet", "HEAD~1^{commit}"],
        )?;
        assert_eq!(
            loaded.resolved_base_commit.as_deref(),
            Some(expected_base.as_str()),
            "the loader must keep the commit id its own base verification produced; dropping              it would silently fall back to a second identical probe (#7716)"
        );
        // Linear history: the diff origin IS the base tip, and it must be
        // the carried value, not a fresh derivation.
        assert_eq!(
            loaded.merge_base_origin.as_deref(),
            Some(expected_base.as_str()),
            "the worktree origin (the merge base the diff actually starts from) must be              carried for the analyzed-revisions naming (#7716)"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_origin_cache_serves_the_second_save_after_one_probe() -> std::io::Result<()> {
        let _cache_test_guard = worktree_origin_cache_test_lock();
        let dir = unique_fixture_root("worktree-origin-cache-hit")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "base"])?;
        fs::write(dir.join("README"), "edited in the worktree\n")?;

        let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(first.effective_base.as_deref(), Some("base"));
        assert!(!first.text.is_empty(), "the worktree edit must appear");

        let hits_before = worktree_origin_cache_hits();
        let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            second.text, first.text,
            "a cache hit must serve the same diff input"
        );
        assert_eq!(
            second.effective_base.as_deref(),
            Some("base"),
            "a cache hit must carry the same effective base"
        );
        assert_eq!(
            second.merge_base_origin, first.merge_base_origin,
            "a cache hit must carry the same diff origin"
        );
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before + 1,
            "the second save must be served from the validated origin cache"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_origin_cache_misses_when_head_advances() -> std::io::Result<()> {
        let _cache_test_guard = worktree_origin_cache_test_lock();
        let dir = unique_fixture_root("worktree-origin-cache-head-move")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "base"])?;
        fs::write(dir.join("README"), "uncommitted edit\n")?;

        let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert!(!first.text.is_empty(), "the worktree edit must appear");

        // HEAD advances (the previous worktree change commits); the cached
        // origin was validated against the old HEAD and must not serve.
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;

        let hits_before = worktree_origin_cache_hits();
        let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert!(
            second.text.contains("uncommitted edit"),
            "the committed change still diffs against the unchanged origin; got: {}",
            second.text
        );
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before,
            "a HEAD move must miss the cache and re-resolve"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_origin_cache_misses_when_the_base_ref_moves() -> std::io::Result<()> {
        let _cache_test_guard = worktree_origin_cache_test_lock();
        let dir = unique_fixture_root("worktree-origin-cache-base-move")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "base"])?;
        // A second commit advances HEAD past the base tip, so the base ref
        // has somewhere to move.
        fs::write(dir.join("README"), "second")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;

        let first = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        let first_origin = first.merge_base_origin.clone();

        // Move the base ref forward: the identity probe must see the new
        // base commit and refuse the stale entry.
        run_git_checked(&dir, &["branch", "-f", "base", "HEAD"])?;

        let hits_before = worktree_origin_cache_hits();
        let second = load_worktree_diff_with_effective_base_core(&dir, Some("base"), None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before,
            "a base-ref move must miss the cache and re-resolve"
        );
        assert_ne!(
            second.merge_base_origin, first_origin,
            "moving the base ref to HEAD moves the merge-base origin"
        );
        let expected_origin = run_git_checked(&dir, &["merge-base", "base", "HEAD"])?;
        assert_eq!(
            second.merge_base_origin.as_deref(),
            Some(expected_origin.as_str()),
            "the re-resolved origin must match a fresh merge-base"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_origin_cache_serves_a_default_base_load_until_the_selection_changes()
    -> std::io::Result<()> {
        let _cache_test_guard = worktree_origin_cache_test_lock();
        let dir = unique_fixture_root("worktree-origin-cache-default-base")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "base"])?;
        fs::write(dir.join("README"), "edited in the worktree\n")?;

        // No explicit base: `main` is the resolved default base in this repo
        // (no origin/* refs exist here).
        let first = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(first.effective_base.as_deref(), Some("main"));
        assert!(!first.text.is_empty(), "the worktree edit must appear");

        // The selection is unchanged: the second save is served from the
        // re-validated selection (name + commit + HEAD), one for-each-ref and
        // one rev-parse instead of the five-spawn full resolution (#10095).
        let hits_before = worktree_origin_cache_hits();
        let second = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(second.text, first.text);
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before + 1,
            "an unchanged default-base selection must be served from the cache"
        );

        // A higher-priority candidate APPEARS mid-session pointing at another
        // commit. The identity-pair form could not see this (the cached ref
        // kept its sha); the selection re-derivation must miss and re-resolve.
        let base_tip = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "base"])?;
        run_git_checked(
            &dir,
            &["update-ref", "refs/remotes/origin/main", base_tip.as_str()],
        )?;
        let hits_before = worktree_origin_cache_hits();
        let third = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before,
            "a new higher-priority candidate ref must miss the cache even though no cached \
             ref moved (#10095)"
        );
        assert_eq!(
            third.effective_base.as_deref(),
            Some("origin/main"),
            "the re-resolution must follow the new selection"
        );
        let expected_origin = run_git_checked(&dir, &["merge-base", "origin/main", "HEAD"])?;
        assert_eq!(
            third.merge_base_origin.as_deref(),
            Some(expected_origin.as_str()),
            "the re-resolved origin must match a fresh merge-base of the new selection"
        );

        // The selection is stable again under the new name: the next save
        // hits, proving the re-stored entry validates on the selection.
        let hits_before = worktree_origin_cache_hits();
        let fourth = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(fourth.effective_base.as_deref(), Some("origin/main"));
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before + 1,
            "a stable selection under the new name must be served from the cache"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_origin_cache_default_base_honors_the_origin_head_symref() -> std::io::Result<()> {
        let _cache_test_guard = worktree_origin_cache_test_lock();
        let dir = unique_fixture_root("worktree-origin-cache-origin-head")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(&dir, &["branch", "base"])?;
        // Advance HEAD past `base` so the selected commits are distinct.
        fs::write(dir.join("SECOND"), "second\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;
        // A remote-tracking master at `base` plus an `origin/HEAD` symref
        // pointing at it: step 1 of `resolve_default_base` selects
        // `origin/master` even though `main` exists locally.
        run_git_checked(
            &dir,
            &[
                "update-ref",
                "refs/remotes/origin/master",
                run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "base"])?.as_str(),
            ],
        )?;
        run_git_checked(
            &dir,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/master",
            ],
        )?;
        fs::write(dir.join("README"), "edited in the worktree\n")?;

        let first = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            first.effective_base.as_deref(),
            Some("origin/master"),
            "the origin/HEAD symref target wins over local main"
        );

        // Same selection: served from cache.
        let hits_before = worktree_origin_cache_hits();
        load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before + 1,
            "an unchanged symref selection must be served from the cache"
        );

        // Retarget the symref at a new branch that appears at the HEAD
        // commit: the selection name changes, so the cache must miss.
        run_git_checked(
            &dir,
            &[
                "update-ref",
                "refs/remotes/origin/other",
                run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?.as_str(),
            ],
        )?;
        run_git_checked(
            &dir,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/other",
            ],
        )?;
        let hits_before = worktree_origin_cache_hits();
        let third = load_worktree_diff_with_effective_base_core(&dir, None, None)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!(
            worktree_origin_cache_hits(),
            hits_before,
            "retargeting origin/HEAD moves the selection; the cache must miss"
        );
        assert_eq!(third.effective_base.as_deref(), Some("origin/other"));
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolve_analyzed_revisions_prefers_the_loader_ids_over_fresh_probes() -> std::io::Result<()>
    {
        let dir = unique_fixture_root("revisions-prefer-loaded")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        let real_head = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;

        // Fabricated loaded ids must win over what a fresh probe of this
        // repository would return: the naming names the diff's own inputs,
        // not a re-derivation that could diverge from them (#7716).
        let fabricated_base = "000000000000000000000000000000000000000a";
        let fabricated_merge_base = "000000000000000000000000000000000000000b";
        let revisions = resolve_analyzed_revisions(
            &dir,
            "HEAD~1",
            true,
            None,
            Some(fabricated_base),
            Some(fabricated_merge_base),
        );
        assert_eq!(revisions.base_commit.as_deref(), Some(fabricated_base));
        assert_eq!(
            revisions.merge_base_commit.as_deref(),
            Some(fabricated_merge_base)
        );
        // `HEAD` is never carried by the loader, so it always resolves fresh.
        assert_eq!(revisions.head_commit.as_deref(), Some(real_head.as_str()));

        // An empty loaded value is unusable and falls back to the probe.
        let fallback = resolve_analyzed_revisions(&dir, "HEAD", true, None, Some(""), None);
        assert_eq!(fallback.base_commit.as_deref(), Some(real_head.as_str()));
        // And the naming contract survives the fallback path too: on linear
        // history the merge base equals the base tip, so the field stays
        // absent rather than repeating the base commit.
        assert_eq!(fallback.merge_base_commit, None);
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolve_effective_base_core_types_an_unresolvable_base_structurally() -> std::io::Result<()>
    {
        use crate::core_error::CheckFailureKind;
        let dir = unique_fixture_root("resolve-base-typed")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let typed = resolve_effective_base_core(&dir, Some("definitely-not-a-real-ref"), None);
        let Err(typed) = typed else {
            ignore_remove_dir_all(&dir);
            return Err(std::io::Error::other("a missing base must fail"));
        };
        assert_eq!(
            typed.check_failure_kind(),
            Some(CheckFailureKind::BaseUnresolvable),
            "{typed}"
        );
        assert!(
            typed.to_string().contains("does not resolve to a commit"),
            "{typed}"
        );
        // The String wrapper is a pure Display projection of the same error.
        let legacy = resolve_effective_base(&dir, Some("definitely-not-a-real-ref"), None);
        let Err(legacy) = legacy else {
            ignore_remove_dir_all(&dir);
            return Err(std::io::Error::other("a missing base must fail"));
        };
        assert_eq!(legacy, typed.to_string());

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolve_effective_base_core_types_a_non_repository_root_structurally() -> std::io::Result<()>
    {
        use crate::core_error::CheckFailureKind;
        // A bare repository: `--is-inside-work-tree` prints `false` no
        // matter where the temp directory lives (a plain temp dir sits
        // inside this checkout, hence inside a work tree).
        let dir = unique_fixture_root("resolve-base-typed-non-repo")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        run_git_checked(&dir, &["init", "--bare", "--quiet", "."])?;

        // Explicit base outside a work tree: the root verdict, not the ref.
        let Err(explicit) =
            resolve_effective_base_core(&dir, Some("definitely-not-a-real-ref"), None)
        else {
            ignore_remove_dir_all(&dir);
            return Err(std::io::Error::other(
                "a base outside a repository must fail",
            ));
        };
        assert_eq!(
            explicit.check_failure_kind(),
            Some(CheckFailureKind::RepositoryRootUnusable),
            "{explicit}"
        );
        // Omitted base outside a work tree: same root verdict.
        let Err(default) = resolve_effective_base_core(&dir, None, None) else {
            ignore_remove_dir_all(&dir);
            return Err(std::io::Error::other(
                "a default base outside a work tree must fail",
            ));
        };
        assert_eq!(
            default.check_failure_kind(),
            Some(CheckFailureKind::RepositoryRootUnusable),
            "{default}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn core_error_for_git_root_probe_matches_the_legacy_messages() {
        use crate::core_error::CheckFailureKind;
        let root = Path::new("/repo");
        let default_error = "could not resolve a default base".to_string();
        let probes = [
            GitRootProbe::NotAWorkTree,
            GitRootProbe::GitNotFoundOnPath,
            GitRootProbe::DubiousOwnership("dubious ownership repair".to_string()),
            GitRootProbe::Unreadable("unreadable repair".to_string()),
            GitRootProbe::TimedOut {
                operation: "git rev-parse".to_string(),
                timeout_ms: 1_000,
                spawned: true,
            },
            GitRootProbe::Unanswered,
        ];
        for probe in probes {
            let label = format!("{probe:?}");
            let (for_legacy, for_typed, expected_kind, expected_timeout) = match probe {
                GitRootProbe::NotAWorkTree => (
                    GitRootProbe::NotAWorkTree,
                    GitRootProbe::NotAWorkTree,
                    Some(CheckFailureKind::RepositoryRootUnusable),
                    false,
                ),
                GitRootProbe::GitNotFoundOnPath => (
                    GitRootProbe::GitNotFoundOnPath,
                    GitRootProbe::GitNotFoundOnPath,
                    None,
                    false,
                ),
                GitRootProbe::DubiousOwnership(message) => (
                    GitRootProbe::DubiousOwnership(message.clone()),
                    GitRootProbe::DubiousOwnership(message),
                    Some(CheckFailureKind::RepositoryRootUnusable),
                    false,
                ),
                GitRootProbe::Unreadable(message) => (
                    GitRootProbe::Unreadable(message.clone()),
                    GitRootProbe::Unreadable(message),
                    Some(CheckFailureKind::RepositoryRootUnusable),
                    false,
                ),
                GitRootProbe::TimedOut {
                    operation,
                    timeout_ms,
                    spawned,
                } => (
                    GitRootProbe::TimedOut {
                        operation: operation.clone(),
                        timeout_ms,
                        spawned,
                    },
                    GitRootProbe::TimedOut {
                        operation,
                        timeout_ms,
                        spawned,
                    },
                    None,
                    true,
                ),
                GitRootProbe::Unanswered => (
                    GitRootProbe::Unanswered,
                    GitRootProbe::Unanswered,
                    Some(CheckFailureKind::BaseUnresolvable),
                    false,
                ),
            };
            let legacy = message_for_git_root_probe(for_legacy, root)
                .unwrap_or_else(|| default_error.clone());
            let typed = core_error_for_git_root_probe(for_typed, root, default_error.clone());
            assert_eq!(typed.to_string(), legacy, "{label}");
            assert_eq!(typed.check_failure_kind(), expected_kind, "{label}");
            assert_eq!(
                typed.is_git_invocation_timeout(),
                expected_timeout,
                "{label}"
            );
        }
    }

    #[test]
    fn resolve_default_base_uses_origin_master_when_symbolic_ref_points_there()
    -> std::io::Result<()> {
        // Simulates a repo whose remote default branch is "master" (not "main").
        // We create a local repo, then set refs/remotes/origin/HEAD to point at
        // refs/remotes/origin/master, and create that ref.
        let dir = unique_fixture_root("resolve-base-origin-master")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        // Create the remote-tracking ref manually (simulates a fetched remote).
        Command::new("git")
            .args(["update-ref", "refs/remotes/origin/master", "HEAD"])
            .current_dir(&dir)
            .output()?;
        Command::new("git")
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/master",
            ])
            .current_dir(&dir)
            .output()?;

        let result = resolve_default_base(&dir, None);
        assert_eq!(
            result.as_deref(),
            Ok("origin/master"),
            "expected origin/master resolution via symbolic-ref"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn load_diff_with_effective_base_reports_the_base_the_loader_used() -> std::io::Result<()> {
        // #3940: the loader is the single authority for which base produced
        // the diff — explicit, resolved default, or none for diff files.
        let dir = unique_fixture_root("effective-base-reporting")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "master")?;
        run_git_checked(&dir, &["update-ref", "refs/remotes/origin/master", "HEAD"])?;
        run_git_checked(
            &dir,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/master",
            ],
        )?;

        let resolved =
            load_diff_with_effective_base(&dir, None, None, None).map_err(std::io::Error::other)?;
        assert_eq!(
            resolved.effective_base.as_deref(),
            Some("origin/master"),
            "a scope-less load must report the resolved default base"
        );
        let explicit = load_diff_with_effective_base(&dir, Some("master"), None, None)
            .map_err(std::io::Error::other)?;
        assert_eq!(
            explicit.effective_base.as_deref(),
            Some("master"),
            "an explicit base must be reported as-is"
        );

        let diff_file = dir.join("change.diff");
        fs::write(&diff_file, "diff --git a/x b/x\n")?;
        let from_file = load_diff_with_effective_base(&dir, Some("master"), Some(&diff_file), None)
            .map_err(std::io::Error::other)?;
        assert_eq!(
            from_file.effective_base, None,
            "a diff file ignores base, so none is reported"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolve_default_base_uses_local_main_when_no_remote() -> std::io::Result<()> {
        // Simulates a fresh git init with no remote; local branch is "main".
        let dir = unique_fixture_root("resolve-base-local-main")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        // Confirm no remote refs exist.
        let refs_remote = dir.join(".git").join("refs").join("remotes");
        ignore_remove_dir_all(&refs_remote);
        let result = resolve_default_base(&dir, None);
        assert_eq!(
            result.as_deref(),
            Ok("main"),
            "expected local main fallback when no remote"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn option_shaped_base_never_reaches_git_diff() -> std::io::Result<()> {
        let dir = unique_fixture_root("option-shaped-base")?;
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("lib.rs"), "fn a() {}\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-q", "-m", "init"])?;
        let planted = dir.join("planted");
        let base = format!("--output={}", planted.display());
        // The sink: `git diff --output=<path>...HEAD` would create the file.
        let sink = run_git_diff_bytes(&dir, &format!("{base}...HEAD"), &[], "0", None, None);
        // The LSP settings path and the CLI path both refuse it before git.
        let resolved = resolve_effective_base(&dir, Some(&base), None);
        let identity = resolve_base_commit(&dir, Some(&base), None);
        let planted_exists = planted.exists() || dir.join("planted...HEAD").exists();
        ignore_remove_dir_all(&dir);
        assert!(sink.is_err(), "an option-shaped range must be refused");
        assert!(!planted_exists, "git diff must not write an --output file");
        let err = resolved.expect_err("an option-shaped base must be refused");
        assert!(err.contains("starts with `-`"), "{err}");
        // The bad value came from `--base` (or the LSP setting), so the advice
        // must not answer it with the same flag (#15338).
        assert!(!err.contains("--base <ref>"), "{err}");
        assert!(identity.is_none());
        Ok(())
    }

    #[test]
    fn resolve_default_base_returns_named_error_when_nothing_resolves() -> std::io::Result<()> {
        // Simulates a bare repo with no commits and no remote refs. We create
        // a temp dir, run git init, but do NOT create any commits or refs.
        let dir = unique_fixture_root("resolve-base-no-base")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Command::new("git").arg("init").current_dir(&dir).output()?;
        Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&dir)
            .output()?;
        Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&dir)
            .output()?;
        // No commit, no remote refs, no branches — nothing resolves.

        let result = resolve_default_base(&dir, None);
        let err = result.expect_err("expected a named error when no base resolves");
        assert!(
            err.contains("could not resolve a default base"),
            "expected named actionable message, got: {err}"
        );
        assert!(
            err.contains("--base <ref>"),
            "expected --base guidance in message, got: {err}"
        );
        assert!(
            err.contains("ripr pilot --root ."),
            "expected pilot guidance in message, got: {err}"
        );
        assert!(
            err.contains("no commits yet"),
            "an unborn HEAD must be named as the cause, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn default_base_failure_names_set_head_only_when_origin_lacks_a_head_pointer()
    -> std::io::Result<()> {
        // `git remote add` (and, before Git 2.48 or with
        // `followRemoteHEAD=never`, a later `git fetch`) leaves no
        // `origin/HEAD`, so a bare check (a pre-commit hook) cannot resolve a
        // base. The literal fix is `git fetch origin` then
        // `git remote set-head origin --auto`.
        let dir = unique_fixture_root("resolve-base-origin-no-head")?;
        init_git_repo(&dir, "trunk")?;
        // Control: no `origin` remote, so the advice cannot apply.
        let err = resolve_default_base(&dir, None).expect_err("no default candidate");
        assert!(
            !err.contains("set-head"),
            "no origin remote must not get set-head advice, got: {err}"
        );

        // A bare copy taken while on `trunk` keeps the remote's own HEAD on
        // `trunk`; pointing `origin` at `dir` itself would make
        // `set-head --auto` follow the later feature checkout.
        let remote_dir = unique_fixture_path("resolve-base-origin-no-head-remote");
        let remote = remote_dir.to_string_lossy().to_string();
        run_git_checked(&dir, &["clone", "-q", "--bare", ".", remote.as_str()])?;
        run_git_checked(&dir, &["remote", "add", "origin", remote.as_str()])?;
        // Git 2.48+ defaults to creating `origin/HEAD` on fetch; pin the
        // older behavior so the fixture keeps the missing pointer on every
        // host Git (older Git ignores the key).
        run_git_checked(&dir, &["config", "remote.origin.followRemoteHEAD", "never"])?;
        run_git_checked(&dir, &["checkout", "-q", "-b", "feature/discount"])?;
        // Not yet fetched: `set-head --auto` alone would be refused because
        // `origin/trunk` does not exist, so the fetch must be named first.
        let err = resolve_default_base(&dir, None).expect_err("origin/HEAD is absent");
        assert!(
            err.contains("`git fetch origin` followed by `git remote set-head origin --auto`"),
            "an origin without origin/HEAD must name the literal fix, got: {err}"
        );
        assert!(
            err.contains("`--base trunk`"),
            "the --base example must remain, got: {err}"
        );

        // Following the named steps in order makes the default base resolve.
        run_git_checked(&dir, &["fetch", "-q", "origin"])?;
        let err = resolve_default_base(&dir, None).expect_err("fetch alone writes no pointer");
        assert!(err.contains("git remote set-head origin --auto"), "{err}");
        run_git_checked(&dir, &["remote", "set-head", "origin", "--auto"])?;
        assert_eq!(
            resolve_default_base(&dir, None).as_deref(),
            Ok("origin/trunk"),
            "the named commands must make the default base resolve"
        );
        ignore_remove_dir_all(&dir);
        ignore_remove_dir_all(&remote_dir);
        Ok(())
    }

    #[test]
    fn default_base_failure_names_the_branches_that_would_work() -> std::io::Result<()> {
        // A `trunk`-default repository with no remote matches none of the
        // fixed candidates. The failure must name the branch to pass, and a
        // lone branch must say there is nothing separate to compare.
        let dir = unique_fixture_root("resolve-base-trunk")?;
        init_git_repo(&dir, "trunk")?;
        let err = resolve_default_base(&dir, None).expect_err("trunk is not a default candidate");
        assert!(
            err.contains("`trunk` is the only branch"),
            "a single-branch repository must say so, got: {err}"
        );
        assert!(
            !err.contains("--base HEAD~1"),
            "the initial commit has no parent to diff against, got: {err}"
        );
        assert!(
            err.contains("--base HEAD --worktree"),
            "the worktree recovery must remain when HEAD~1 is unavailable, got: {err}"
        );
        assert!(
            resolve_effective_base(&dir, Some("HEAD~1"), None).is_err(),
            "pasting `--base HEAD~1` must fail on a one-commit repository"
        );
        assert!(
            load_worktree_diff(&dir, Some("HEAD"), None).is_ok(),
            "pasting `--base HEAD --worktree` must succeed on a one-commit repository"
        );

        fs::write(dir.join("README"), "second")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "second"])?;
        let err = resolve_default_base(&dir, None).expect_err("trunk is not a default candidate");
        assert!(
            err.contains("`trunk` is the only branch") && err.contains("--base HEAD~1"),
            "a second commit enables the parent-base suggestion, got: {err}"
        );
        assert!(
            load_diff(&dir, Some("HEAD~1"), None, None).is_ok(),
            "pasting `--base HEAD~1` must succeed once a parent commit exists"
        );

        run_git_checked(&dir, &["checkout", "-b", "feature/discount"])?;
        let err = resolve_default_base(&dir, None).expect_err("still no default candidate");
        assert!(
            err.contains("Other branches here: `trunk`") && err.contains("`--base trunk`"),
            "the failure must name the base that would work, got: {err}"
        );
        assert!(
            !err.contains("`feature/discount`"),
            "the current branch is never offered as its own base, got: {err}"
        );

        // Unrelated refs that sort first must not hide the related base.
        let tree = run_git_checked(&dir, &["rev-parse", "HEAD^{tree}"])?;
        let island_names = (0..9).map(|n| format!("a-island-{n}")).collect::<Vec<_>>();
        for name in &island_names {
            let sha = run_git_checked(&dir, &["commit-tree", &tree, "-m", name])?;
            run_git_checked(&dir, &["branch", "-q", name, &sha])?;
        }
        let err = resolve_default_base(&dir, None).expect_err("still no default candidate");
        assert!(
            err.contains("`--base trunk`") && !err.contains("a-island-0`;"),
            "a related branch past many unrelated refs must still be offered, got: {err}"
        );
        for name in &island_names {
            run_git_checked(&dir, &["branch", "-q", "-D", name])?;
        }

        // An orphan branch shares no history with HEAD: `--base orphan`
        // would fail on the missing merge base, so it is never offered.
        run_git_checked(&dir, &["checkout", "-q", "--orphan", "orphan"])?;
        run_git_checked(&dir, &["commit", "-q", "-m", "orphan root"])?;
        run_git_checked(&dir, &["branch", "-q", "-D", "trunk", "feature/discount"])?;
        let err = resolve_default_base(&dir, None).expect_err("no default candidate");
        assert!(
            err.contains("`orphan` is the only branch") && !err.contains("--base HEAD~1"),
            "the lone orphan branch must say so without an unresolvable parent hint, got: {err}"
        );
        run_git_checked(&dir, &["checkout", "-q", "--orphan", "island"])?;
        run_git_checked(&dir, &["commit", "-q", "-m", "island root"])?;
        let err = resolve_default_base(&dir, None).expect_err("no default candidate");
        assert!(
            err.contains("No other branch here shares history with HEAD (`orphan`)")
                && !err.contains("--base orphan"),
            "an unrelated branch must not be offered as a base, got: {err}"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// `git clone --depth 1` is single-branch: `--unshallow` alone deepens
    /// the tracked branch and never creates `origin/main`. The advice must
    /// name the widening step, and following it must make the default base
    /// resolve. A wildcard clone at the same depth is the control.
    #[test]
    fn single_branch_shallow_clone_advice_widens_before_unshallow() -> std::io::Result<()> {
        let origin = unique_fixture_root("single-branch-origin")?;
        init_git_repo(&origin, "main")?;
        run_git_checked(&origin, &["checkout", "-b", "feat"])?;
        fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&origin, &["add", "."])?;
        run_git_checked(&origin, &["commit", "-m", "feat"])?;
        // The remote's default branch stays `main`, as on a hosted remote.
        run_git_checked(&origin, &["checkout", "main"])?;
        let origin_url = format!("file://{}", origin.display());
        let clone = |label: &str, extra: &[&str]| -> std::io::Result<PathBuf> {
            let dir = unique_fixture_path(label);
            let dir_arg = dir.to_string_lossy().to_string();
            let mut args = vec!["clone", "-q", "--depth", "1", "--branch", "feat"];
            args.extend_from_slice(extra);
            args.push(&origin_url);
            args.push(&dir_arg);
            run_git_checked(dir.parent().unwrap_or(Path::new(".")), &args)?;
            Ok(dir)
        };

        let single = clone("single-branch-shallow", &[])?;
        assert!(origin_tracks_a_single_branch(&single, None));
        let err = resolve_default_base(&single, None).expect_err("the base was never fetched");
        assert!(
            err.contains("tracks a single branch")
                && err.contains(WIDEN_ORIGIN_COMMAND)
                && err.contains("git fetch --unshallow origin"),
            "a single-branch shallow clone must name the widening step, got: {err}"
        );
        for base in ["origin/main", "origin/main~1"] {
            let err = load_diff(&single, Some(base), None, None)
                .expect_err("origin/main was never fetched");
            assert!(
                err.contains(WIDEN_ORIGIN_COMMAND) && err.contains("git fetch --unshallow origin"),
                "an explicit base on an absent branch must name the widening step, got: {err}"
            );
        }
        // An ancestor offset needs depth only, not another branch.
        let err = load_diff(&single, Some("HEAD~1"), None, None)
            .expect_err("a depth-1 clone has no parent commit");
        assert!(
            err.contains("git fetch --unshallow") && !err.contains(WIDEN_ORIGIN_COMMAND),
            "an ancestor base needs only the unshallow repair, got: {err}"
        );

        // The old advice alone does not repair it, and the full clone it
        // leaves still names the widening step.
        run_git_checked(&single, &["fetch", "-q", "--unshallow", "origin"])?;
        let err = resolve_default_base(&single, None).expect_err("unshallow fetched no base");
        assert!(
            err.contains("tracks a single branch") && err.contains(WIDEN_ORIGIN_COMMAND),
            "a full single-branch clone must still name the widening step, got: {err}"
        );
        // Following the advice does.
        run_git_checked(&single, &["remote", "set-branches", "origin", "*"])?;
        run_git_checked(&single, &["fetch", "-q", "origin"])?;
        assert_eq!(
            resolve_default_base(&single, None).as_deref(),
            Ok("origin/main")
        );

        // Control: Git only honours `--no-single-branch` for a shallow
        // clone, and that clone keeps the wildcard refspec.
        let wide = clone("wide-shallow", &["--no-single-branch"])?;
        assert!(!origin_tracks_a_single_branch(&wide, None));
        assert!(!origin_tracks_a_single_branch(&origin, None), "no origin");

        for dir in [&origin, &single, &wide] {
            ignore_remove_dir_all(dir);
        }
        Ok(())
    }

    #[test]
    fn missing_merge_base_names_shallow_clone_or_unrelated_history() -> std::io::Result<()> {
        // `actions/checkout` clones one commit deep by default. Fetching the
        // base tip alone leaves `origin/main...HEAD` with no merge base, and
        // raw `fatal: ... no merge base` names neither the cause nor the fix.
        let origin = unique_fixture_root("no-merge-base-origin")?;
        init_git_repo(&origin, "main")?;
        run_git_checked(&origin, &["checkout", "-b", "feat"])?;
        fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&origin, &["add", "."])?;
        run_git_checked(&origin, &["commit", "-m", "feat"])?;
        run_git_checked(&origin, &["checkout", "main"])?;
        fs::write(origin.join("README"), "moved on")?;
        run_git_checked(&origin, &["commit", "-am", "main moves"])?;

        let shallow = unique_fixture_path("no-merge-base-shallow");
        let origin_url = format!("file://{}", origin.display());
        let parent = shallow.parent().unwrap_or(Path::new("."));
        let shallow_arg = shallow.to_string_lossy().to_string();
        run_git_checked(
            parent,
            &[
                "clone",
                "-q",
                "--depth",
                "1",
                "--branch",
                "feat",
                &origin_url,
                &shallow_arg,
            ],
        )?;
        run_git_checked(
            &shallow,
            &[
                "fetch",
                "-q",
                "--depth",
                "1",
                "origin",
                "main:refs/remotes/origin/main",
            ],
        )?;
        let err = load_diff(&shallow, Some("HEAD~1"), None, None)
            .expect_err("a depth-1 clone has no parent commit");
        assert!(
            err.contains("does not resolve to a commit") && err.contains("git fetch --unshallow"),
            "an ancestor base in a shallow clone must name the unshallow repair, got: {err}"
        );
        let err = load_diff(&shallow, Some("origin/main"), None, None)
            .expect_err("a shallow clone has no merge base");
        assert!(
            err.starts_with("git diff failed:") && err.contains("no merge base"),
            "the git failure text stays intact, got: {err}"
        );
        assert!(
            err.contains("shallow clone") && err.contains("fetch-depth: 0"),
            "a shallow clone must be named with its repair, got: {err}"
        );

        // A full clone with truly unrelated histories gets the other cause.
        run_git_checked(&origin, &["checkout", "-q", "--orphan", "island"])?;
        run_git_checked(&origin, &["commit", "-q", "-m", "island"])?;
        let err = load_diff(&origin, Some("main"), None, None)
            .expect_err("unrelated histories have no merge base");
        assert!(
            err.contains("unrelated histories") && !err.contains("shallow clone"),
            "a full clone must not be diagnosed as shallow, got: {err}"
        );
        ignore_remove_dir_all(&shallow);
        ignore_remove_dir_all(&origin);
        Ok(())
    }

    #[test]
    fn member_root_diff_is_scoped_and_relative_to_the_member() -> std::io::Result<()> {
        // `ripr check --root crates/core` inside a workspace: paths must be
        // relative to the member so they resolve under `--root`, and
        // changes outside the member are not in its scope.
        let dir = unique_fixture_root("member-root-relative")?;
        init_git_repo(&dir, "main")?;
        fs::create_dir_all(dir.join("crates/core/src"))?;
        fs::write(
            dir.join("crates/core/src/lib.rs"),
            "pub fn f() -> bool { 1 > 0 }\n",
        )?;
        fs::write(dir.join("other.rs"), "pub fn g() -> bool { 1 > 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "base"])?;
        fs::write(
            dir.join("crates/core/src/lib.rs"),
            "pub fn f() -> bool { 1 >= 0 }\n",
        )?;
        fs::write(dir.join("other.rs"), "pub fn g() -> bool { 1 >= 0 }\n")?;
        run_git_checked(&dir, &["commit", "-am", "change"])?;

        let member = dir.join("crates/core");
        for text in [
            load_diff(&member, Some("HEAD~1"), None, None).map_err(std::io::Error::other)?,
            load_worktree_diff(&member, Some("HEAD~1"), None).map_err(std::io::Error::other)?,
            load_diff_range(&member, "HEAD~1", "HEAD").map_err(std::io::Error::other)?,
        ] {
            assert!(
                text.contains("+++ b/src/lib.rs"),
                "member paths must be relative to the member root: {text}"
            );
            assert!(
                !text.contains("crates/core/") && !text.contains("other.rs"),
                "nothing outside the member root may enter its diff: {text}"
            );
        }
        let top = load_diff(&dir, Some("HEAD~1"), None, None).map_err(std::io::Error::other)?;
        assert!(
            top.contains("+++ b/crates/core/src/lib.rs") && top.contains("+++ b/other.rs"),
            "the repository top level keeps every path: {top}"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn unclassified_git_diff_failure_names_the_manual_probe() -> std::io::Result<()> {
        // `diff.renames` is validated only when git runs diff, so the failure
        // classifies no hint branch; the message must stay prefixed and name
        // the manual probe instead of leaving raw stderr as the only text
        // (#9604 batch E).
        let dir = unique_fixture_root("unclassified-diff-tail")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("src.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "base"])?;
        fs::write(dir.join("src.rs"), "pub fn f() -> bool { 1 >= 0 }\n")?;
        run_git_checked(&dir, &["commit", "-am", "change"])?;
        run_git_checked(&dir, &["config", "diff.renames", "not-a-boolean"])?;

        let err = load_diff(&dir, Some("HEAD~1"), None, None)
            .expect_err("a diff-time config failure must surface");
        assert!(
            err.starts_with("git diff failed:"),
            "the consumer-facing prefix must stay intact, got: {err}"
        );
        assert!(
            err.contains("Re-run `git -C ") && err.contains("to see Git's full error"),
            "an unclassified failure must name the manual probe, got: {err}"
        );
        assert!(
            !err.contains("not-a-boolean") || err.chars().count() < 1200,
            "the displayed stderr must stay bounded, got {len} chars",
            len = err.chars().count()
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn explicit_base_is_used_as_is_without_resolution() -> std::io::Result<()> {
        // When an explicit base is given, load_diff does not attempt resolution.
        // A nonexistent explicit base must fail naming the ref the user chose,
        // never the auto-resolve message (that would mean we silently
        // substituted it).
        let dir = unique_fixture_root("explicit-base-no-subst")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let result = load_diff(&dir, Some("nonexistent-branch-xyz"), None, None);
        let err = result.expect_err("expected error for nonexistent explicit base");
        assert!(
            !err.contains("could not resolve a default base"),
            "explicit base must not trigger auto-resolve fallback; got: {err}"
        );
        assert!(
            err.contains("nonexistent-branch-xyz") || err.contains("git diff failed"),
            "expected error naming the chosen ref, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn unresolvable_explicit_base_reports_the_ref_instead_of_git_usage_advice()
    -> std::io::Result<()> {
        // The user-facing defect: `ripr check --base origin/main` in a repo with
        // no `origin` used to print git's raw `ambiguous argument` text, whose
        // remedy ("use `--` to separate paths from revisions") addresses a
        // mistake the user did not make. The failure now names the ref, says the
        // analysis did not run, and gives the two real next actions.
        let dir = unique_fixture_root("explicit-base-named-failure")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let err = load_diff(&dir, Some("origin/main"), None, None)
            .expect_err("expected error for a base with no origin remote");

        assert!(
            err.contains("`origin/main`"),
            "expected the chosen ref to be named, got: {err}"
        );
        assert!(
            err.contains("does not resolve to a commit"),
            "expected the named non-resolution state, got: {err}"
        );
        assert!(
            err.contains("the analysis did not run"),
            "expected an explicit did-not-run boundary so an unresolvable base \
             is never read as an empty result, got: {err}"
        );
        // #9277: the repair sentence and the alternative join with a comma, not
        // a bare "or" that fuses onto the previous clause.
        assert!(
            err.contains(", or choose another ref this repository has (`git branch --all` lists its branches)."),
            "expected the repair and the alternative to be separate clauses, got: {err}"
        );
        // The user's own input was the bad `--base`, so the closing advice
        // must not tell them to pass `--base <ref>` again.
        assert!(
            !err.contains("pass `--base <ref>`"),
            "the failing --base must not be answered with the same flag, got: {err}"
        );
        // Discriminator: git's usage advice for a different mistake must be gone.
        assert!(
            !err.contains("ambiguous argument") && !err.contains("separate paths from revisions"),
            "raw git usage advice must not reach the user, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn ancestor_anchor_extracts_the_revision_a_suffix_is_relative_to() {
        for (relative, anchor) in [
            ("HEAD~1", "HEAD"),
            ("main^", "main"),
            ("main~2", "main"),
            ("origin/main~3", "origin/main"),
            ("feature/x^2", "feature/x"),
        ] {
            assert_eq!(ancestor_anchor(relative), Some(anchor), "{relative}");
        }
        // Plain refs, hashes, reflog/upstream forms and anchorless suffixes
        // keep the existing advice.
        for other in [
            "main",
            "origin/main",
            "abc1234",
            "HEAD@{1}",
            "@{u}",
            "~2",
            "^HEAD",
        ] {
            assert_eq!(ancestor_anchor(other), None, "{other}");
        }
    }

    #[test]
    fn remote_name_is_plain_allows_plain_names_and_denies_hostile_ones() {
        for plain in ["origin", "fork", "upstream-1", "my.remote_name"] {
            assert!(remote_name_is_plain(plain), "{plain}");
        }
        // Negative cases: anything that could become a flag, a second
        // command, or a substitution falls back to plain `git fetch`.
        for hostile in [
            "",
            "-x",
            "--upload-pack=x",
            "a b",
            "a;b",
            "a|b",
            "a&b",
            "$(x)",
            "`x`",
            "a/b",
            "a\\b",
            "..",
            "é",
        ] {
            assert!(!remote_name_is_plain(hostile), "{hostile}");
        }
    }

    #[test]
    fn revision_range_repair_names_the_end_the_flag_wants() {
        // #14238: `--base` wants the range's start, `--head` its end, for
        // both range spellings.
        for (range, start, end) in [
            ("main..HEAD", "main", "HEAD"),
            (
                "origin/main...feature/topic",
                "origin/main",
                "feature/topic",
            ),
            ("v1.2.0..HEAD~1", "v1.2.0", "HEAD~1"),
        ] {
            let base = revision_range_repair(range, "--base");
            assert_eq!(
                base.as_deref(),
                Some(
                    format!(
                        "`{range}` is a revision range, and `--base` takes one revision: ripr \
                         builds the range itself, from that revision's merge base to the head it \
                         analyzes. Pass the range's start: `--base {start}`"
                    )
                    .as_str()
                ),
                "{range}"
            );
            let head = revision_range_repair(range, "--head");
            assert_eq!(
                head.as_deref(),
                Some(
                    format!(
                        "`{range}` is a revision range, and `--head` takes one revision: ripr \
                         builds the range itself, from `--base` to that revision. Pass the \
                         range's end: `--head {end}`"
                    )
                    .as_str()
                ),
                "{range}"
            );
        }
    }

    #[test]
    fn revision_range_repair_quotes_no_missing_or_unsafe_end() {
        // An open range has no end to quote for the flag that wants it, and
        // an end that could read as a flag or a second command is never
        // interpolated into a suggested command line.
        for (range, flag) in [
            ("main..", "--head"),
            ("..main", "--base"),
            ("..", "--base"),
            ("-x..HEAD", "--base"),
            ("main; rm -rf ~..HEAD", "--base"),
            ("`id`..HEAD", "--base"),
            ("main..$(id)", "--head"),
            ("a..b..c", "--head"),
        ] {
            let repair = revision_range_repair(range, flag).unwrap_or_default();
            let wanted = if flag == "--head" { "end" } else { "start" };
            assert!(
                repair.ends_with(&format!("Pass the range's {wanted} revision alone")),
                "{range} {flag}: {repair}"
            );
            assert!(
                !repair.contains(&format!("`{flag} ")),
                "{range} {flag}: no command may be suggested: {repair}"
            );
        }
        // The other end of an open range is still named.
        assert!(
            revision_range_repair("main..", "--base")
                .is_some_and(|repair| repair.ends_with("Pass the range's start: `--base main`"))
        );
        assert!(
            revision_range_repair("..topic", "--head")
                .is_some_and(|repair| repair.ends_with("Pass the range's end: `--head topic`"))
        );
    }

    #[test]
    fn revision_range_repair_leaves_single_revisions_alone() {
        for single in [
            "main",
            "origin/main",
            "v1.2.0",
            "release-1.x",
            "HEAD~3",
            "topic@{1}",
            "refs/heads/main",
            "a.b",
            "",
            // Free text that may hold dots is not a range.
            ":/fix the parser..",
            "main^{/wip..done}",
            "main^{/wip...done}",
            "main^{/unterminated..search",
            ":../src/lib.rs",
            "caf\u{e9}.bar",
        ] {
            assert_eq!(revision_range_repair(single, "--base"), None, "{single}");
            assert_eq!(revision_range_repair(single, "--head"), None, "{single}");
        }
    }

    #[test]
    fn revision_range_separator_is_read_outside_a_commit_message_search() {
        // A search can be one end of a real range: the separator after its
        // closing brace still splits, and dots inside the braces never do.
        for (range, start, end) in [
            ("HEAD^{/fix}..HEAD", "HEAD^{/fix}", "HEAD"),
            ("HEAD^{/fix..more}...topic", "HEAD^{/fix..more}", "topic"),
            ("main..HEAD^{/wip..done}", "main", "HEAD^{/wip..done}"),
            ("v1^{/a}^{/b..c}..v2", "v1^{/a}^{/b..c}", "v2"),
            ("caf\u{e9}..HEAD", "caf\u{e9}", "HEAD"),
        ] {
            assert_eq!(split_revision_range(range), Some((start, end)), "{range}");
        }
        // The search end is named in words, never quoted as a command; the
        // plain end still is.
        let base = revision_range_repair("HEAD^{/fix}..HEAD", "--base").unwrap_or_default();
        assert!(
            base.starts_with("`HEAD^{/fix}..HEAD` is a revision range, and `--base` takes one")
                && base.ends_with("Pass the range's start revision alone"),
            "{base}"
        );
        let head = revision_range_repair("HEAD^{/fix}..HEAD", "--head").unwrap_or_default();
        assert!(
            head.ends_with("Pass the range's end: `--head HEAD`"),
            "{head}"
        );
    }

    #[test]
    fn missing_ref_repair_answers_a_range_before_any_remote_or_spelling_advice()
    -> std::io::Result<()> {
        // #14238: with one remote configured, a plain missing branch is told
        // to fetch it (the control); a range is not, in either flag.
        let dir = unique_fixture_root("missing-ref-revision-range")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/fork.git"],
        )?;

        let control = missing_ref_repair(&dir, "no-such-branch", "--base", None);
        assert!(
            control.contains("git fetch origin") && control.contains("origin/no-such-branch"),
            "fixture precondition: a plain missing branch gets the fetch advice, got: {control}"
        );
        for flag in ["--base", "--head"] {
            for range in [
                "main..HEAD",
                "main...HEAD",
                "main..",
                "..main",
                "HEAD^{/fix}..HEAD",
            ] {
                let repair = missing_ref_repair(&dir, range, flag, None);
                assert!(
                    repair.contains(&format!("`{range}` is a revision range"))
                        && repair.contains(&format!("`{flag}` takes one revision")),
                    "{flag} {range}: {repair}"
                );
                for wrong in [
                    "git fetch",
                    "Check the spelling",
                    "fetched branch",
                    "origin/",
                ] {
                    assert!(
                        !repair.contains(wrong),
                        "{flag} {range}: a range must get no `{wrong}` advice, got: {repair}"
                    );
                }
            }
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_names_the_add_remote_step_when_no_remote_exists() -> std::io::Result<()> {
        let dir = unique_fixture_root("missing-ref-no-remote")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let repair = missing_ref_repair(&dir, "no-such-ref-5252", "--base", None);
        assert!(
            repair.contains("No git remote is configured")
                && repair.contains("`no-such-ref-5252`")
                && repair.contains("git remote add")
                && repair.contains("Check the spelling of `no-such-ref-5252`"),
            "a remote-less repo must get the spelling check and add-remote step naming the ref, got: {repair}"
        );
        assert!(
            !repair.contains("git fetch origin"),
            "the repair must not prescribe a remote the repo lacks, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_names_the_remote_tracking_form_it_can_resolve() -> std::io::Result<()> {
        // #8652: a fetch creates `origin/topic`, never a local `topic`.
        // When that remote-tracking ref already resolves, the repair must
        // name the followable `--base origin/topic` (#15484: the short
        // spelling, since it resolves to exactly that ref), not
        // re-prescribe the fetch that already happened.
        let dir = unique_fixture_root("missing-ref-remote-tracking")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/fork.git"],
        )?;
        run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;

        let repair = missing_ref_repair(&dir, "topic", "--base", None);
        assert!(
            repair.starts_with("The fetched branch is `origin/topic`")
                && repair.contains("--base origin/topic`"),
            "the repair must name the resolvable remote-tracking ref, got: {repair}"
        );
        let head_repair = missing_ref_repair(&dir, "topic", "--head", None);
        assert!(
            head_repair.contains("--head origin/topic`") && !head_repair.contains("--base"),
            "the head repair must name its own flag, got: {head_repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_tracking_advice_is_not_shadowed_by_a_tag() -> std::io::Result<()> {
        // A tag named `origin/topic` wins Git's short-name resolution over
        // `refs/remotes/origin/topic`; the advice must name the full
        // remote-tracking ref so following it loads the fetched branch.
        let dir = unique_fixture_root("missing-ref-tracking-tag-shadow")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/fork.git"],
        )?;
        run_git_checked(&dir, &["commit", "--allow-empty", "-m", "second"])?;
        run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;
        run_git_checked(&dir, &["tag", "origin/topic", "HEAD~1"])?;

        let repair = missing_ref_repair(&dir, "topic", "--base", None);
        assert!(
            repair.contains("--base refs/remotes/origin/topic"),
            "the repair must name the unambiguous remote-tracking ref, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_probes_every_configured_remote() -> std::io::Result<()> {
        let dir = unique_fixture_root("missing-ref-tracking-multi-remote")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        for remote in ["origin", "upstream"] {
            run_git_checked(
                &dir,
                &["remote", "add", remote, "https://example.test/fork.git"],
            )?;
        }
        run_git_checked(&dir, &["update-ref", "refs/remotes/upstream/topic", "HEAD"])?;

        let repair = missing_ref_repair(&dir, "topic", "--base", None);
        assert!(
            repair.contains("--base upstream/topic`"),
            "the repair must name the one existing tracking ref, got: {repair}"
        );

        run_git_checked(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"])?;
        let repair = missing_ref_repair(&dir, "topic", "--base", None);
        assert!(
            repair.contains("`origin/topic`")
                && repair.contains("`upstream/topic`")
                && !repair.contains("pass `--base origin/topic`"),
            "several tracking refs must all be named, none picked, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_probes_nested_branch_names() -> std::io::Result<()> {
        let dir = unique_fixture_root("missing-ref-tracking-nested")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/fork.git"],
        )?;
        run_git_checked(
            &dir,
            &["update-ref", "refs/remotes/origin/feature/topic", "HEAD"],
        )?;

        let repair = missing_ref_repair(&dir, "feature/topic", "--base", None);
        assert!(
            repair.contains("--base origin/feature/topic`"),
            "a slashed branch must probe remote-tracking forms, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_no_remote_arm_names_remote_tracking_refs() -> std::io::Result<()> {
        // #8652: after add-remote + fetch, the branch lands as
        // `<name>/topic`; the no-remote advice must say so, or following
        // it literally re-fails on the unqualified name.
        let dir = unique_fixture_root("missing-ref-no-remote-tracking")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let repair = missing_ref_repair(&dir, "topic", "--base", None);
        assert!(
            repair.contains("<name>/topic"),
            "the no-remote repair must name the remote-tracking form, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_names_the_single_configured_remote() -> std::io::Result<()> {
        let dir = unique_fixture_root("missing-ref-one-remote")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        // `remote add` touches config only: no network.
        run_git_checked(
            &dir,
            &["remote", "add", "fork", "https://example.test/fork.git"],
        )?;

        let repair = missing_ref_repair(&dir, "fork/main", "--base", None);
        assert_eq!(
            repair, "Fetch the ref (for example `git fetch fork`)",
            "one configured remote is read, not assumed"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_falls_back_to_plain_fetch_for_several_remotes_or_probe_failure()
    -> std::io::Result<()> {
        let dir = unique_fixture_root("missing-ref-two-remotes")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "fork", "https://example.test/fork.git"],
        )?;
        run_git_checked(
            &dir,
            &["remote", "add", "mirror", "https://example.test/mirror.git"],
        )?;

        // Unqualified: no qualifier names a remote, so several remotes fall
        // back to the default-remote fetch (a `fork/main` ref would take the
        // qualified arm instead).
        let repair = missing_ref_repair(&dir, "no-such-ref-5252", "--base", None);
        assert_eq!(repair, "Fetch the ref (for example `git fetch`)");

        // A probe that cannot answer never invents a remote list either. A
        // bare directory is the wrong fixture here: `.cargo/config.toml`
        // points `TEMP` at the workspace `target/`, so git discovery walks up
        // to the enclosing checkout and honestly reports *its* remote. A file
        // path cannot be a work tree on any host, so the probe fails closed.
        let file_root = unique_fixture_path("missing-ref-file-root");
        ignore_remove_dir_all(&file_root);
        fs::write(&file_root, "not a directory")?;
        let repair = missing_ref_repair(&file_root, "main", "--base", None);
        assert_eq!(repair, "Fetch the ref (for example `git fetch`)");

        ignore_remove_dir_all(&dir);
        let _ = fs::remove_file(&file_root);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_names_a_configured_remote_qualifier_despite_several_remotes()
    -> std::io::Result<()> {
        // #5252 item 8 (Devin): a branch tracking `fork` with a missing
        // `origin/main` needs `git fetch origin`, not a bare fetch that
        // follows the branch upstream to `fork`.
        let dir = unique_fixture_root("missing-ref-qualified")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "fork", "https://example.test/fork.git"],
        )?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/origin.git"],
        )?;

        let repair = missing_ref_repair(&dir, "origin/main", "--base", None);
        assert_eq!(repair, "Fetch the ref (for example `git fetch origin`)");

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_names_the_add_remote_step_for_an_unconfigured_qualifier()
    -> std::io::Result<()> {
        // The qualifier must be configured, not merely well-formed: naming
        // `git fetch origin` when no `origin` remote exists prescribes a
        // remote the repo lacks.
        let dir = unique_fixture_root("missing-ref-unconfigured-qualifier")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "fork", "https://example.test/fork.git"],
        )?;

        let repair = missing_ref_repair(&dir, "origin/main", "--base", None);
        assert!(
            repair.contains("No `origin` remote is configured")
                && repair.contains("`origin/main`")
                && repair.contains("git remote add origin <url>")
                && repair.contains("check the local branch name"),
            "an unconfigured qualifier must name the conditional add-remote step, got: {repair}"
        );
        assert!(
            !repair.contains("git fetch origin"),
            "the repair must not fetch an unconfigured remote, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_ignores_explicit_ref_paths_for_qualifier_detection() -> std::io::Result<()>
    {
        // Explicit `refs/*` paths are never remote-qualified: `refs/heads/x`
        // has no `refs` remote, and `refs/remotes/origin/main` must not be
        // misread as qualified by `refs`. Both fall through to the
        // count-based arms.
        let dir = unique_fixture_root("missing-ref-explicit-ref-path")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        run_git_checked(
            &dir,
            &["remote", "add", "origin", "https://example.test/origin.git"],
        )?;

        for explicit in ["refs/heads/x", "refs/remotes/origin/main"] {
            let repair = missing_ref_repair(&dir, explicit, "--base", None);
            assert_eq!(
                repair, "Fetch the ref (for example `git fetch origin`)",
                "an explicit ref path must fall through to the singleton arm, got: {repair}"
            );
            assert!(
                !repair.contains("`refs`"),
                "no `refs` remote may be named, got: {repair}"
            );
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_keeps_a_qualified_ref_generic_when_remotes_are_unknown()
    -> std::io::Result<()> {
        // Probe failure (`None`) must never collapse into "no remote": with
        // an unanswerable probe even a well-formed `origin/main` falls back
        // to plain `git fetch` instead of reporting an unobserved absence.
        let file_root = unique_fixture_path("missing-ref-qualified-unknown");
        ignore_remove_dir_all(&file_root);
        fs::write(&file_root, "not a directory")?;
        let repair = missing_ref_repair(&file_root, "origin/main", "--base", None);
        assert_eq!(repair, "Fetch the ref (for example `git fetch`)");
        let _ = fs::remove_file(&file_root);
        Ok(())
    }

    #[test]
    fn missing_ref_repair_never_interpolates_a_hostile_qualifier() -> std::io::Result<()> {
        // A qualifier that is not plain falls through to the count-based arms
        // instead of reaching a suggested command.
        let dir = unique_fixture_root("missing-ref-hostile-qualifier")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let repair = missing_ref_repair(&dir, "--upload-pack=x/main", "--base", None);
        assert!(
            repair.contains("No git remote is configured"),
            "a hostile qualifier must fall through to the generic arm, got: {repair}"
        );
        assert!(
            !repair.contains("git fetch --") && !repair.contains("git remote add --"),
            "a hostile qualifier must never reach a suggested command, got: {repair}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn resolvable_explicit_base_still_loads_its_diff() -> std::io::Result<()> {
        // Negative control for the preflight above: a base that does resolve is
        // analyzed exactly as before, so the new check cannot pass by rejecting
        // every explicit base.
        let dir = unique_fixture_root("explicit-base-resolvable")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        fs::write(dir.join("src.rs"), "pub fn added() -> i32 { 1 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "add src"])?;

        let loaded = load_diff(&dir, Some("HEAD~1"), None, None);
        assert!(
            loaded.as_ref().is_ok_and(|diff| diff.contains("src.rs")),
            "expected a resolvable explicit base to analyze the changed file, got: {loaded:?}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_starts_at_the_merge_base_when_the_base_moved_on() -> std::io::Result<()> {
        // The branch forks at A and changes feature.rs; the base then gains
        // B, which changes upstream.rs. The committed `main...HEAD` diff
        // names only feature.rs, and the worktree diff must cover the same
        // PR changes plus the uncommitted edit, not B reversed.
        let dir = unique_fixture_root("worktree-merge-base")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("feature.rs"), "fn feature() -> u32 { 1 }\n")?;
        fs::write(dir.join("upstream.rs"), "fn upstream() -> u32 { 1 }\n")?;
        fs::write(dir.join("edit.rs"), "fn edit() -> u32 { 1 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "A"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
        fs::write(dir.join("feature.rs"), "fn feature() -> u32 { 2 }\n")?;
        run_git_checked(&dir, &["commit", "--quiet", "-am", "feature"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
        fs::write(dir.join("upstream.rs"), "fn upstream() -> u32 { 2 }\n")?;
        run_git_checked(&dir, &["commit", "--quiet", "-am", "B"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;
        fs::write(dir.join("edit.rs"), "fn edit() -> u32 { 2 }\n")?;

        let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
        assert!(
            tip_diff.contains("upstream.rs"),
            "fixture precondition: a base-tip diff must carry the base's own change:\n{tip_diff}"
        );
        let committed = load_diff(&dir, Some("main"), None, None).map_err(std::io::Error::other)?;
        assert!(
            committed.contains("feature.rs") && !committed.contains("upstream.rs"),
            "fixture precondition: the committed range names only the branch change:\n{committed}"
        );

        let loaded = load_worktree_diff_with_effective_base(&dir, Some("main"), None)
            .map_err(std::io::Error::other)?;
        assert!(
            loaded.text.contains("feature.rs") && loaded.text.contains("edit.rs"),
            "the worktree diff must keep the branch change and the uncommitted edit:\n{}",
            loaded.text
        );
        assert!(
            !loaded.text.contains("upstream.rs"),
            "the worktree diff must not report the base's later commit as a branch change:\n{}",
            loaded.text
        );
        assert_eq!(loaded.effective_base.as_deref(), Some("main"));

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_reports_an_unresolvable_explicit_base_by_name() -> std::io::Result<()> {
        // `--worktree` shares the same base authority, so it shares the fix.
        let dir = unique_fixture_root("worktree-base-named-failure")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let err = load_worktree_diff(&dir, Some("origin/main"), None)
            .expect_err("expected error for a worktree base with no origin remote");
        assert!(
            err.contains("`origin/main`") && err.contains("does not resolve to a commit"),
            "expected the named non-resolution state, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_without_merge_base_fails_closed_with_the_committed_diagnosis()
    -> std::io::Result<()> {
        // #7076: the working-tree loader shared the committed path's states
        // but not its guard. With no merge base it diffed from the base tip,
        // and `git diff <base-tip>` exits 0, reporting the base tip's content
        // reversed as local changes. Both states must now fail closed with
        // the committed path's cause and repair.
        let origin = unique_fixture_root("worktree-no-merge-base-origin")?;
        init_git_repo(&origin, "main")?;
        run_git_checked(&origin, &["checkout", "-b", "feat"])?;
        fs::write(origin.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&origin, &["add", "."])?;
        run_git_checked(&origin, &["commit", "-m", "feat"])?;
        run_git_checked(&origin, &["checkout", "main"])?;
        fs::write(origin.join("README"), "moved on")?;
        run_git_checked(&origin, &["commit", "-am", "main moves"])?;

        let shallow = unique_fixture_path("worktree-no-merge-base-shallow");
        let origin_url = format!("file://{}", origin.display());
        let parent = shallow.parent().unwrap_or(Path::new("."));
        let shallow_arg = shallow.to_string_lossy().to_string();
        run_git_checked(
            parent,
            &[
                "clone",
                "-q",
                "--depth",
                "1",
                "--branch",
                "feat",
                &origin_url,
                &shallow_arg,
            ],
        )?;
        run_git_checked(
            &shallow,
            &[
                "fetch",
                "-q",
                "--depth",
                "1",
                "origin",
                "main:refs/remotes/origin/main",
            ],
        )?;
        let tip_diff = run_git_checked(&shallow, &["diff", "origin/main"])?;
        assert!(
            tip_diff.contains("lib.rs"),
            "fixture precondition: the base-tip form exits 0 with base content reversed:\n{tip_diff}"
        );
        let err = load_worktree_diff(&shallow, Some("origin/main"), None)
            .expect_err("a shallow clone has no worktree diff origin");
        assert!(
            err.contains("the working-tree diff from `origin/main` has no merge base")
                && err.contains("shallow clone")
                && err.contains("git fetch --unshallow")
                && err.contains("fetch-depth: 0"),
            "a shallow clone must name the worktree subject with its repair, got: {err}"
        );

        // A full clone with truly unrelated histories gets the other cause.
        run_git_checked(&origin, &["checkout", "-q", "--orphan", "island"])?;
        run_git_checked(&origin, &["commit", "-q", "-m", "island"])?;
        let err = load_worktree_diff(&origin, Some("main"), None)
            .expect_err("unrelated histories have no worktree diff origin");
        assert!(
            err.contains("unrelated histories") && !err.contains("shallow clone"),
            "a full clone must not be diagnosed as shallow, got: {err}"
        );
        ignore_remove_dir_all(&shallow);
        ignore_remove_dir_all(&origin);
        Ok(())
    }

    #[test]
    fn explicit_base_on_unborn_head_names_no_commits_not_spelling() -> std::io::Result<()> {
        // The default-base failure tells the user to commit once and then pass
        // `--base HEAD`; before any commit that same explicit base must say
        // "no commits yet", not blame the spelling of `HEAD` or ask for a remote.
        let dir = unique_fixture_root("explicit-base-unborn-head")?;
        ignore_remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        run_git_checked(&dir, &["init", "-q"])?;
        fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        let err = resolve_effective_base(&dir, Some("HEAD"), None)
            .expect_err("an unborn HEAD resolves no base");
        assert!(
            err.contains("`HEAD`") && err.contains("no commits yet"),
            "an unborn HEAD must be named as the cause, got: {err}"
        );
        assert!(
            !err.contains("spelling") && !err.contains("git remote add"),
            "no spelling or remote advice for an unborn HEAD, got: {err}"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_with_unborn_head_names_head_not_a_merge_base() -> std::io::Result<()> {
        // #7076: an unborn HEAD has no merge base with anything, but the cause
        // is the missing HEAD, not unrelated histories — no `--base` repair
        // can help until the tree is committed or an existing branch is
        // checked out.
        let dir = unique_fixture_root("worktree-unborn-head")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 > 0 }\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "base"])?;
        run_git_checked(&dir, &["checkout", "-q", "--orphan", "empty"])?;
        fs::write(dir.join("lib.rs"), "pub fn f() -> bool { 1 >= 0 }\n")?;

        let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
        assert!(
            tip_diff.contains("lib.rs"),
            "fixture precondition: the base-tip form exits 0 on an unborn HEAD:\n{tip_diff}"
        );
        let err = load_worktree_diff(&dir, Some("main"), None)
            .expect_err("an unborn HEAD has no worktree diff origin");
        assert!(
            err.contains("HEAD does not resolve to a commit") && err.contains("unborn"),
            "an unborn HEAD must be named as the cause, got: {err}"
        );
        assert!(
            !err.contains("unrelated histories") && !err.contains("has no merge base"),
            "an unborn HEAD must not be diagnosed as unrelated histories, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_with_damaged_store_names_damage_not_unrelated_history() -> std::io::Result<()>
    {
        // #7076 review: `merge-base` walks history, so a missing shared
        // object fails it while both tips still resolve. That is damage, not
        // unrelated histories: the `--base` repair cannot restore an object.
        let dir = unique_fixture_root("worktree-damaged-store")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        // The missing object below must stay a loose file, never packed.
        run_git_checked(&dir, &["config", "gc.auto", "0"])?;
        fs::write(dir.join("a.txt"), "a\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "A"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
        fs::write(dir.join("b.txt"), "b\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
        fs::write(dir.join("c.txt"), "c\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

        let fork = run_git_checked(&dir, &["rev-parse", "main~1"])?;
        let fork = fork.trim();
        let object = dir.join(".git/objects").join(&fork[..2]).join(&fork[2..]);
        assert!(
            object.is_file(),
            "fixture precondition: the fork-point object must be loose at {}",
            object.display()
        );
        fs::remove_file(&object)?;
        let tip_diff = run_git_checked(&dir, &["diff", "main"])?;
        assert!(
            tip_diff.contains("b.txt"),
            "fixture precondition: the base-tip form exits 0 on a damaged store:\n{tip_diff}"
        );
        let err = load_worktree_diff(&dir, Some("main"), None)
            .expect_err("a damaged store has no worktree diff origin");
        assert!(
            err.contains("damaged object store") && err.contains("git fsck"),
            "damage must keep the object-restoration repair, got: {err}"
        );
        assert!(
            !err.contains("unrelated histories"),
            "damage must not be diagnosed as unrelated histories, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_with_deleted_head_tip_names_damage_not_ref_repair() -> std::io::Result<()> {
        // #7076 review: an unpeeled `rev-parse HEAD` returns the stored ID
        // without reading the object, so a deleted tip commit still
        // "resolves" while `merge-base` refuses with `Not a valid commit
        // name`. That is object damage (restore the object), not an unborn
        // branch and not a config/ref-file repair.
        let dir = unique_fixture_root("worktree-deleted-head-tip")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        // The missing object below must stay a loose file, never packed.
        run_git_checked(&dir, &["config", "gc.auto", "0"])?;
        fs::write(dir.join("a.txt"), "a\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "A"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
        fs::write(dir.join("b.txt"), "b\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
        fs::write(dir.join("c.txt"), "c\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

        let tip = run_git_checked(&dir, &["rev-parse", "feature"])?;
        let tip = tip.trim();
        let object = dir.join(".git/objects").join(&tip[..2]).join(&tip[2..]);
        assert!(
            object.is_file(),
            "fixture precondition: the tip object must be loose at {}",
            object.display()
        );
        fs::remove_file(&object)?;
        let stale = run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
        assert_eq!(
            stale.trim(),
            tip,
            "fixture precondition: the unpeeled ref still resolves to the stale ID"
        );
        run_git_checked(&dir, &["merge-base", "main", "feature"])
            .expect_err("a deleted tip must refuse merge-base");
        let err = load_worktree_diff(&dir, Some("main"), None)
            .expect_err("a deleted tip has no worktree diff origin");
        assert!(
            err.contains("damaged object store") && err.contains("git fsck"),
            "a deleted tip must keep the object-restoration repair, got: {err}"
        );
        assert!(
            !err.contains("correct or restore")
                && !err.contains("unrelated histories")
                && !err.contains("does not resolve to a commit"),
            "a deleted tip is damage, not a ref repair or an unborn branch, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn worktree_load_with_cyclic_replace_preserves_git_refusal() -> std::io::Result<()> {
        // #7076 review: only Git's genuine no-merge-base result (exit 1
        // without a message) takes the unrelated-histories diagnosis. A
        // refusal such as cyclic `refs/replace` (exit 128) must preserve
        // Git's own reason with the named-file repair: no `--base` repair
        // can fix a replace cycle.
        let dir = unique_fixture_root("worktree-cyclic-replace")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("a.txt"), "a\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "-m", "A"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
        fs::write(dir.join("b.txt"), "b\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
        fs::write(dir.join("c.txt"), "c\n")?;
        run_git_checked(&dir, &["add", "."])?;
        run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
        run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

        let fork = run_git_checked(&dir, &["rev-parse", "main~1"])?;
        let tip = run_git_checked(&dir, &["rev-parse", "feature"])?;
        run_git_checked(&dir, &["replace", fork.trim(), tip.trim()])?;
        run_git_checked(&dir, &["replace", tip.trim(), fork.trim()])?;
        run_git_checked(&dir, &["merge-base", "main", "feature"])
            .expect_err("cyclic replace refs must refuse merge-base");
        let err = load_worktree_diff(&dir, Some("main"), None)
            .expect_err("a refused merge-base has no worktree diff origin");
        assert!(
            err.contains("replace depth") && err.contains("correct or restore"),
            "a refusal must preserve Git's reason with the named-file repair, got: {err}"
        );
        assert!(
            !err.contains("unrelated histories"),
            "a refusal must not be diagnosed as unrelated histories, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn git_reason_line_is_terminal_safe_bounded_and_anchored() {
        let hostile = format!(
            "warning: x\nfatal: bad line \u{1b}[2J\u{202e}{}\n",
            "z".repeat(900)
        );
        let line = git_reason_line(hostile.as_bytes()).unwrap_or_default();
        assert!(line.starts_with("fatal: bad line "), "{line}");
        assert!(
            !line.contains('\u{1b}') && !line.contains('\u{202e}'),
            "{line}"
        );
        assert!(line.contains("\\u{1b}"), "{line}");
        assert!(line.chars().count() <= GIT_REASON_MAX_CHARS + 1, "{line}");
        assert!(line.ends_with('…'), "{line}");
        assert_eq!(git_reason_line(b"hint: nothing fatal here\n"), None);
    }

    #[test]
    fn environment_config_rejection_is_anchored_to_git_diagnostics() {
        assert!(git_stderr_rejects_environment_config(
            "error: bogus count in GIT_CONFIG_COUNT\nfatal: unable to parse command-line config\n"
        ));
        assert!(git_stderr_rejects_environment_config(
            "error: missing config key GIT_CONFIG_KEY_0\n"
        ));
        assert!(!git_stderr_rejects_environment_config(
            "fatal: bad config line 1 in file /tmp/GIT_CONFIG_dir/.git/config\n"
        ));
    }

    #[test]
    fn no_repository_reasons_cover_both_git_spellings_of_a_non_repository_gitdir() {
        // Older Git (2.43) and newer Git (hosted Windows runners, #9661) name a
        // gitfile whose existing target is not a repository differently; both
        // are "no repository here", not repository damage.
        // `check-local-context` forbids drive-letter path literals.
        let drive = "F:";
        for reason in [
            "fatal: not a git repository: /work/admin".to_string(),
            "fatal: invalid gitfile format: /work/.git".to_string(),
            "fatal: no path in gitfile: /work/.git".to_string(),
            format!("fatal: gitfile does not point to a valid repository: {drive}/work/admin/.git"),
        ] {
            assert!(git_reason_means_no_repository(&reason), "{reason}");
        }
        // A damaged repository whose path contains the words stays damage.
        for reason in [
            "fatal: bad config line 1 in file /work/not a git repository/.git/config",
            "error: refs/heads/feat does not point to a valid object!",
        ] {
            assert!(!git_reason_means_no_repository(reason), "{reason}");
        }
    }

    #[test]
    fn offline_partial_clone_fetch_is_not_object_damage() {
        // Git 2.43's exact text for an unreachable promisor remote. Its
        // transport line also matches the damage marker "Could not read", so
        // the order of the two checks is load-bearing.
        let offline = "fatal: unable to access 'https://example.invalid/r.git/': Could not resolve host: example.invalid\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\nfatal: could not fetch 2992d22562e72cc4b0de14ee1ba01e94999add3a from promisor remote\n";
        assert!(git_stderr_names_promisor_fetch_failure(offline));
        assert!(git_stderr_names_object_damage(offline));
        // A local read failure in a full clone stays object damage.
        let damaged = "error: Could not read 0123abc\nfatal: bad object HEAD\n";
        assert!(!git_stderr_names_promisor_fetch_failure(damaged));
        // The phrase outside a Git diagnostic line is not a fetch failure.
        assert!(!git_stderr_names_promisor_fetch_failure(
            "warning: branch from promisor remote cleanup\n"
        ));
    }

    #[test]
    fn object_damage_hint_is_anchored_to_git_error_lines() {
        assert!(git_stderr_names_object_damage(
            "error: inflate: data stream error (incorrect header check)\n"
        ));
        assert!(git_stderr_names_object_damage("fatal: bad object HEAD\n"));
        assert!(git_stderr_names_object_damage(
            "error: refs/heads/feat does not point to a valid object!\nerror: Could not read 0123abc\nfatal: bad object HEAD\n"
        ));
        // A path or branch that contains the word is not damage.
        assert!(!git_stderr_names_object_damage(
            "fatal: ambiguous argument 'corrupt_input.rs': unknown revision\n"
        ));
        assert!(!git_stderr_names_object_damage(
            "warning: bad-object-fix is not a branch\n"
        ));
    }

    #[test]
    fn outside_a_work_tree_names_the_missing_repository_not_a_missing_ref() -> std::io::Result<()> {
        // A root that is not a usable work tree fails every base, and the ref
        // messages send the user to `git fetch` or to a different
        // `--base`. Neither repair applies there: `git fetch` fails for the
        // same reason the base did. Reported against a plain directory, where
        // `--base origin/main` printed git's whole `--no-index` usage — 129
        // lines of it — with `ripr:` in front.
        //
        // The two fixtures are the two ways the probe establishes it, and
        // neither depends on where the temp directory happens to live: a bare
        // repository makes `--is-inside-work-tree` print `false`, and an
        // invalid gitfile makes it exit nonzero. A plain directory outside any
        // checkout takes the second path, so it is the second fixture's case.
        let bare = unique_fixture_root("no-work-tree-bare")?;
        run_git_checked(&bare, &["init", "--bare", "--quiet", "."])?;
        let gitfile = unique_fixture_root("no-work-tree-gitfile")?;
        fs::write(gitfile.join(".git"), "not a gitfile\n")?;

        for dir in [&bare, &gitfile] {
            // Assert the fixture before reading anything into the message: a
            // root that is a work tree would make this pass for another reason.
            let probe = crate::git::run_git_output_with_deadline(
                dir,
                &["rev-parse", "--is-inside-work-tree"],
                None,
            )
            .map_err(std::io::Error::other)?;
            assert!(
                !(probe.status.success()
                    && String::from_utf8_lossy(&probe.stdout).trim() == "true"),
                "fixture {} is a work tree, so this test proves nothing",
                dir.display()
            );

            for base in [Some("origin/main"), None] {
                let err = load_diff(dir, base, None, None)
                    .expect_err("expected an error outside a work tree");
                assert!(
                    err.contains("not inside a Git work tree"),
                    "expected the repository state to be named for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    err.contains("the analysis did not run"),
                    "expected the did-not-run boundary for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    err.contains("--root <path>"),
                    "expected the next action for {base:?} in {}, got: {err}",
                    dir.display()
                );
                // Discriminators. The ref advice is wrong here, and so is git's
                // own text; neither may reach the user in this state.
                assert!(
                    !err.contains("does not resolve to a commit") && !err.contains("git fetch"),
                    "ref-repair advice must not be given for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    !err.contains("could not resolve a default base"),
                    "default-base search advice must not be given for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    !err.contains("--no-index") && !err.contains("invalid gitfile"),
                    "raw git output must not reach the user for {base:?} in {}, got: {err}",
                    dir.display()
                );
            }
        }

        ignore_remove_dir_all(&bare);
        ignore_remove_dir_all(&gitfile);
        Ok(())
    }

    #[test]
    fn parse_gitfile_gitdir_reads_lf_crlf_and_rejects_empty_or_invalid() {
        assert_eq!(parse_gitfile_gitdir("gitdir: vanished\n"), Some("vanished"));
        assert_eq!(
            parse_gitfile_gitdir("gitdir: vanished\r\n"),
            Some("vanished")
        );
        assert_eq!(
            parse_gitfile_gitdir("gitdir: vanished\nextra\n"),
            Some("vanished\nextra")
        );
        assert_eq!(
            parse_gitfile_gitdir("gitdir: /abs/path\n"),
            Some("/abs/path")
        );
        // Drive-letter spellings are assembled from parts: check-local-context
        // forbids a contiguous Windows path literal in tracked files.
        let drive = "C:";
        let windows_gitdir = format!(r"{drive}\ripr-gitdir-fixture\admin");
        let windows_gitfile = format!("gitdir: {windows_gitdir}\n");
        assert_eq!(
            parse_gitfile_gitdir(&windows_gitfile),
            Some(windows_gitdir.as_str())
        );
        // Git keeps spaces after the required `gitdir: ` prefix.
        assert_eq!(parse_gitfile_gitdir("gitdir:   \n"), Some("  "));
        assert_eq!(parse_gitfile_gitdir("not a gitfile\n"), None);
        assert_eq!(parse_gitfile_gitdir("gitdir:\n"), None);
        assert_eq!(parse_gitfile_gitdir("gitdir:vanished\n"), None);
        assert_eq!(parse_gitfile_gitdir("gitdir: vanished"), None);
        assert_eq!(parse_gitfile_gitdir("gitdir: \n"), None);
        assert_eq!(parse_gitfile_gitdir(""), None);
    }

    #[test]
    fn missing_gitdir_target_message_is_disk_only() -> std::io::Result<()> {
        // Detection must not depend on Git having run or on a particular
        // stderr wording: a gitfile whose target is missing is enough.
        let root = unique_fixture_root("missing-gitdir-disk")?;
        fs::write(root.join(".git"), "gitdir: vanished-admin\n")?;
        let message = missing_gitdir_target_message(&root).unwrap_or_default();
        assert!(
            message.contains("git worktree repair")
                && message.contains("git submodule update --init"),
            "expected the missing-gitdir repair from the gitfile alone, got: {message}"
        );
        assert!(
            !message.contains("not inside a Git work tree"),
            "disk detection must not fall through to the work-tree message: {message}"
        );

        let plain = unique_fixture_root("missing-gitdir-disk-plain")?;
        assert!(
            missing_gitdir_target_message(&plain).is_none(),
            "a directory without a gitfile is not this case"
        );

        let no_space = unique_fixture_root("missing-gitdir-disk-no-space")?;
        fs::write(no_space.join(".git"), "gitdir:vanished\n")?;
        assert!(
            missing_gitdir_target_message(&no_space).is_none(),
            "a gitfile missing the required space after gitdir: is invalid, not missing"
        );

        let blocked = unique_fixture_root("missing-gitdir-disk-notadir")?;
        fs::write(blocked.join("blocker"), "not a directory")?;
        fs::write(blocked.join(".git"), "gitdir: blocker/nested\n")?;
        let blocked_message = missing_gitdir_target_message(&blocked).unwrap_or_default();
        assert!(
            blocked_message.contains("git worktree repair"),
            "a gitdir path blocked by a non-directory component is missing, got: {blocked_message}"
        );

        #[cfg(unix)]
        {
            let dangling = unique_fixture_root("missing-gitdir-disk-dangling")?;
            std::os::unix::fs::symlink("vanished-symlink-target", dangling.join("dangling-admin"))?;
            fs::write(dangling.join(".git"), "gitdir: dangling-admin\n")?;
            let dangling_message = missing_gitdir_target_message(&dangling).unwrap_or_default();
            assert!(
                dangling_message.contains("git worktree repair"),
                "a dangling gitdir symlink is missing, got: {dangling_message}"
            );
            ignore_remove_dir_all(&dangling);
        }

        ignore_remove_dir_all(&root);
        ignore_remove_dir_all(&plain);
        ignore_remove_dir_all(&no_space);
        ignore_remove_dir_all(&blocked);
        Ok(())
    }

    #[test]
    fn missing_gitfile_gitdir_names_worktree_or_submodule_repair() -> std::io::Result<()> {
        // #6927: a checkout whose `.git` is a gitfile pointing at a vanished
        // gitdir is still a repository checkout. "run it from inside your
        // repository" is the wrong repair. Detection is on disk (`.git` is a
        // file, `gitdir:` target is missing), not Git's stderr wording.
        let relative = unique_fixture_root("missing-gitdir-rel")?;
        fs::write(relative.join(".git"), "gitdir: vanished-admin\n")?;

        let absolute = unique_fixture_root("missing-gitdir-abs")?;
        let missing_abs = unique_fixture_path("vanished-abs-admin");
        assert!(
            !missing_abs.exists(),
            "absolute gitdir fixture must not exist before the probe"
        );
        fs::write(
            absolute.join(".git"),
            format!("gitdir: {}\n", missing_abs.display()),
        )?;

        let crlf = unique_fixture_root("missing-gitdir-crlf")?;
        fs::write(crlf.join(".git"), "gitdir: vanished-crlf-admin\r\n")?;

        for dir in [&relative, &absolute, &crlf] {
            for base in [Some("origin/main"), None] {
                let err = load_diff(dir, base, None, None)
                    .expect_err("expected a refusal when the gitfile gitdir target is missing");
                assert!(
                    err.contains("gitdir") && err.contains("missing"),
                    "expected the missing-gitdir cause for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    err.contains("the analysis did not run"),
                    "expected the did-not-run boundary for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    err.contains("git worktree repair")
                        && err.contains("git submodule update --init"),
                    "expected the worktree/submodule repair for {base:?} in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    !err.contains("not inside a Git work tree")
                        && !err.contains("Run from inside a repository"),
                    "generic work-tree advice must not be given for a missing gitdir in {}, got: {err}",
                    dir.display()
                );
                assert!(
                    !err.contains("does not resolve to a commit") && !err.contains("git fetch"),
                    "ref-repair advice must not be given for a missing gitdir in {}, got: {err}",
                    dir.display()
                );
            }
        }

        // Absolute spelling must appear as written on this host (Windows
        // backslashes included), not as a POSIX rewrite.
        let abs_err = load_diff(&absolute, Some("origin/main"), None, None)
            .expect_err("absolute missing gitdir must refuse");
        let abs_shown = crate::terminal_text::terminal_safe(missing_abs.display().to_string());
        assert!(
            abs_err.contains(&abs_shown),
            "expected the native missing gitdir path `{abs_shown}` in: {abs_err}"
        );

        // Negative controls that do not depend on where the temp root lives:
        // an invalid gitfile, and a gitfile whose target exists, stay on the
        // work-tree message. A plain directory outside any checkout is the
        // same arm and is pinned by
        // `outside_a_work_tree_names_the_missing_repository_not_a_missing_ref`.
        let invalid = unique_fixture_root("missing-gitdir-invalid")?;
        fs::write(invalid.join(".git"), "not a gitfile\n")?;
        let no_space = unique_fixture_root("missing-gitdir-no-space")?;
        fs::write(no_space.join(".git"), "gitdir:vanished\n")?;
        let present_target = unique_fixture_root("missing-gitdir-present-target")?;
        let existing_admin = unique_fixture_root("existing-admin-not-git")?;
        fs::write(
            present_target.join(".git"),
            format!("gitdir: {}\n", existing_admin.display()),
        )?;

        for (dir, label) in [
            (&invalid, "invalid gitfile"),
            (
                &no_space,
                "gitfile missing the required space after gitdir:",
            ),
            (&present_target, "gitfile whose gitdir exists"),
        ] {
            let err = load_diff(dir, Some("origin/main"), None, None)
                .expect_err("expected a refusal outside a usable work tree");
            assert!(
                err.contains("not inside a Git work tree"),
                "{label} must keep the work-tree message, got: {err}"
            );
            assert!(
                !err.contains("git worktree repair")
                    && !err.contains("git submodule update --init"),
                "{label} must not take the missing-gitdir repair, got: {err}"
            );
        }

        ignore_remove_dir_all(&relative);
        ignore_remove_dir_all(&absolute);
        ignore_remove_dir_all(&crlf);
        ignore_remove_dir_all(&invalid);
        ignore_remove_dir_all(&no_space);
        ignore_remove_dir_all(&present_target);
        ignore_remove_dir_all(&existing_admin);
        Ok(())
    }

    #[test]
    fn resolve_default_base_commit_returns_the_ref_and_its_commit() -> std::io::Result<()> {
        // #2261 (RIPR-SPEC-0142 amendment): the combined export reports the
        // same base the candidate search picks and the exact commit the
        // analysis will diff against.
        let dir = unique_fixture_root("resolve-default-base-commit")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let expected = String::from_utf8(
            git_ref_output(&dir, "HEAD", None)
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "git HEAD was not resolved")
                })?
                .stdout,
        )
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?
        .trim()
        .to_string();

        let (base, commit) =
            resolve_default_base_commit(&dir, None).map_err(std::io::Error::other)?;
        assert_eq!(base, "main", "expected the local main fallback");
        assert_eq!(commit, expected, "expected HEAD's exact commit");

        // A workspace with no resolvable default base fails closed with the
        // named error instead of fabricating a commit identity. A repo whose
        // only branch is neither main nor master has no candidate in the
        // loader's default-base search order.
        let bare = unique_fixture_root("resolve-default-base-commit-empty")?;
        ignore_remove_dir_all(&bare);
        init_git_repo(&bare, "trunk")?;
        let err = resolve_default_base_commit(&bare, None)
            .expect_err("expected a named error when no default base resolves");
        assert!(
            err.contains("could not resolve a default base"),
            "expected the candidate-search error, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        ignore_remove_dir_all(&bare);
        Ok(())
    }

    #[test]
    fn working_tree_probe_error_warning_names_both_failure_arms() {
        // #2074 review: the contracted phrasings are unit-testable without
        // capturing stderr.
        let spawn_err = working_tree_probe_error_warning("git could not be run: not a directory");
        assert!(spawn_err.contains("git could not be run"));
        assert!(spawn_err.contains("disclosure may be incomplete"));
        let exit_err =
            working_tree_probe_error_warning("git status exited with exit code: 128: fatal");
        assert!(exit_err.contains("git status exited with"));
    }

    #[test]
    fn git_operation_probe_detects_rebase_merge_and_cherry_pick_markers() -> std::io::Result<()> {
        let dir = unique_fixture_root("git-operation-markers")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        for (marker, expected) in [
            ("rebase-merge", GitOperation::RebaseMerge),
            ("rebase-apply", GitOperation::RebaseApply),
            ("MERGE_HEAD", GitOperation::Merge),
            ("CHERRY_PICK_HEAD", GitOperation::CherryPick),
        ] {
            let marker_path = git_marker_path(&dir, marker)?;
            if marker.ends_with("-merge") || marker.ends_with("-apply") {
                fs::create_dir_all(&marker_path)?;
            } else {
                fs::write(&marker_path, "marker\n")?;
            }

            assert_eq!(
                git_operation_in_progress(&dir, None),
                Some(expected),
                "expected Git marker {marker} to be detected at {}",
                marker_path.display()
            );

            if marker_path.is_dir() {
                fs::remove_dir_all(&marker_path)?;
            } else {
                fs::remove_file(&marker_path)?;
            }
            assert_eq!(git_operation_in_progress(&dir, None), None);
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn git_operation_warning_qualifies_head_and_conflict_markers() {
        let rebase_warning = git_operation_warning(GitOperation::RebaseMerge);
        assert!(rebase_warning.contains("mid-rebase"));
        assert!(rebase_warning.contains("HEAD may identify an ephemeral replay commit"));
        assert!(rebase_warning.contains("working tree may contain conflict markers"));
        assert!(rebase_warning.contains("Results may be distorted"));

        let merge_warning = git_operation_warning(GitOperation::Merge);
        assert!(merge_warning.contains("mid-merge"));
        assert!(!merge_warning.contains("ephemeral replay commit"));

        let cherry_pick_warning = git_operation_warning(GitOperation::CherryPick);
        assert!(cherry_pick_warning.contains("mid-cherry-pick"));
        assert!(!cherry_pick_warning.contains("ephemeral replay commit"));
    }

    fn git_marker_path(dir: &Path, marker: &str) -> std::io::Result<PathBuf> {
        let output = crate::git::run_git_output_with_deadline(
            dir,
            &["rev-parse", "--git-path", marker],
            None,
        )
        .map_err(std::io::Error::other)?;
        if !output.status.success() {
            return Err(std::io::Error::other(format!(
                "git rev-parse --git-path {marker} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(dir.join(path))
    }

    #[test]
    fn working_tree_probe_distinguishes_error_from_clean() -> std::io::Result<()> {
        // A file (not a directory) as the probe root fails deterministically
        // on every host: spawn errors with "not a directory" (#2074). A plain
        // non-repo temp dir is NOT a portable error case — git walks up to a
        // parent repo when one exists.
        let file = unique_fixture_path("wt-probe-notdir");
        fs::write(&file, "not a directory\n")?;

        match working_tree_probe(&file) {
            WorkingTreeProbe::Error(reason) => {
                // The spawn-failure arm carries the contracted phrasing.
                assert!(
                    reason.contains("git could not be run"),
                    "unexpected probe error: {reason}"
                );
            }
            other => {
                return Err(std::io::Error::other(format!(
                    "expected probe error for a file-as-root, got {other:?}"
                )));
            }
        }
        // The public fn still fails closed to false on a probe error.
        if working_tree_has_tracked_changes(&file) {
            return Err(std::io::Error::other(
                "a failed probe must not report tracked changes",
            ));
        }
        // The Result form keeps the failure, so pilot can say the change is
        // unavailable instead of reading the tree as clean.
        if probe_working_tree_tracked_changes_within(&file, Some(WORKING_TREE_PROBE_DEADLINE))
            .is_ok()
        {
            return Err(std::io::Error::other(
                "a failed probe must surface as an error, not clean or dirty",
            ));
        }

        if let Ok(()) = fs::remove_file(&file) {}
        Ok(())
    }

    #[test]
    fn tracked_change_detector_ignores_untracked_only_files() -> std::io::Result<()> {
        let dir = unique_fixture_root("tracked-change-untracked-only")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("scratch.rs"), "fn scratch() {}\n")?;

        if working_tree_has_tracked_changes(&dir) {
            return Err(std::io::Error::other(
                "untracked-only files must not trigger tracked worktree disclosure",
            ));
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn tracked_change_detector_detects_tracked_edit() -> std::io::Result<()> {
        let dir = unique_fixture_root("tracked-change-edit")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        fs::write(dir.join("README"), "changed\n")?;

        if !working_tree_has_tracked_changes(&dir) {
            return Err(std::io::Error::other(
                "tracked edits must trigger tracked worktree disclosure",
            ));
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// RIPR-SPEC-0116 amendment: the dirty-tree default counts a staged or
    /// unstaged edit of any tracked file, and no untracked file, routed or
    /// not: the working-tree diff cannot contain an untracked file.
    #[test]
    fn uncommitted_change_detector_counts_tracked_edits_not_untracked_files() -> std::io::Result<()>
    {
        let dir = unique_fixture_root("uncommitted-change-detector")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        let dirty = |label: &str, expected: bool| -> std::io::Result<()> {
            if working_tree_has_uncommitted_changes(&dir, None) == expected {
                Ok(())
            } else {
                Err(std::io::Error::other(format!(
                    "{label}: expected dirty={expected}"
                )))
            }
        };
        dirty("clean tree", false)?;
        fs::write(dir.join("notes.txt"), "scratch\n")?;
        dirty("untracked file no adapter reads", false)?;
        fs::create_dir_all(dir.join("tests/nested"))?;
        fs::write(dir.join("tests/nested/new.rs"), "#[test]\nfn t() {}\n")?;
        dirty("untracked routed file in an untracked directory", false)?;
        fs::write(dir.join("README"), "changed\n")?;
        dirty("tracked edit beside an untracked routed file", true)?;
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn porcelain_z_records_decide_dirtiness_without_misreading_rename_sources() {
        assert!(!porcelain_z_has_uncommitted_source_work(b""));
        assert!(!porcelain_z_has_uncommitted_source_work(b"?? notes.txt\0"));
        assert!(!porcelain_z_has_uncommitted_source_work(b"?? src/new.rs\0"));
        assert!(porcelain_z_has_uncommitted_source_work(b"A  src/new.rs\0"));
        assert!(porcelain_z_has_uncommitted_source_work(b" M README\0"));
        // A rename record is a tracked change; its second NUL field (the
        // old path) is never parsed as a record of its own.
        assert!(porcelain_z_has_uncommitted_source_work(
            b"R  new.txt\0?? old.txt\0"
        ));
    }

    #[test]
    fn tracked_change_detector_ignores_parent_repo_changes_outside_root() -> std::io::Result<()> {
        let dir = unique_fixture_root("tracked-change-parent-dirty")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;
        let nested = dir.join("nested-workspace");
        fs::create_dir_all(&nested)?;
        fs::write(dir.join("README"), "changed outside nested root\n")?;

        if working_tree_has_tracked_changes(&nested) {
            return Err(std::io::Error::other(
                "tracked edits outside the requested root must not trigger tracked worktree disclosure",
            ));
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn zero_deadline_diff_load_fails_with_the_named_timeout_error() -> std::io::Result<()> {
        // #2303: a deadline that cannot be met fails before spawning with the
        // named, matchable typed `git_invocation_timeout` error — the kind the
        // LSP refresh path converts into a committed limited snapshot.
        let dir = unique_fixture_root("load-diff-zero-deadline")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let public = load_diff(&dir, Some("HEAD"), None, Some(Duration::ZERO))
            .expect_err("a zero deadline must fail the diff load");
        let err = load_diff_core(&dir, Some("HEAD"), None, Some(Duration::ZERO))
            .expect_err("a zero deadline must fail the typed diff load");
        assert_eq!(
            err.to_string(),
            public,
            "public Display must stay byte-identical"
        );
        assert!(
            err.is_git_invocation_timeout(),
            "expected the typed git_invocation_timeout error, got: {err}"
        );
        let lookalike = CoreError::message(err.to_string());
        assert!(
            !lookalike.is_git_invocation_timeout(),
            "re-wrapping the Display as Message must not recover the typed kind"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn zero_deadline_default_base_diff_load_fails_closed() -> std::io::Result<()> {
        // #2613: the CLI's default-base path must pass its deadline through
        // candidate resolution instead of silently falling back to an
        // unbounded Git probe or fabricating a base.
        let dir = unique_fixture_root("load-diff-default-base-zero-deadline")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        let result = load_diff(&dir, None, None, Some(Duration::ZERO));
        let err = result.expect_err("a zero deadline must fail default-base resolution");
        // #6956: the stalled probe reports its timeout; only a genuinely
        // unanswered probe keeps the default-base error.
        assert!(
            err.contains("git_invocation_timeout"),
            "a zero deadline is a timeout, not a missing ref, got: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn zero_deadline_base_probes_fail_closed_instead_of_hanging() -> std::io::Result<()> {
        // #2303: probe-path timeouts degrade to the same fail-closed states
        // as an unresolvable ref — never to a fabricated base or commit.
        let dir = unique_fixture_root("probe-zero-deadline")?;
        ignore_remove_dir_all(&dir);
        init_git_repo(&dir, "main")?;

        assert_eq!(
            resolve_base_commit(&dir, Some("HEAD"), Some(Duration::ZERO)),
            None
        );
        let err = resolve_default_base_commit(&dir, Some(Duration::ZERO))
            .expect_err("a zero-deadline default-base search must fail closed");
        assert!(
            err.contains("could not resolve a default base"),
            "expected the candidate-search error, got: {err}"
        );

        // The same workspace resolves normally without a deadline, proving
        // the failure above is the deadline, not the fixture.
        assert!(
            resolve_base_commit(&dir, Some("HEAD"), None).is_some(),
            "unbounded probe must resolve HEAD in the same repo"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }
}
