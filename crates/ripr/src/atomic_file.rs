//! Atomic replacement for small on-disk artifacts and cache entries.

use std::io::Write;
use std::path::Path;

mod contained;
pub(crate) use contained::ContainedFile;
pub(crate) mod replace_retry;

static TEMP_FILE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Refuse to analyze a workspace whose default output tree
/// (`{root}/target`, `{root}/target/ripr`) is a link that resolves outside
/// the workspace (#7781). A committed `target -> /elsewhere` symlink is
/// repository-controlled content; following it would let an untrusted repo
/// choose where cache and workflow artifacts are written. Links that stay
/// inside the workspace, and an explicit `RIPR_CACHE_DIR`, are unaffected.
///
/// A non-empty `RIPR_CACHE_DIR` skips the whole check, so this entry point is
/// only for commands whose output is entirely redirected by that variable;
/// report-only writers use [`ensure_report_output_contained`].
pub(crate) fn ensure_default_output_contained(root: &Path) -> Result<(), String> {
    ensure_default_output_contained_recovering(root, OutputRecovery::Cache)
}

fn ensure_default_output_contained_recovering(
    root: &Path,
    recovery: OutputRecovery,
) -> Result<(), String> {
    let cache_dir_env = std::env::var("RIPR_CACHE_DIR").ok();
    check_output_tree(root, cache_dir_env.as_deref(), recovery)?;
    // An explicit `RIPR_CACHE_DIR` waives the check above, so the default tree
    // self-ignores only once it is established as contained on its own.
    if cache_dir_env.is_none_or(|value| value.trim().is_empty())
        || ensure_default_output_contained_with(root, None).is_ok()
    {
        register_self_ignoring_output_root(root);
    }
    Ok(())
}

/// [`ensure_default_output_contained`] for commands that never write to the
/// cache directory (`pr-comments`, `review-comments`, `gate evaluate`): an
/// explicit `RIPR_CACHE_DIR` redirects only the cache, so it must not waive the
/// `target` / `target/ripr/*` link check for the reports and review artifacts
/// these commands still write under the workspace.
pub(crate) fn ensure_report_output_contained(root: &Path) -> Result<(), String> {
    ensure_default_output_contained_with(root, None)?;
    register_self_ignoring_output_root(root);
    Ok(())
}

/// `ripr pilot`'s guard: it writes the cache and, under `--out`, its reports.
/// `RIPR_CACHE_DIR` moves only the cache, so an `out_dir` under
/// `{root}/target/ripr` is judged as well, whether it is the default or a typed
/// `--out`: ripr prints `ripr pilot --out <root>/target/ripr/pilot` itself
/// (#9365). Every existing component of that directory must stay inside the
/// workspace, and a `..` below the root is refused. A path that only starts
/// under that tree and climbs out of it (`target/ripr/../reports`) is the
/// caller's own choice like any other `--out`, unless a `..` in it climbs from
/// a link, where the path leads somewhere else than it reads.
pub(crate) fn ensure_pilot_output_contained(root: &Path, out_dir: &Path) -> Result<(), String> {
    ensure_default_output_contained_recovering(root, OutputRecovery::Pilot)?;
    if let Some((spelled_root, below_root)) = spelled_under_output_tree(root, out_dir) {
        pilot_report_output_refusal(root)?;
        if leaves_output_tree_as_spelled(&spelled_root, &below_root) {
            return Ok(());
        }
        ensure_path_within_root(&spelled_root, &spelled_root.join(below_root), "ripr output")
            .map_err(|refusal| {
                format!(
                    "{}. Next step: fix that path, or {}",
                    refusal.trim_end_matches('.'),
                    pilot_relocation(root)
                )
            })?;
        register_self_ignoring_output_root(root);
    }
    Ok(())
}

/// When `out_dir` is under `{root}/target/ripr`, the leading part of it that
/// names the workspace root and the rest as typed.
///
/// The root is found by where a leading part resolves, so `../..`, a path
/// through a symlinked checkout and a symlinked `--root` all count. The rest is
/// compared as spelled, because a linked `target` resolves elsewhere.
fn spelled_under_output_tree(
    root: &Path,
    out_dir: &Path,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    use std::path::Component;
    let canonical_root = root.canonicalize().ok()?;
    let out = lexical_absolute(out_dir)?;
    // Deepest first: `crates/a/../..` must name the root as a whole.
    out.ancestors().find_map(|prefix| {
        if prefix.canonicalize().ok()? != canonical_root {
            return None;
        }
        let rest = out.strip_prefix(prefix).ok()?;
        let mut collapsed = std::path::PathBuf::new();
        for part in rest.components() {
            match part {
                Component::ParentDir if !collapsed.pop() => return None,
                Component::ParentDir => {}
                other => collapsed.push(other),
            }
        }
        (rest.starts_with(DEFAULT_OUTPUT_ROOT) || collapsed.starts_with(DEFAULT_OUTPUT_ROOT))
            .then(|| (prefix.to_path_buf(), rest.to_path_buf()))
    })
}

/// Whether `below_root` ends outside `target/ripr` once its `..` parts are
/// taken, and none of them climbs from a link or a path that can't be read.
fn leaves_output_tree_as_spelled(root: &Path, below_root: &Path) -> bool {
    use std::path::Component;
    let mut collapsed = std::path::PathBuf::new();
    for part in below_root.components() {
        if part != Component::ParentDir {
            collapsed.push(part);
            continue;
        }
        match std::fs::symlink_metadata(root.join(&collapsed)) {
            Ok(entry) if entry.file_type().is_symlink() => return false,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
        if !collapsed.pop() {
            return false;
        }
    }
    !collapsed.starts_with(DEFAULT_OUTPUT_ROOT)
}

/// Why `ripr pilot` would refuse its default report directory, without writing.
pub(crate) fn pilot_report_output_refusal(root: &Path) -> Result<(), String> {
    check_output_tree(root, None, OutputRecovery::Pilot)
}

/// Which next step an output-tree refusal can truthfully offer.
#[derive(Clone, Copy)]
enum OutputRecovery {
    /// `RIPR_CACHE_DIR` alone moves the caller's output.
    Cache,
    /// `ripr pilot` also writes reports, so it needs `--out` as well.
    Pilot,
}

/// Pilot's relocation, bound to `root` so the example can be pasted from any
/// directory.
fn pilot_relocation(root: &Path) -> String {
    // The shared display drops the Windows verbatim prefix, which a shell
    // would not hand back intact.
    let root = root
        .canonicalize()
        .ok()
        .and_then(|resolved| crate::output::path::command_root_display(root, &resolved).ok())
        .map_or_else(
            || "<workspace root>".to_string(),
            |display| crate::agent::loop_commands::shell_arg(&display),
        );
    format!(
        "move both outputs by adding RIPR_CACHE_DIR and an --out outside target/ to the command, for example: RIPR_CACHE_DIR=/var/cache/ripr ripr pilot --root {root} --out /tmp/ripr-pilot"
    )
}

impl OutputRecovery {
    fn for_link(self, root: &Path) -> String {
        match self {
            Self::Cache => {
                "choose the location yourself, for example: RIPR_CACHE_DIR=/var/cache/ripr ripr check"
                    .to_string()
            }
            Self::Pilot => pilot_relocation(root),
        }
    }

    fn for_unreadable(self, root: &Path) -> String {
        match self {
            Self::Cache => "set RIPR_CACHE_DIR to another location".to_string(),
            Self::Pilot => pilot_relocation(root),
        }
    }
}

/// Repository-relative default output tree that ignores itself.
pub(crate) const DEFAULT_OUTPUT_ROOT: &str = "target/ripr";

/// Contents of `target/ripr/.gitignore`. `*` covers the file itself, so
/// ripr's whole output tree stays out of `git status` with no step from the
/// user, the way `.pytest_cache` and `.ruff_cache` ignore themselves.
pub(crate) const DEFAULT_OUTPUT_ROOT_GITIGNORE: &str =
    "# Created by ripr: everything under target/ripr is ripr's own disposable output.\n*\n";

/// `{root}/target/ripr` trees a workspace output guard has established as contained
/// in this process, in lexical absolute form. Writes below one of them mark it
/// self-ignoring ([`mark_self_ignoring_output_root`]). Presence of the ignore
/// file is re-checked on each such write (one `lstat`), so a tree deleted and
/// recreated inside a long-lived LSP or MCP process is marked again.
static SELF_IGNORING_OUTPUT_ROOTS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

fn self_ignoring_output_roots() -> std::sync::MutexGuard<'static, Vec<std::path::PathBuf>> {
    match SELF_IGNORING_OUTPUT_ROOTS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Lexical absolute form used to match guarded roots against write paths:
/// relative paths are joined to the current directory and `.` components
/// dropped, without touching the filesystem.
fn lexical_absolute(path: &Path) -> Option<std::path::PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    Some(
        absolute
            .components()
            .filter(|component| !matches!(component, std::path::Component::CurDir))
            .collect(),
    )
}

/// Record that `{root}/target/ripr` is contained and is ripr's to mark, and
/// mark it now when it already exists (a tree an older ripr left unignored).
/// Creating nothing here keeps a command that refuses after its guard from
/// leaving a `target/` behind; a missing tree is marked by the first write
/// that creates it.
fn register_self_ignoring_output_root(root: &Path) {
    if !root.is_dir() {
        return;
    }
    let Some(tree) = lexical_absolute(&root.join(DEFAULT_OUTPUT_ROOT)) else {
        return;
    };
    write_self_ignore_file(&tree);
    let mut roots = self_ignoring_output_roots();
    if !roots.contains(&tree) {
        roots.push(tree);
    }
}

/// Called after an atomic write created `dir`: when `dir` lies in a guarded
/// `target/ripr` tree, give that tree its self-ignore file. Matching is
/// lexical; a writer that spells the tree differently from its guard (another
/// symlinked spelling of the same directory) is simply not matched, and the
/// next guard call marks the then-existing tree.
fn mark_self_ignoring_output_root(dir: &Path) {
    if self_ignoring_output_roots().is_empty() {
        return;
    }
    let Some(dir) = lexical_absolute(dir) else {
        return;
    };
    let tree = self_ignoring_output_roots()
        .iter()
        .find(|tree| dir.starts_with(tree))
        .cloned();
    if let Some(tree) = tree {
        write_self_ignore_file(&tree);
    }
}

/// Make ripr's default output tree (`{root}/target/ripr`) ignore itself.
///
/// Python and TypeScript projects do not ignore Cargo's `target/`
/// convention, so without this the first `ripr check` left `?? target/` in
/// `git status`, one `git add -A` away from committing ripr's reports, and
/// every run asked the user to edit their `.gitignore`. The repository's own
/// `.gitignore` is never touched.
///
/// Best effort and idempotent: only an existing real directory is marked,
/// the file is created exclusively (`create_new`, which also refuses to
/// follow a link planted at that name) and never rewritten, so a user's own
/// file there is kept. Any failure (a read-only checkout, a race with another
/// ripr process) leaves the tree as it was; the doctor and first-check ignore
/// probes ask git directly, so they still report an uncovered tree honestly.
///
/// Returns whether an ignore file (ripr's or the user's) is now present.
fn write_self_ignore_file(tree: &Path) -> bool {
    let is_real_dir =
        std::fs::symlink_metadata(tree).is_ok_and(|metadata| metadata.file_type().is_dir());
    if !is_real_dir {
        return false;
    }
    let ignore = tree.join(".gitignore");
    if std::fs::symlink_metadata(&ignore).is_ok() {
        return true;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&ignore)
    else {
        return false;
    };
    if file
        .write_all(DEFAULT_OUTPUT_ROOT_GITIGNORE.as_bytes())
        .is_err()
    {
        // A partial ignore file is worse than none: drop it so the next
        // write retries cleanly.
        drop(file);
        let _ = std::fs::remove_file(&ignore);
        return false;
    }
    true
}

/// Guard for report writers that take no `--root` (`evidence-health`, `zero`,
/// `first-action`, `pr-evidence`, baselines): a cwd-relative default `--out`
/// such as `target/ripr/reports/x.json` is resolved against the current
/// directory, so a committed `target -> /elsewhere` link there would redirect
/// the write (#11477). Absolute paths are the caller's explicit choice and are
/// not judged here.
pub(crate) fn ensure_relative_output_contained(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    let cwd = std::env::current_dir().map_err(|error| {
        format!("refusing to write ripr output: cannot resolve current directory: {error}")
    })?;
    ensure_relative_output_contained_in(&cwd, path)
}

pub(crate) fn ensure_relative_output_contained_in(cwd: &Path, path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    ensure_report_output_contained(cwd)?;
    ensure_output_tree_contained(cwd, path)
}

/// Judge only the ancestry of one `path` a command is about to write, resolved
/// against `base`. For commands whose output directory the caller can move:
/// a link at an unrelated default directory does not block them, as
/// [`ensure_relative_output_contained_in`] would. An absolute path is the
/// caller's explicit choice.
pub(crate) fn ensure_output_tree_contained(base: &Path, path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    // #17514: ripr's fixed in-repository output trees (`.ripr/` for
    // `baseline create`'s default `.ripr/gate-baseline.json` and the
    // documented `--out-jsonl` ledgers, and anything deeper than the
    // `target/ripr/<child>` level judged above) are repository content too.
    // A committed `.ripr -> /elsewhere` link would redirect a fixed-name
    // write, so judge every existing ancestor of such a path. Other relative
    // paths are the caller's own choice and stay unjudged, so a deliberate
    // `out -> /mnt/share` link keeps working.
    // Only a path that starts in one of those trees (after any `./`) is
    // judged; `../target/...` from a workspace member is the caller's choice.
    let first = path
        .components()
        .find(|part| !matches!(part, std::path::Component::CurDir));
    if first.is_some_and(|part| {
        matches!(part, std::path::Component::Normal(name) if name == ".ripr" || name == "target")
    }) {
        ensure_path_within_root(base, &base.join(path), "ripr output")?;
    }
    Ok(())
}

pub(crate) fn ensure_default_output_contained_with(
    root: &Path,
    cache_dir_env: Option<&str>,
) -> Result<(), String> {
    check_output_tree(root, cache_dir_env, OutputRecovery::Cache)
}

fn check_output_tree(
    root: &Path,
    cache_dir_env: Option<&str>,
    recovery: OutputRecovery,
) -> Result<(), String> {
    if cache_dir_env.is_some_and(|value| !value.trim().is_empty()) {
        return Ok(());
    }
    // A missing or non-directory root writes nothing here; leave it to the
    // caller's own root validation so its established error is preserved.
    if !root.is_dir() {
        return Ok(());
    }
    let canonical_root = root.canonicalize().map_err(|error| {
        format!(
            "refusing to write ripr output: cannot resolve workspace root {}: {error}",
            root.display()
        )
    })?;
    // Compare resolved locations rather than asking `is_symlink`, so NTFS
    // junctions and other aliases are judged by where they actually land.
    let mut candidates: Vec<std::path::PathBuf> = [
        "target",
        "target/ripr",
        "target/ripr/cache",
        "target/ripr/reports",
        // `reports ci-packet` writes `target/ci/labels.json`.
        "target/ci",
    ]
    .iter()
    .map(|relative| root.join(relative))
    .collect();
    // Every other output sub-tree (`review`, `workflow`, `receipts`, ...) is a
    // direct child of `target/ripr`; a committed link at any of them redirects
    // that command family just as `target` does.
    // Fail closed: only a missing directory has nothing to enumerate.
    let ripr_dir = root.join("target/ripr");
    match std::fs::read_dir(&ripr_dir) {
        Ok(entries) => {
            let mut children = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!(
                        "refusing to write ripr output: cannot enumerate {}: {error}; check that the directory is readable, or {}",
                        ripr_dir.display(),
                        recovery.for_unreadable(root)
                    )
                })?;
                children.push(entry.path());
            }
            children.sort();
            candidates.extend(children);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "refusing to write ripr output: cannot enumerate {}: {error}; check that the directory is readable, or {}",
                ripr_dir.display(),
                recovery.for_unreadable(root)
            ));
        }
    }
    for path in candidates {
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            _ => {}
        }
        match resolved_containment(&path, &canonical_root) {
            ResolvedContainment::Contained | ResolvedContainment::Vanished => continue,
            ResolvedContainment::Outside => {
                return refuse_containment_outside(
                    &path,
                    root,
                    OutputContainmentRefusal::DefaultTree(recovery),
                );
            }
            ResolvedContainment::Unresolvable => {
                return refuse_containment_unresolvable(
                    &path,
                    root,
                    OutputContainmentRefusal::DefaultTree(recovery),
                );
            }
        }
    }
    Ok(())
}

/// Refuse a write target whose existing ancestry resolves outside `root`
/// (#11477). Lexical containment (no `..`, not absolute) does not stop a
/// committed directory link from redirecting `create_dir_all` and the write
/// that follows. This resolves the deepest existing component of `target`
/// (a dangling or looping link counts as unresolvable) and requires it to stay
/// under the canonical workspace root, before anything is created. A regular
/// file in the way is judged where it is and left for the caller's own
/// create error.
///
/// A `..` component is refused outright: a not-yet-created `new/../..` prefix
/// has no existing ancestor to resolve, so the OS would only apply the
/// traversal after `create_dir_all` made `new`.
///
/// Non-claim: this is check-then-use. A link swapped in between this check and
/// the later `create_dir_all`/write is not defended against; the threat here is
/// a link already committed in a cloned repository. A writer that must also
/// survive a concurrent swap uses [`ContainedFile`] (#6688), which runs this
/// check and then writes through a descriptor-relative, no-follow handle.
pub(crate) fn ensure_path_within_root(
    root: &Path,
    target: &Path,
    what: &str,
) -> Result<(), String> {
    // Only the part below `root` is judged; `--root ../repo` is legitimate.
    if target
        .strip_prefix(root)
        .unwrap_or(target)
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(format!(
            "refusing to write {what}: {} contains a `..` component; remove it and pass a path inside the workspace",
            target.display()
        ));
    }
    let canonical_root = root.canonicalize().map_err(|error| {
        format!(
            "refusing to write {what}: cannot resolve workspace root {}: {error}",
            root.display()
        )
    })?;
    for ancestor in target.ancestors() {
        // A path below a regular file reports `NotADirectory` on Unix (and
        // `NotFound` on Windows). That is an obstacle the later
        // `create_dir_all` reports in its own words, not a link, so keep
        // walking up and judge the file itself.
        match std::fs::symlink_metadata(ancestor) {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            _ => {}
        }
        match resolved_containment(ancestor, &canonical_root) {
            ResolvedContainment::Contained => return Ok(()),
            ResolvedContainment::Vanished => continue,
            ResolvedContainment::Outside => {
                return refuse_containment_outside(
                    ancestor,
                    root,
                    OutputContainmentRefusal::PathWithin { what },
                );
            }
            ResolvedContainment::Unresolvable => {
                return refuse_containment_unresolvable(
                    ancestor,
                    root,
                    OutputContainmentRefusal::PathWithin { what },
                );
            }
        }
    }
    Ok(())
}

enum ResolvedContainment {
    Contained,
    /// The entry existed for `symlink_metadata` but disappeared before
    /// `canonicalize`, as when another ripr run renames a staging file away
    /// (#22436). This is not a dangling link.
    Vanished,
    Outside,
    Unresolvable,
}

/// Resolve `path` and judge whether it stays inside `canonical_root`.
///
/// Call only after `symlink_metadata(path)` has not returned `NotFound`, or
/// when re-checking after a `canonicalize` `NotFound`.
fn resolved_containment(path: &Path, canonical_root: &Path) -> ResolvedContainment {
    invoke_containment_canonicalize_test_hook(path);
    match path.canonicalize() {
        Ok(canonical) if canonical.starts_with(canonical_root) => ResolvedContainment::Contained,
        Ok(_) => ResolvedContainment::Outside,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::symlink_metadata(path) {
                Err(retry) if retry.kind() == std::io::ErrorKind::NotFound => {
                    ResolvedContainment::Vanished
                }
                _ => ResolvedContainment::Unresolvable,
            }
        }
        Err(_) => ResolvedContainment::Unresolvable,
    }
}

enum OutputContainmentRefusal<'a> {
    DefaultTree(OutputRecovery),
    PathWithin { what: &'a str },
}

fn refuse_containment_outside(
    path: &Path,
    root: &Path,
    refusal: OutputContainmentRefusal<'_>,
) -> Result<(), String> {
    match refusal {
        OutputContainmentRefusal::DefaultTree(recovery) => Err(format!(
            "refusing to write ripr output: {} resolves outside the workspace (workspace {}). \
             A repository can check in a link to redirect where ripr writes. Next step: replace it with a real directory, \
             or {}",
            path.display(),
            root.display(),
            recovery.for_link(root)
        )),
        OutputContainmentRefusal::PathWithin { what } => Err(format!(
            "refusing to write {what}: {} resolves outside the workspace (workspace {}). \
             A repository can check in a link to redirect where ripr writes; replace it with a real directory.",
            path.display(),
            root.display()
        )),
    }
}

fn refuse_containment_unresolvable(
    path: &Path,
    root: &Path,
    refusal: OutputContainmentRefusal<'_>,
) -> Result<(), String> {
    match refusal {
        OutputContainmentRefusal::DefaultTree(recovery) => Err(format!(
            "refusing to write ripr output: {} cannot be resolved (dangling or looping link) (workspace {}). \
             A repository can check in a link to redirect where ripr writes. Next step: replace it with a real directory, \
             or {}",
            path.display(),
            root.display(),
            recovery.for_link(root)
        )),
        OutputContainmentRefusal::PathWithin { what } => Err(format!(
            "refusing to write {what}: {} cannot be resolved (dangling or looping link) (workspace {}). \
             A repository can check in a link to redirect where ripr writes; replace it with a real directory.",
            path.display(),
            root.display()
        )),
    }
}

#[cfg(test)]
type ContainmentCanonicalizeTestHook = fn(&Path);

#[cfg(test)]
static CONTAINMENT_CANONICALIZE_TEST_HOOK: std::sync::Mutex<
    Option<ContainmentCanonicalizeTestHook>,
> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(super) fn set_containment_canonicalize_test_hook(
    hook: Option<ContainmentCanonicalizeTestHook>,
) {
    let mut guard = match CONTAINMENT_CANONICALIZE_TEST_HOOK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    *guard = hook;
}

#[cfg(test)]
fn invoke_containment_canonicalize_test_hook(path: &Path) {
    let guard = match CONTAINMENT_CANONICALIZE_TEST_HOOK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(hook) = *guard {
        hook(path);
    }
}

#[cfg(not(test))]
fn invoke_containment_canonicalize_test_hook(_path: &Path) {}

/// The regular file a report path under `root` names, for a reader that
/// prints or summarizes what it finds. The analyzed checkout supplies these
/// paths, so a link at the file itself, or a parent link that resolves outside
/// the root, is refused: following it would print a file from elsewhere on the
/// machine (#17514). `Ok(None)` means no regular file is there. `Err` is a
/// one-line reason that never quotes file content.
pub(crate) fn contained_report_file(
    root: &Path,
    relative: &str,
) -> Result<Option<std::path::PathBuf>, &'static str> {
    let path = root.join(relative);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    if metadata.file_type().is_symlink() {
        return Err("it is a link; delete it, or replace it with a regular file");
    }
    let (Ok(root), Ok(path)) = (root.canonicalize(), path.canonicalize()) else {
        return Err(
            "its location cannot be resolved; check that its parent directories are readable",
        );
    };
    if !path.starts_with(&root) {
        return Err(OUTSIDE_REPORT_DIRECTORY);
    }
    Ok(path.is_file().then_some(path))
}

/// [`contained_report_file`] for a directory the reader lists or looks for.
/// A link that stays inside the root is followed; one that leaves it is
/// refused before anything below it is listed.
pub(crate) fn contained_report_directory(
    root: &Path,
    relative: &str,
) -> Result<Option<std::path::PathBuf>, &'static str> {
    let (Ok(root), Ok(path)) = (root.canonicalize(), root.join(relative).canonicalize()) else {
        return Ok(None);
    };
    if !path.starts_with(&root) {
        return Err(OUTSIDE_REPORT_DIRECTORY);
    }
    Ok(path.is_dir().then_some(path))
}

const OUTSIDE_REPORT_DIRECTORY: &str = "its report directory resolves outside the project; rerun with `target/ripr` as a regular directory inside the repository";

/// Grace before treating a cache staging file as abandoned. A stalled writer
/// older than this may lose staging and fail its best-effort publication.
const STALE_TEMP_GRACE: std::time::Duration = std::time::Duration::from_mins(10);

/// Directories already swept by this process, so a cache with thousands of
/// writes lists each directory once rather than on every write.
static SWEPT_DIRECTORIES: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[derive(Clone, Copy)]
enum ErrorPathPolicy {
    Include,
    Omit,
}

impl ErrorPathPolicy {
    fn suffix(self, path: &Path) -> String {
        match self {
            Self::Include => format!(" {}", path.display()),
            Self::Omit => String::new(),
        }
    }
}

/// Write bytes through a same-directory temporary file, flush them to disk,
/// then atomically replace the destination. The short temporary name keeps
/// the operation usable when the destination filename is near a platform's
/// maximum filename length.
pub(crate) fn write(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    write_with_sync(path, bytes, label, true, ErrorPathPolicy::Include)
}

/// Cache directories whose mutation is currently suppressed, one entry per
/// live [`CacheMutationSuppressed`] guard. Keyed by directory so a read-only
/// caller for one workspace never changes what a concurrent caller for another
/// workspace's cache may write.
static SUPPRESSED_CACHE_DIRS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// While held, no cache write, sweep, prune or build-use marker under the
/// guarded cache directory happens. A read-only command such as
/// `ripr agent status` holds it so the seam inventory it needs cannot rewrite
/// or prune files an attempt's bound verdict already lists (#13945). Reads are
/// unaffected: a cold cache just recomputes, so suppression costs time, never
/// correctness.
pub(crate) struct CacheMutationSuppressed {
    dir: std::path::PathBuf,
}

impl CacheMutationSuppressed {
    pub(crate) fn under(dir: &Path) -> Self {
        let mut dirs = match SUPPRESSED_CACHE_DIRS.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        dirs.push(dir.to_path_buf());
        Self {
            dir: dir.to_path_buf(),
        }
    }
}

impl Drop for CacheMutationSuppressed {
    fn drop(&mut self) {
        let mut dirs = match SUPPRESSED_CACHE_DIRS.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(index) = dirs.iter().position(|dir| *dir == self.dir) {
            dirs.remove(index);
        }
    }
}

/// Whether `path` lies under a cache directory some live guard protects.
pub(crate) fn cache_mutation_suppressed(path: &Path) -> bool {
    let dirs = match SUPPRESSED_CACHE_DIRS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    dirs.iter().any(|dir| path.starts_with(dir))
}

/// Create a cache entry directory, unless a live [`CacheMutationSuppressed`]
/// guard covers it. The write that follows is suppressed too, and an empty
/// cache base would still be probed by later lookups (#21567).
pub(crate) fn create_cache_dir_all(dir: &Path) -> std::io::Result<()> {
    if cache_mutation_suppressed(dir) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)
}

/// Atomically replace an expendable cache entry without forcing a physical
/// flush for every entry. Rename still prevents readers from observing a
/// partial file; the cache may be recomputed after a power loss.
///
/// Cache errors deliberately omit directory, destination, and temporary-file
/// spellings so bounded diagnostics remain portable across checkout/cache
/// roots and safe to retain in public receipts.
pub(crate) fn write_cache(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    if cache_mutation_suppressed(path) {
        return Ok(());
    }
    write_with_sync(path, bytes, label, false, ErrorPathPolicy::Omit)?;
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        sweep_stale_temp_files_once(dir);
    }
    Ok(())
}

pub(crate) fn sweep_stale_temp_files_once(dir: &Path) {
    if cache_mutation_suppressed(dir) {
        return;
    }
    let first_visit = {
        let mut swept = match SWEPT_DIRECTORIES.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        swept.insert(dir.to_path_buf())
    };
    if first_visit {
        sweep_stale_temp_files(dir, std::time::SystemTime::now(), STALE_TEMP_GRACE);
    }
}

/// Remove temporary files that an interrupted atomic write stranded in
/// `dir`: regular files whose names match exactly what this module creates
/// (`.ripr-atomic-<pid>-<nanos>-<seq>.tmp`) and that were last modified more
/// than `grace` before `now`. A younger file may belong to a writer in
/// another process, and anything else (other names, directories, symlinks)
/// is not ours to delete. Best effort: failures are ignored because a
/// stranded temporary file costs only disk space. A writer stalled for longer
/// than `grace` can lose its temporary file; its rename then fails and that
/// cache write is skipped, never published wrong. Returns how many files were
/// removed.
pub(crate) fn sweep_stale_temp_files(
    dir: &Path,
    now: std::time::SystemTime,
    grace: std::time::Duration,
) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_stranded_temp_name) {
            continue;
        }
        let path = entry.path();
        // `symlink_metadata` so a link planted at a matching name is never
        // followed or removed.
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let stale = metadata.is_file()
            && metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > grace);
        if stale && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// `.ripr-atomic-<pid>-<nanos>-<seq>.tmp` with all three fields numeric.
fn is_stranded_temp_name(name: &str) -> bool {
    let Some(fields) = name
        .strip_prefix(".ripr-atomic-")
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = fields.split('-');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
    };
    numeric(parts.next())
        && numeric(parts.next())
        && numeric(parts.next())
        && parts.next().is_none()
}

fn write_with_sync(
    path: &Path,
    bytes: &[u8],
    label: &str,
    sync_before_publish: bool,
    error_path_policy: ErrorPathPolicy,
) -> Result<(), String> {
    replace_with(path, sync_before_publish, |file| file.write_all(bytes))
        .map_err(|failure| map_replace_failure(failure, label, error_path_policy))
}

/// Stream `fill` into a cache entry through the same atomic temporary-file
/// protocol as [`write_cache`], without retaining the complete payload as a
/// `Vec<u8>` in the caller. Cache writes still skip fsync; rename remains the
/// reader-visible publication.
pub(crate) fn write_cache_streamed(
    path: &Path,
    label: &str,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    if cache_mutation_suppressed(path) {
        return Ok(());
    }
    replace_with(path, false, fill)
        .map_err(|failure| map_replace_failure(failure, label, ErrorPathPolicy::Omit))?;
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        sweep_stale_temp_files_once(dir);
    }
    Ok(())
}

fn map_replace_failure(
    failure: ReplaceFailure,
    label: &str,
    error_path_policy: ErrorPathPolicy,
) -> String {
    // A refused special destination already explains itself; its error kind
    // is ripr's own, not the filesystem's.
    let next = match failure.stage {
        Stage::NoFileName | Stage::SpecialDestination => None,
        _ => write_destination_next_step(&failure.error),
    }
    .map(|step| format!("; {step}"))
    .unwrap_or_default();
    let message = replace_failure_text(failure, label, error_path_policy);
    format!("{message}{next}")
}

fn replace_failure_text(
    failure: ReplaceFailure,
    label: &str,
    error_path_policy: ErrorPathPolicy,
) -> String {
    let subject = error_path_policy.suffix(&failure.subject);
    // #15255: the OS reason in plain words, without the `(os error N)` suffix.
    let err = crate::bounded_input::read_failure_detail(&failure.error);
    match failure.stage {
        Stage::CreateDirectory => format!("failed to create {label} directory{subject}: {err}"),
        Stage::NoFileName => format!("atomic write path{subject} has no file name"),
        Stage::SpecialDestination => format!("refusing to replace {label}{subject}: {err}"),
        Stage::CreateTemp => format!("failed to create {label} temp file{subject}: {err}"),
        Stage::Fill => format!("failed to write {label} temp file{subject}: {err}"),
        Stage::Permissions => {
            format!("failed to preserve {label} permissions for{subject}: {err}")
        }
        Stage::Sync => format!("failed to fsync {label} temp file{subject}: {err}"),
        Stage::Finalize => format!("failed to finalize {label}{subject}: {err}"),
    }
}

/// The next step for a write refused because of where it goes, or `None`
/// when the OS reason names no destination problem. A full disk or an
/// unwritable location is fixed by freeing space or writing elsewhere, not
/// by rerunning unchanged (#17623).
pub(crate) fn write_destination_next_step(err: &std::io::Error) -> Option<&'static str> {
    // A Windows rename refused by another program's open handle reports
    // `PermissionDenied` but already carries the held-file hint, which is
    // the right step; "fix its permissions" would contradict it (#17912).
    if err.to_string().contains(replace_retry::HOLDER_HINT) {
        return None;
    }
    match err.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
            Some("the disk is full: free space there or write to another location, then rerun")
        }
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => Some(
            "that location is not writable: fix its permissions or write to another location, then rerun",
        ),
        _ => None,
    }
}

/// Stream `fill` into a same-directory temporary file, then atomically
/// replace `path` with it, so a reader sees the old file or the complete new
/// one and an interrupted or failed write leaves the old file in place. The
/// temporary file is created exclusively under a short name that does not
/// grow with the destination's name, and is removed on failure.
pub(crate) fn replace_streamed(
    path: &Path,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    replace_with(path, true, fill).map_err(|failure| failure.error)
}

/// Publish `bytes` at `path` only when nothing is there yet. The bytes are
/// written and fsynced in a same-directory temporary file first, so a failed
/// write never leaves a partial file at `path`, and the final hard link fails
/// with `AlreadyExists` rather than replace an entry that appeared meanwhile.
pub(crate) fn create_new(path: &Path, bytes: &[u8]) -> Result<(), CreateNewError> {
    publish_with(path, true, Publish::NoReplace, |file| file.write_all(bytes)).map_err(|failure| {
        match failure.stage {
            Stage::Finalize => CreateNewError::Link(failure.error),
            _ => CreateNewError::Staging(failure.error),
        }
    })
}

/// Why [`create_new`] published nothing.
#[derive(Debug)]
pub(crate) enum CreateNewError {
    /// Preparing the complete temporary file failed (for example a full
    /// disk); nothing was written at the destination.
    Staging(std::io::Error),
    /// The hard link into place failed: the destination exists
    /// (`AlreadyExists`) or the filesystem has no hard links.
    Link(std::io::Error),
}

#[derive(Clone, Copy)]
enum Stage {
    CreateDirectory,
    NoFileName,
    SpecialDestination,
    CreateTemp,
    Fill,
    Permissions,
    Sync,
    Finalize,
}

struct ReplaceFailure {
    stage: Stage,
    subject: std::path::PathBuf,
    error: std::io::Error,
}

fn replace_with(
    path: &Path,
    sync_before_publish: bool,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), ReplaceFailure> {
    publish_with(path, sync_before_publish, Publish::Replace, fill)
}

/// How a complete temporary file reaches its destination.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Publish {
    /// Rename over whatever entry is at the destination.
    Replace,
    /// Hard-link into place, failing with `AlreadyExists` if any entry
    /// (including a dangling symlink) appeared at the destination.
    NoReplace,
}

fn publish_with(
    path: &Path,
    sync_before_publish: bool,
    publish: Publish,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), ReplaceFailure> {
    let fail = |stage, subject: &Path, error| ReplaceFailure {
        stage,
        subject: subject.to_path_buf(),
        error,
    };
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|err| fail(Stage::CreateDirectory, dir, err))?;
    mark_self_ignoring_output_root(dir);
    if path.file_name().is_none() {
        let err = std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name");
        return Err(fail(Stage::NoFileName, path, err));
    }
    if publish == Publish::Replace && destination_is_special(path) {
        let err = std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the destination is a device, FIFO or socket, not a regular file; ripr publishes a \
             finished file by renaming it into place, which would replace that node instead of \
             writing to it. Pass a regular file path",
        );
        return Err(fail(Stage::SpecialDestination, path, err));
    }
    let tmp_path = dir.join(staging_file_name());
    publish_staged(path, &tmp_path, sync_before_publish, publish, fill)
}

/// Short, unique staging name `.ripr-atomic-<pid>-<nanos>-<seq>.tmp`; the
/// stale-file sweep recognizes exactly this shape.
fn staging_file_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(".ripr-atomic-{}-{nanos}-{sequence}.tmp", std::process::id())
}

/// Whether the entry at `path` is a device, FIFO or socket, either directly or
/// through a symlink. Renaming a staged file over such an entry replaces the
/// node itself: as root, `--out /dev/null` turned the null device into a
/// regular report file, and `--out /dev/stdout` did the same to that link.
/// Without the privilege the same request failed on the staging file with a
/// permission error that never named the cause.
///
/// A regular file, a directory (the rename reports it), a missing entry, and a
/// symlink to any of those keep their established behavior; in particular a
/// link to a regular file or a dangling link is still replaced, never
/// followed.
///
/// Non-claim: this is check-then-use, like [`ensure_path_within_root`]. A node
/// created between this check and the rename is not defended against.
fn destination_is_special(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        return std::fs::metadata(path).is_ok_and(|target| !target.is_file() && !target.is_dir());
    }
    !file_type.is_file() && !file_type.is_dir()
}

fn publish_staged(
    path: &Path,
    tmp_path: &Path,
    sync_before_publish: bool,
    publish: Publish,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), ReplaceFailure> {
    let fail = |stage, subject: &Path, error| ReplaceFailure {
        stage,
        subject: subject.to_path_buf(),
        error,
    };
    // Cleanup is ours only after exclusive creation succeeds. In particular,
    // a collision must leave another writer's staging file untouched.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp_path)
        .map_err(|err| fail(Stage::CreateTemp, tmp_path, err))?;
    let result = (move || {
        fill(&mut file).map_err(|err| fail(Stage::Fill, tmp_path, err))?;
        // Only an existing *file* has permissions to carry over. A directory
        // at the destination makes the rename below fail with the finalize
        // error; copying its attributes first would fail earlier on Windows,
        // where they include FILE_ATTRIBUTE_DIRECTORY (os error 87), and
        // misreport the cause as a permission problem.
        //
        // `symlink_metadata` does not follow a symlink at the destination:
        // the rename replaces the link itself, so the new file must not take
        // on the permissions of whatever the link pointed at.
        if publish == Publish::Replace
            && let Ok(metadata) = std::fs::symlink_metadata(path)
            && metadata.is_file()
        {
            file.set_permissions(metadata.permissions())
                .map_err(|err| fail(Stage::Permissions, path, err))?;
        }
        if sync_before_publish {
            file.sync_all()
                .map_err(|err| fail(Stage::Sync, tmp_path, err))?;
        }
        drop(file);
        pause_in_publish_window_for_test(path);
        match publish {
            Publish::Replace => {
                // A synced publish is a file the user asked for, so it rides
                // out a brief hold by another program (#17912). An unsynced
                // one is a best-effort cache entry: it fails at once, so a
                // long hold cannot cost a wait per cache file.
                let renamed = if sync_before_publish {
                    replace_retry::rename_replacing(tmp_path, path)
                } else {
                    std::fs::rename(tmp_path, path)
                };
                renamed.map_err(|err| fail(Stage::Finalize, path, plain_finalize_error(path, err)))
            }
            Publish::NoReplace => {
                std::fs::hard_link(tmp_path, path)
                    .map_err(|err| fail(Stage::Finalize, path, err))?;
                let _ = std::fs::remove_file(tmp_path);
                Ok(())
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp_path);
    }
    result
}

/// Environment variable naming a marker file for the interrupted-run chaos
/// tests (#17994). Honored only in builds with debug assertions.
#[cfg(debug_assertions)]
const TEST_PAUSE_AFTER_TEMP_ENV: &str = "RIPR_TEST_ATOMIC_PAUSE_AFTER_TEMP";

/// Optional directory narrowing the pause to publishes whose destination lies
/// under it (#17995). A cold classified walk publishes several cache layers in
/// sequence; without the filter the first publish always takes the pause, so a
/// later layer's window cannot be reached.
#[cfg(debug_assertions)]
const TEST_PAUSE_ONLY_UNDER_ENV: &str = "RIPR_TEST_ATOMIC_PAUSE_ONLY_UNDER";

/// How long a paused publish waits before carrying on, so a leaked paused
/// process cannot hang forever.
#[cfg(debug_assertions)]
const TEST_PAUSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Test-only window opener: after the temporary file is complete and before it
/// is published, create the marker file named by
/// `RIPR_TEST_ATOMIC_PAUSE_AFTER_TEMP` and wait so a test can terminate the
/// process inside the publish window. Compiled out of release builds; with the
/// variable unset it does nothing. When `RIPR_TEST_ATOMIC_PAUSE_ONLY_UNDER`
/// names a directory, only a publish to a destination under it pauses.
#[cfg(debug_assertions)]
fn pause_in_publish_window_for_test(destination: &Path) {
    let Some(marker) = std::env::var_os(TEST_PAUSE_AFTER_TEMP_ENV) else {
        return;
    };
    if let Some(only_under) = std::env::var_os(TEST_PAUSE_ONLY_UNDER_ENV)
        && !destination.starts_with(Path::new(&only_under))
    {
        return;
    }
    if std::fs::write(&marker, b"paused").is_err() {
        return;
    }
    std::thread::sleep(TEST_PAUSE_LIMIT);
}

#[cfg(not(debug_assertions))]
fn pause_in_publish_window_for_test(_destination: &Path) {}

/// A rename over a directory fails with a host errno that differs by
/// platform (`Is a directory (os error 21)` on Unix, access denied on
/// Windows) and does not say what to pass instead, so name the cause and the
/// fix. A Windows refusal that still looks like another program holding the
/// file gains that hint (#17912). Any other rename failure keeps its OS detail.
fn plain_finalize_error(path: &Path, err: std::io::Error) -> std::io::Error {
    if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        std::io::Error::new(
            std::io::ErrorKind::IsADirectory,
            "the destination is a directory, not a file; pass a file path, such as one inside \
             that directory",
        )
    } else {
        replace_retry::with_holder_hint(path, err)
    }
}

#[cfg(test)]
mod tests;
