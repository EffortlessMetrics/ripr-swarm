//! Optional run-scoped filesystem boundary for the native diff output set.
//! Single-format analysis retains its existing filesystem behavior.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static GUARDS: Mutex<Vec<Weak<State>>> = Mutex::new(Vec::new());

struct State {
    root: PathBuf,
    requested_root: PathBuf,
    escaped: AtomicBool,
}

/// One run's filesystem boundary: module reads observed while it is alive
/// are checked against its root.
pub struct Boundary(Arc<State>);

impl Boundary {
    /// Starts observing module reads against `root`.
    pub fn new(root: &Path) -> Result<Self, String> {
        let state = Arc::new(State {
            root: root.canonicalize().map_err(|e| e.to_string())?,
            requested_root: std::path::absolute(root).map_err(|e| e.to_string())?,
            escaped: AtomicBool::new(false),
        });
        let mut guards = GUARDS
            .lock()
            .map_err(|_poisoned| "output-set boundary lock failed; report this as a ripr bug with the command that triggered it")?;
        guards.retain(|guard| guard.strong_count() > 0);
        guards.push(Arc::downgrade(&state));
        ACTIVE.fetch_add(1, Ordering::SeqCst);
        Ok(Self(state))
    }

    /// Fails when an observed module read left the root or entered an
    /// excluded directory.
    pub fn verify(&self) -> Result<(), String> {
        if self.0.escaped.load(Ordering::SeqCst) {
            Err("--output-dir cannot bind module reads outside the root or under Git metadata/Cargo target directories; use standalone formats for this input".into())
        } else {
            Ok(())
        }
    }
}

impl Drop for Boundary {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Called by the existing module-read owner, including Rayon workers and
/// absent-file probes. No parallel syntax scan or semantic decision is added.
pub fn observe_module_read(root: &Path, file: &Path, outside: bool) {
    if ACTIVE.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut guards = match GUARDS.lock() {
        Ok(guards) => guards,
        Err(poisoned) => {
            for state in poisoned.into_inner().iter().filter_map(Weak::upgrade) {
                state.escaped.store(true, Ordering::SeqCst);
            }
            return;
        }
    };
    guards.retain(|guard| guard.strong_count() > 0);
    let requested_root = std::path::absolute(root);
    let canonical_root = root.canonicalize();
    let requested_file = std::path::absolute(file);
    let observed_file = resolved_probe_path(file);
    for state in guards.iter().filter_map(Weak::upgrade) {
        let matches = requested_root
            .as_ref()
            .is_ok_and(|path| path == &state.requested_root || path == &state.root)
            || canonical_root
                .as_ref()
                .is_ok_and(|path| path == &state.root);
        // An unavailable current directory prevents attributing a relative
        // observation. Refuse active runs, without retaining process-wide state.
        if !matches && requested_root.is_ok() {
            continue;
        }
        let escaped = outside
            || canonical_root
                .as_ref()
                .map_or(true, |path| path != &state.root)
            // Canonical identity must not erase an excluded alias binding.
            // Match the selected-root spelling first, then its captured aliases;
            // components above that selected root do not define exclusions.
            || requested_file.as_ref().map_or(true, |file| {
                [
                    requested_root.as_ref().ok(),
                    Some(&state.requested_root),
                    Some(&state.root),
                ]
                .into_iter()
                .flatten()
                .find(|root| file.starts_with(root))
                .is_none_or(|root| excluded_probe_path(root, file))
            })
            || observed_file
                .as_ref()
                .map_or(true, |file| excluded_probe_path(&state.root, file));
        if escaped {
            state.escaped.store(true, Ordering::SeqCst);
        }
    }
}

/// Check both the traversed spelling and resolved identity at the same owner.
fn excluded_probe_path(root: &Path, file: &Path) -> bool {
    let Ok(relative) = file.strip_prefix(root) else {
        return true;
    };
    let mut parent = root.to_path_buf();
    relative.components().any(|component| {
        let skipped = matches!(component, std::path::Component::ParentDir)
            || component_is_named(component.as_os_str(), ".git", cfg!(windows))
            || (component_is_named(component.as_os_str(), "target", cfg!(windows))
                && parent.join("Cargo.toml").is_file());
        parent.push(component);
        skipped
    })
}

/// Resolve aliases in the existing prefix while retaining absent module probes.
/// Other resolution failures remain failures; no unreadable prefix is admitted.
fn resolved_probe_path(file: &Path) -> std::io::Result<PathBuf> {
    let mut prefix = std::path::absolute(file)?;
    let mut absent = Vec::new();
    loop {
        match prefix.canonicalize() {
            Ok(mut resolved) => {
                for component in absent.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = prefix.file_name() else {
                    return Err(error);
                };
                absent.push(name.to_os_string());
                if !prefix.pop() {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

fn component_is_named(component: &std::ffi::OsStr, name: &str, windows: bool) -> bool {
    component.to_str().is_some_and(|value| {
        if windows {
            value.eq_ignore_ascii_case(name)
        } else {
            value == name
        }
    })
}

#[cfg(test)]
mod tests;
