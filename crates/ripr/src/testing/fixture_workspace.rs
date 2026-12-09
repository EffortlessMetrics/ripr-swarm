//! Hermetic fixture workspace for the gate evaluation matrix.
//!
//! The gate tests resolve corpus inputs (`fixtures/...`) against an
//! explicit root. Rooting those evaluations at the live repository couples
//! outputs to ambient generated state: the default-path causal loads read
//! `<root>/target/ripr/pr/canonical-delta.json`, so a producer artifact
//! left in the live tree silently changes decisions and receipt fields
//! (#3742 class (b)). This helper materializes a private copy containing
//! exactly the current-worktree corpus trees the matrix reads, preserving layout
//! so relative input strings stay byte-identical. Expected-content reads
//! and documented re-bless writes intentionally stay repo-rooted (see
//! `assert_repo_fixture`); only evaluation roots move here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// Current-worktree corpus trees the gate matrix reads, relative to the workspace
/// root. Keep this list closed: every `fixtures/...` input the matrix
/// resolves must be covered, and nothing else is copied.
const GATE_CORPUS_TREES: &[&str] = &[
    "fixtures/boundary_gap/expected",
    "fixtures/gate_baseline_fallback_disclosure",
];

/// Share a read-only copy while callers own it, without extending its lifetime
/// to process exit. Nextest runs tests in separate processes; a static owning
/// path would leave a corpus copy behind for every such process.
static HERMETIC_ROOT: Mutex<Weak<HermeticGateFixture>> = Mutex::new(Weak::new());
static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

/// Keep this owner alive until every evaluation using its path has finished.
/// Planting tests must still use their own writable roots.
#[derive(Debug)]
pub(crate) struct HermeticGateFixture {
    path: PathBuf,
}

impl HermeticGateFixture {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for HermeticGateFixture {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => eprintln!(
                "remove owned gate corpus {} failed: {err}",
                self.path.display()
            ),
        }
    }
}

/// Returns an owning handle to the hermetic gate corpus. Only the two selected
/// trees are copied, including local edits within them; workspace `target/`
/// state cannot leak into evaluations. The last handle removes the copy.
pub(crate) fn hermetic_gate_fixture_root() -> Result<Arc<HermeticGateFixture>, String> {
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "hermetic fixture root needs a workspace root".to_string())?;
    shared_root(&HERMETIC_ROOT, &workspace_root)
}

fn shared_root(
    cache: &Mutex<Weak<HermeticGateFixture>>,
    workspace_root: &Path,
) -> Result<Arc<HermeticGateFixture>, String> {
    let mut cached = cache
        .lock()
        .map_err(|err| format!("lock gate corpus cache failed: {err}"))?;
    if let Some(root) = cached.upgrade() {
        return Ok(root);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system time before unix epoch: {err}"))?
        .as_nanos();
    let parent = std::env::temp_dir();
    std::fs::create_dir_all(&parent).map_err(|err| {
        format!(
            "create gate corpus parent {} failed: {err}",
            parent.display()
        )
    })?;
    let root = parent.join(format!(
        "ripr-gate-corpus-{}-{stamp}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    ));
    let root = Arc::new(materialize_hermetic_root_at(workspace_root, root)?);
    *cached = Arc::downgrade(&root);
    Ok(root)
}

fn materialize_hermetic_root_at(
    workspace_root: &Path,
    path: PathBuf,
) -> Result<HermeticGateFixture, String> {
    // Cleanup authority begins only after exclusive creation. Install it before
    // copying so partial materialization is removed on every error/unwind path.
    std::fs::create_dir(&path)
        .map_err(|err| format!("claim gate corpus {} failed: {err}", path.display()))?;
    let root = HermeticGateFixture { path };
    for tree in GATE_CORPUS_TREES {
        copy_tree(&workspace_root.join(tree), &root.path.join(tree))?;
    }
    Ok(root)
}

fn copy_tree(source: &Path, dest: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(source)
        .map_err(|err| format!("read {} failed: {err}", source.display()))?;
    std::fs::create_dir_all(dest)
        .map_err(|err| format!("create {} failed: {err}", dest.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("read entry failed: {err}"))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)
                .map_err(|err| format!("copy {} failed: {err}", from.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
