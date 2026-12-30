//! PATH resolution and checkout containment for programs ripr spawns by
//! bare name (#5349, #17514).
//!
//! A bare program name handed to the process spawner is looked up on `PATH` in the
//! child after `current_dir` applies, so a relative or empty `PATH` entry
//! (`.`, or the trailing `:` of a careless `PATH=$PATH:$X`) resolves inside
//! the analyzed checkout. A repository can commit an executable with the
//! expected name there. These helpers resolve the name from ripr's own
//! process instead, skip cwd-alias entries, judge the resolved file's real
//! location against the analyzed root, and hand back the judged absolute path
//! so the file that was judged is the file that runs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub(crate) fn program_name_is_explicit_path(name: &str) -> bool {
    !name.is_empty() && (name.contains('/') || name.contains('\\'))
}

/// True when `name` is a file on PATH. Does not search the process cwd.
pub(crate) fn path_command(name: &str) -> Option<PathBuf> {
    let pathext = std::env::var("PATHEXT").ok();
    path_command_in(
        name,
        std::env::var_os("PATH").unwrap_or_default(),
        pathext.as_deref(),
        cfg!(windows),
        &path_command_exists,
    )
}

pub(crate) fn path_command_exists(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Keep a bare program name from resolving inside the checkout (#17514).
///
/// A child started with `current_dir` in the analyzed checkout resolves a
/// relative or empty `PATH` entry against that checkout, so a committed `git`
/// or `cargo` would run. When ripr's `PATH` has such an entry, the child gets
/// the absolute entries only, which also covers the programs it starts itself.
/// An ordinary all-absolute `PATH` is inherited unchanged, and so is an unset
/// one, which selects the system default. A `PATH` that is set but empty means
/// the working directory, so it counts as a relative entry. Absolute entries
/// that lie inside the checkout stay: the user named that directory.
pub(crate) fn drop_relative_path_entries(command: &mut std::process::Command) {
    if let Some(absolute) = std::env::var_os("PATH").and_then(|path| absolute_path_entries(&path)) {
        command.env("PATH", absolute);
    }
}

/// `path` without its relative and empty entries, or `None` when every entry
/// is absolute already.
pub(crate) fn absolute_path_entries(path: &OsStr) -> Option<std::ffi::OsString> {
    if std::env::split_paths(path).all(|entry| entry.is_absolute()) {
        return None;
    }
    let kept: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|entry| entry.is_absolute())
        .collect();
    if kept.is_empty() {
        // An empty `PATH` means the working directory to `execvp`, so name a
        // directory that holds no program instead.
        return Some(std::ffi::OsString::from("/"));
    }
    // Entries split from one `PATH` always join; keep the inherited value if
    // that ever fails on a platform with quoting rules of its own.
    std::env::join_paths(kept).ok()
}

/// PATH-only lookup. Empty and `.` PATH entries are cwd aliases (`where` and
/// Windows empty PATH components); they are skipped so a checkout `prove.cmd`
/// cannot read as "available on PATH". Pure over its inputs so the Windows
/// cwd-first branch is testable on any host (#5103).
pub(crate) fn path_command_in(
    name: &str,
    path: impl AsRef<OsStr>,
    pathext: Option<&str>,
    windows: bool,
    is_present: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if name.is_empty() || program_name_is_explicit_path(name) {
        return None;
    }
    std::env::split_paths(path.as_ref()).find_map(|dir| {
        if is_cwd_path_entry(&dir) {
            return None;
        }
        path_command_candidates(&dir, name, pathext, windows)
            .into_iter()
            .find(|candidate| is_present(candidate))
    })
}

pub(crate) fn is_cwd_path_entry(dir: &Path) -> bool {
    // Empty and `.` are cwd aliases (`where` / Windows empty PATH components).
    // `./` equals `.` via Path components on every host. `.\\` equals `.` on
    // Windows, but Unix Path treats `.\\` as a Normal filename, so keep the
    // token for host-independent Windows PATH strings (#5103).
    dir.as_os_str().is_empty() || dir == Path::new(".") || dir == Path::new(".\\")
}

pub(crate) fn path_command_candidates(
    dir: &Path,
    name: &str,
    pathext: Option<&str>,
    windows: bool,
) -> Vec<PathBuf> {
    if !windows {
        return vec![dir.join(name)];
    }
    // PATHEXT suffixes first, then the extensionless name as a fallback. An
    // extensionless `perllsp` must not hide `perllsp.bat` from exporter spawn.
    let mut candidates = Vec::new();
    let exts = pathext.unwrap_or(".COM;.EXE;.BAT;.CMD");
    for ext in exts.split(';') {
        let ext = ext.trim();
        if ext.is_empty() || ext == "." {
            continue;
        }
        let ext = if ext.starts_with('.') {
            ext.to_ascii_lowercase()
        } else {
            format!(".{}", ext.to_ascii_lowercase())
        };
        // `CreateProcessW` (what process spawning uses) launches only these
        // suffixes directly; interpreter-only entries such as `.PS1`, `.VBS`
        // or `.JS` would be chosen first and then fail to start (#5351).
        if !matches!(ext.as_str(), ".com" | ".exe" | ".bat" | ".cmd") {
            continue;
        }
        let candidate = dir.join(format!("{name}{ext}"));
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    let bare = dir.join(name);
    if !candidates.contains(&bare) {
        candidates.push(bare);
    }
    candidates
}

/// Lexically normalize an absolute path: drop `.` and resolve `..`
/// against preceding normal components without touching the filesystem.
pub(crate) fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                out.push(component.as_os_str());
            }
        }
    }
    out
}

/// The path doctor judges and, when approved, executes for `candidate`
/// (#5349, findings 2/5/6). A successful `canonicalize` is used verbatim,
/// so the judged path and the executed path are the same object and a
/// later symlink swap of the PATH spelling cannot redirect execution.
/// When `canonicalize(candidate)` fails, the longest existing ancestor
/// is canonicalized and the remaining suffix is appended lexically:
/// this resolves an intermediate symlink (for example `outside/link ->
/// <root>/bin` with a missing final component) to its real location
/// instead of trusting the textual spelling. When no ancestor
/// canonicalizes, the lexical absolute form is returned.
pub(crate) fn judged_exporter_path(candidate: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(candidate) {
        return canonical;
    }
    let absolute = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(candidate))
            .unwrap_or_else(|_| candidate.to_path_buf())
    };
    for ancestor in absolute.ancestors() {
        if let Ok(canonical_ancestor) = std::fs::canonicalize(ancestor) {
            let suffix = absolute.strip_prefix(ancestor).unwrap_or(Path::new(""));
            let mut resolved = canonical_ancestor;
            for component in suffix.components() {
                match component {
                    std::path::Component::Normal(part) => resolved.push(part),
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        resolved.pop();
                    }
                    std::path::Component::RootDir | std::path::Component::Prefix(_) => {}
                }
            }
            return resolved;
        }
    }
    lexical_normalize(&absolute)
}

/// Whether `candidate` lies under `root` (#5349). Both sides are judged
/// through [`judged_exporter_path`], so a symlink or relative PATH entry
/// pointing into the checkout counts. Fail-closed (finding 5): when
/// `candidate` cannot be canonicalized, it is still judged by its
/// ancestor-resolved / lexical location, so a candidate whose resolved
/// location is inside the root is refused instead of executed. Only a
/// candidate whose ancestor-resolved location is provably outside the
/// (similarly resolved) root is allowed; resolvable outside-root
/// exporters therefore keep working exactly as before.
pub(crate) fn path_lies_under_root(candidate: &Path, root: &Path) -> bool {
    let resolved_candidate = judged_exporter_path(candidate);
    let resolved_root = judged_exporter_path(root);
    resolved_candidate.starts_with(&resolved_root)
}

/// Why [`resolve_program_outside_root`] declined to name a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProgramResolution {
    /// No executable with that name on `PATH` (cwd-alias entries skipped).
    NotFound,
    /// The PATH hit resolves inside the analyzed checkout and the user did
    /// not opt in. Carries the judged (real) location.
    InsideRoot(PathBuf),
}

/// Resolve a bare program `name` on `PATH` for a spawn whose working
/// directory is the analyzed `root`. Returns the judged absolute path to
/// execute. A hit whose real location lies under `root` is refused unless
/// `opt_in` is set, so a committed executable reached through a relative,
/// empty or symlinked `PATH` entry never runs implicitly.
pub(crate) fn resolve_program_outside_root(
    name: &str,
    root: &Path,
    opt_in: bool,
) -> Result<PathBuf, ProgramResolution> {
    let pathext = std::env::var("PATHEXT").ok();
    resolve_program_outside_root_in(
        name,
        std::env::var_os("PATH").unwrap_or_default(),
        pathext.as_deref(),
        root,
        opt_in,
    )
}

/// [`resolve_program_outside_root`] over an explicit `PATH` value, so tests
/// need not mutate the process environment.
pub(crate) fn resolve_program_outside_root_in(
    name: &str,
    path: impl AsRef<OsStr>,
    pathext: Option<&str>,
    root: &Path,
    opt_in: bool,
) -> Result<PathBuf, ProgramResolution> {
    let found = path_command_in(name, path, pathext, cfg!(windows), &path_command_exists)
        .ok_or(ProgramResolution::NotFound)?;
    let judged = judged_exporter_path(&found);
    if !opt_in && path_lies_under_root(&judged, root) {
        return Err(ProgramResolution::InsideRoot(judged));
    }
    Ok(judged)
}

#[cfg(test)]
mod tests;
