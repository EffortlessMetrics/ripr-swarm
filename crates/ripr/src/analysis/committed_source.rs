//! Committed-content source reads for committed-history diffs.
//!
//! A committed-history diff (`git diff <base>...HEAD`, the default and
//! `--base` path) names line numbers in the files as they exist at `HEAD`.
//! The language adapters read source bytes from the working tree, so a
//! tracked file with uncommitted edits would pair committed diff lines with
//! uncommitted bytes and bind probes to the wrong owners and expressions.
//!
//! This module is the one shared source-read seam that closes that gap. The
//! diff pipeline probes the working tree once for paths that differ from
//! `HEAD` (tracked edits, plus untracked files an adapter would read) and,
//! for each of them, loads the `HEAD` blob. While the
//! overlay is installed (see [`with_overlay`]), every adapter read routed
//! through [`lookup`] sees committed bytes for those paths and treats paths
//! that do not exist at `HEAD` (a staged or untracked new file) as absent,
//! so source and test evidence alike reflect `HEAD`.
//! Clean paths still read the working tree, which equals `HEAD` for them.
//! A dirty path no adapter routes is remembered by name and its `HEAD` blob is
//! loaded on the first read, so an `include!`d `table.in` follows the same rule
//! without every edited document being loaded.
//!
//! The overlay is scoped to the calling thread, mirroring
//! [`super::cancellation`]: reads on other threads (for example rayon
//! workers) do not see it. Work dispatched to another thread captures the
//! overlay with [`current_overlay`] and reinstalls it there with
//! [`with_overlay`].

use crate::core_error::CoreError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Upper bound on the bytes kept from one probe or blob invocation. A larger
/// output fails closed with a named limit instead of an unbounded allocation.
const MAX_GIT_OUTPUT_BYTES: usize = 256 * 1024 * 1024;

/// Paths per `git ls-tree` invocation, keeping argument lists bounded.
const LS_TREE_CHUNK: usize = 256;

/// Paths per `ls-files` call in [`untracked_among`], small enough for the
/// Windows command-line limit.
const OPEN_PATHS_CHUNK: usize = 64;

/// Committed content for the tracked paths that differ from `HEAD`.
#[derive(Debug, Default)]
pub(crate) struct CommittedSourceOverlay {
    root: PathBuf,
    /// `root` canonicalized, so a caller holding the canonical workspace root
    /// (the workspace authority) resolves the same entries.
    canonical_root: Option<PathBuf>,
    /// `root` made absolute, without `.` and `name/..` components. Readers
    /// spell one root as given, normalized or as `.`, and all of them name
    /// this directory.
    absolute_root: PathBuf,
    /// Root-relative, `/`-separated path → `HEAD` bytes, or `None` when the
    /// path is not a regular file at `HEAD` (absent, symlink, or gitlink).
    entries: BTreeMap<String, Option<Vec<u8>>>,
    unsupported_head: BTreeSet<String>,
    /// Dirty paths no adapter routes (`tests/table.in`, `README.md`): tracked
    /// edits and untracked files. Any of them may be the target of an
    /// `include!` or `#[path]`, which is known only after indexing, so the
    /// probe keeps the names and `HEAD` is read when a reader asks (#21828).
    /// They stay out of [`Self::dirty_paths`] and every disclosure.
    unrouted: BTreeMap<String, OnceLock<UnroutedHead>>,
    /// Bound on each `HEAD` read made for `unrouted`.
    deadline: Option<Duration>,
    /// Git-ignored paths an adapter routes, and git-ignored directories.
    /// Neither exists at `HEAD`, but discovery walks the disk without
    /// `.gitignore`, so both read as absent unless tracked.
    ignored: IgnoredPaths,
    /// Untracked routed paths (#5258), kept beside the dirty set so the
    /// output layer can tell the `--worktree`-visible edits from the files
    /// no flag covers.
    untracked: BTreeSet<String>,
    /// Files the TypeScript committed-snapshot reading depends on (`.snap`
    /// files, `package.json`, runner configs; RIPR-SPEC-0258) that
    /// differ from `HEAD`: edited, deleted, untracked or ignored. The reading
    /// refuses for them instead of crediting a working-tree entry `HEAD` does
    /// not hold.
    snapshot_inputs: BTreeSet<String>,
    #[cfg(any(test, feature = "lang-typescript"))]
    /// A runner config in an ancestor shared by all tests under this root
    /// differs from HEAD. Its name is outside the overlay's source namespace.
    parent_snapshot_config_changed: bool,
    #[cfg(feature = "lang-typescript")]
    /// The enclosing superproject's revision or runner configs could not be
    /// verified. Only the snapshot runner-config walk reads this, so ordinary
    /// submodule development does not disturb other manifest readers.
    superproject_unverified: bool,
    /// Root-relative paths of every regular file at `HEAD`, listed once on
    /// first use (#20414). `None` inside the cell means the listing failed;
    /// lookups then ask git about one path at a time.
    head_regular_files: OnceLock<Option<HashSet<String>>>,
    /// The committed Cargo inputs laid out for `cargo metadata` (#21936), made
    /// on first use. `None` inside the cell means they could not be.
    head_cargo_root: OnceLock<Option<Arc<HeadCargoRoot>>>,
}

/// What `HEAD` holds at one unrouted dirty path.
#[derive(Debug)]
enum UnroutedHead {
    Blob(Vec<u8>),
    Absent,
    /// A symlink, gitlink or directory.
    Unsupported,
    /// Git could not answer; the message says why.
    Unread(String),
}

#[derive(Debug, Default)]
struct IgnoredPaths {
    files: BTreeSet<String>,
    directories: Vec<String>,
    /// Untracked repositories and linked worktrees inside this one. Git
    /// reports each as a single `dir/` record and names nothing in it.
    nested_repositories: Vec<String>,
    /// Untracked or ignored symbolic links under any name. A link can bring a
    /// source in under a name no adapter routes.
    links: BTreeSet<String>,
    /// Tracked files inside an ignored directory (force-added); these keep
    /// their working-tree reads. Git reports a directory as one ignored
    /// record only when it holds no tracked file, so this set is normally
    /// empty; it guards that assumption rather than a case seen in practice.
    tracked_within: BTreeSet<String>,
}

impl IgnoredPaths {
    fn contains(&self, key: &str) -> bool {
        let inside = |directory: &String| is_below(key, directory);
        self.files.contains(key)
            || self.links.contains(key)
            || self.nested_repositories.iter().any(inside)
            || (!self.tracked_within.contains(key) && self.directories.iter().any(inside))
    }
}

/// What a source read at one path should observe.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CommittedSourceRead {
    /// No overlay entry applies: read the working tree.
    Worktree,
    /// The path is dirty: these are its committed bytes.
    Committed(Vec<u8>),
    /// The path is dirty and has no regular-file content at `HEAD`.
    AbsentAtHead,
}

impl CommittedSourceOverlay {
    /// Dirty tracked paths, root-relative and `/`-separated, in order.
    pub(crate) fn dirty_paths(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The dirty paths a Rust reading can depend on: Rust sources and the
    /// files that configure Cargo.
    pub(crate) fn dirty_rust_inputs(&self) -> impl Iterator<Item = &str> {
        self.dirty_paths()
            .filter(|path| path.ends_with(".rs") || cargo_authority_input(path.as_bytes()))
    }

    /// Dirty routed paths that are untracked (neither committed nor staged,
    /// `git status --porcelain` `??` records), root-relative and
    /// `/`-separated, in order. #5258: these are exactly the paths neither
    /// the committed diff nor `--worktree` can analyze, so the
    /// uncommitted-edits note must name them instead of offering
    /// `--worktree` as their remedy.
    pub(crate) fn untracked_source_paths(&self) -> Vec<String> {
        self.untracked.iter().cloned().collect()
    }

    /// Gitignored files a language adapter routes, root-relative and
    /// `/`-separated, in order (#7467): the ignored-file records plus routed
    /// files found under ignored directories. Git reports an ignored
    /// directory as one `dir/` record, so the files inside (for example
    /// `target/bgen.rs` under an ignored `target/`) need the disk walk in
    /// [`expand_ignored_directories`] to be disclosed. Tracked force-added
    /// files inside ignored directories keep their working-tree reads and
    /// stay out of the set. Neither diff source analyzes these paths, so the
    /// output layer names them instead of letting a result read as covering
    /// them; the exclusion itself is unchanged.
    pub(crate) fn ignored_source_paths(&self) -> Vec<String> {
        let mut out: BTreeSet<String> = self
            .ignored
            .files
            .iter()
            .filter(|path| super::language::route(Path::new(path)).is_some())
            .filter(|path| !is_cargo_build_output(&self.root, path))
            .filter(|path| !is_vendored_dependency_path(path))
            .cloned()
            .collect();
        let directories: Vec<String> = self
            .ignored
            .directories
            .iter()
            .filter(|path| !is_cargo_build_output(&self.root, path))
            .filter(|path| !is_vendored_dependency_path(path))
            .cloned()
            .collect();
        out.extend(expand_ignored_directories(
            &self.root,
            &directories,
            &self.ignored.tracked_within,
        ));
        out.into_iter()
            .filter(|path| !declares_generated_output(&self.root, path))
            .filter(|path| !undeclared_rust_module::is_undeclared_rust_module(&self.root, path))
            .collect()
    }

    /// Dirty paths a language adapter routes (source and test files alike),
    /// in order. Only these make a `--worktree` run read different bytes, so
    /// an edited README or workflow file does not raise the
    /// uncommitted-edits note.
    pub(crate) fn dirty_source_paths(&self) -> Vec<String> {
        self.dirty_paths()
            .filter(|path| super::language::route(Path::new(path)).is_some())
            .map(str::to_string)
            .collect()
    }

    /// Test-only constructor for adapter read-seam tests that need an
    /// overlay without a git fixture.
    #[cfg(test)]
    pub(crate) fn from_entries(
        root: &Path,
        entries: impl IntoIterator<Item = (&'static str, Option<&'static [u8]>)>,
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            canonical_root: root.canonicalize().ok(),
            absolute_root: absolute_lexical(root),
            ignored: IgnoredPaths::default(),
            untracked: BTreeSet::new(),
            snapshot_inputs: BTreeSet::new(),
            parent_snapshot_config_changed: false,
            // The fixture may sit inside a repository that does not track it.
            head_regular_files: OnceLock::from(None),
            head_cargo_root: OnceLock::new(),
            #[cfg(feature = "lang-typescript")]
            superproject_unverified: false,
            unsupported_head: BTreeSet::new(),
            unrouted: BTreeMap::new(),
            deadline: None,
            entries: entries
                .into_iter()
                .map(|(path, bytes)| (path.to_string(), bytes.map(<[u8]>::to_vec)))
                .collect(),
        }
    }

    /// Test-only: mark `paths` as snapshot inputs that differ from `HEAD`.
    #[cfg(test)]
    pub(crate) fn with_snapshot_inputs(mut self, paths: &[&str]) -> Self {
        self.snapshot_inputs = paths.iter().map(|path| path.to_string()).collect();
        self
    }

    /// Whether the unchanged path `key` is a regular file at `HEAD`, or
    /// `None` when git cannot answer. Name-only layout walks ask this
    /// for many paths, many times each, so the whole listing is read by one
    /// git call and kept for the overlay's lifetime rather than one call per
    /// question (#20414).
    fn regular_file_at_head(&self, key: &str) -> Option<bool> {
        match self
            .head_regular_files
            .get_or_init(|| regular_files_at_head(&self.root))
        {
            Some(files) => Some(files.contains(key)),
            // The whole listing can fail where one path still answers (a
            // damaged subtree elsewhere, an output over the cap), so a failed
            // listing asks about this path alone, as before the listing.
            None => regular_file_at_head_by_path(&self.root, key),
        }
    }

    /// What `HEAD` holds at the unrouted dirty path `key`, read once; `None`
    /// when `key` is not such a path.
    fn unrouted_head(&self, key: &str) -> Option<&UnroutedHead> {
        self.unrouted
            .get(key)
            .map(|head| head.get_or_init(|| read_unrouted_head(&self.root, key, self.deadline)))
    }

    /// Whether the overlay holds anything besides the names of unrouted dirty
    /// paths.
    #[cfg(any(test, feature = "lang-python"))]
    fn differs_in_analyzed_inputs(&self) -> bool {
        #[cfg(any(test, feature = "lang-typescript"))]
        let parent_config = self.parent_snapshot_config_changed;
        #[cfg(not(any(test, feature = "lang-typescript")))]
        let parent_config = false;
        parent_config
            || !self.entries.is_empty()
            || !self.ignored.files.is_empty()
            || !self.ignored.directories.is_empty()
            || !self.ignored.nested_repositories.is_empty()
            || !self.snapshot_inputs.is_empty()
    }

    /// Whether `HEAD` holds a file below the directory `key`; true when git
    /// cannot answer.
    fn holds_files_in(&self, key: &str) -> bool {
        self.head_regular_files
            .get_or_init(|| regular_files_at_head(&self.root))
            .as_ref()
            .is_none_or(|files| files.iter().any(|file| is_below(file, key)))
    }

    /// The canonical root as Cargo spells it. On Windows `canonicalize` puts
    /// the verbatim prefix `\\?\` before the drive and `cargo metadata` does
    /// not; a root given by a short name (`REPO~1`) or through a junction
    /// matches neither by itself.
    fn plain_canonical_root(&self) -> Option<PathBuf> {
        let root = self.canonical_root.as_deref()?;
        Some(crate::analysis::plain_drive_verbatim_path(
            root,
            cfg!(windows),
        ))
    }

    fn serves(&self, root: &Path) -> bool {
        if root == self.root || self.canonical_root.as_deref() == Some(root) {
            return true;
        }
        let absolute = absolute_lexical(root);
        absolute == self.absolute_root || self.plain_canonical_root() == Some(absolute)
    }

    /// Root-relative key of `path`, a path joined onto any spelling of the
    /// root; `None` when it lies outside.
    fn joined_key(&self, path: &Path) -> Option<String> {
        std::iter::once(self.root.as_path())
            .chain(self.canonical_root.as_deref())
            .find_map(|root| normalized_key(path.strip_prefix(root).ok()?))
            .or_else(|| {
                let absolute = absolute_lexical(path);
                std::iter::once(self.absolute_root.clone())
                    .chain(self.plain_canonical_root())
                    .find_map(|root| normalized_key(absolute.strip_prefix(root).ok()?))
            })
    }

    /// Whether the disk holds a link at a directory on the way to `prefix`.
    fn reached_by_link(&self, prefix: &str) -> bool {
        prefix
            .match_indices('/')
            .any(|(end, _)| self.root.join(&prefix[..end]).is_symlink())
    }

    #[cfg(any(test, feature = "lang-typescript"))]
    fn snapshot_inputs_differ_in(&self, root: &Path, directory: &Path) -> bool {
        if !self.serves(root) {
            return false;
        }
        // The root itself has no key; any other path that cannot be keyed
        // (absolute, or escaping the root) is not one this overlay vouches
        // for.
        let directory = if directory.components().next().is_none() {
            if self.parent_snapshot_config_changed {
                return true;
            }
            String::new()
        } else {
            let Some(directory) = normalized_key(directory) else {
                return true;
            };
            directory
        };
        // A file directly in `directory` names it as its parent; a key one
        // level below it falls inside any ignored directory that holds it.
        let child = if directory.is_empty() {
            "_".to_string()
        } else {
            format!("{directory}/_")
        };
        self.snapshot_inputs.iter().any(|path| {
            let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
            parent == directory
        }) || self.ignored.contains(&child)
    }

    fn lookup(&self, root: &Path, relative: &Path) -> CommittedSourceRead {
        if !self.serves(root) {
            return CommittedSourceRead::Worktree;
        }
        let Some(key) = normalized_key(relative) else {
            return CommittedSourceRead::Worktree;
        };
        match self.entries.get(&key) {
            None if self.ignored.contains(&key) => CommittedSourceRead::AbsentAtHead,
            None => match self.unrouted_head(&key) {
                None => CommittedSourceRead::Worktree,
                Some(UnroutedHead::Blob(bytes)) => CommittedSourceRead::Committed(bytes.clone()),
                // An unread path is refused too; `unsupported_head_object`
                // tells it from an absence.
                Some(
                    UnroutedHead::Absent | UnroutedHead::Unsupported | UnroutedHead::Unread(_),
                ) => CommittedSourceRead::AbsentAtHead,
            },
            Some(Some(bytes)) => CommittedSourceRead::Committed(bytes.clone()),
            Some(None) => CommittedSourceRead::AbsentAtHead,
        }
    }
}

fn is_below(file: &str, directory: &str) -> bool {
    file.strip_prefix(directory)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// `path` from the working directory, resolved without following links.
fn absolute_lexical(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Root-relative `/`-separated key for `relative`, or `None` when the path
/// is absolute or escapes the root (no overlay entry can apply to it).
fn normalized_key(relative: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

thread_local! {
    static CURRENT_OVERLAY: RefCell<Option<Arc<CommittedSourceOverlay>>> =
        const { RefCell::new(None) };
}

struct OverlayGuard(Option<Arc<CommittedSourceOverlay>>);

impl Drop for OverlayGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT_OVERLAY.with(|slot| {
            *slot.borrow_mut() = previous;
        });
    }
}

/// Run `work` with `overlay` installed for this thread; the previous overlay
/// is restored afterwards, including on early return.
pub(crate) fn with_overlay<T>(
    overlay: Option<Arc<CommittedSourceOverlay>>,
    work: impl FnOnce() -> T,
) -> T {
    let previous = CURRENT_OVERLAY.with(|slot| slot.replace(overlay));
    let _guard = OverlayGuard(previous);
    work()
}

/// Capture this thread's overlay before dispatching work to another thread,
/// which then installs it with [`with_overlay`].
pub(crate) fn current_overlay() -> Option<Arc<CommittedSourceOverlay>> {
    CURRENT_OVERLAY.with(|slot| slot.borrow().clone())
}

/// Whether the installed overlay records more than unrouted dirty names. A
/// reading that stands down under any overlay asks this instead, so an edited
/// README does not change its answer.
#[cfg(any(test, feature = "lang-python"))]
pub(crate) fn overlay_differs_in_analyzed_inputs() -> bool {
    current_overlay().is_some_and(|overlay| overlay.differs_in_analyzed_inputs())
}

/// One entry of a directory at the analysed snapshot, with the methods of
/// [`std::fs::DirEntry`].
#[derive(Debug)]
pub(crate) struct SnapshotEntry {
    path: PathBuf,
    kind: EntryKind,
}

impl SnapshotEntry {
    pub(crate) fn file_name(&self) -> OsString {
        self.path.file_name().unwrap_or_default().to_os_string()
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub(crate) fn file_type(&self) -> std::io::Result<EntryKind> {
        Ok(self.kind)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Directory,
    Symlink,
    /// A FIFO, socket or device.
    Other,
}

impl EntryKind {
    pub(crate) fn is_file(self) -> bool {
        self == Self::File
    }

    pub(crate) fn is_dir(self) -> bool {
        self == Self::Directory
    }

    pub(crate) fn is_symlink(self) -> bool {
        self == Self::Symlink
    }
}

impl From<std::fs::FileType> for EntryKind {
    fn from(kind: std::fs::FileType) -> Self {
        if kind.is_symlink() {
            EntryKind::Symlink
        } else if kind.is_dir() {
            EntryKind::Directory
        } else if kind.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        }
    }
}

/// [`std::fs::read_dir`] of a joined `directory` at the analysed snapshot. A
/// committed-history run lists what `HEAD` holds: uncommitted files and
/// directories drop out, and a committed file the disk has lost comes back,
/// with the directories that lead to it. An entry the disk refuses to
/// describe stays an error in the list. Kinds do not follow links. The disk
/// is read as the caller advances, so a caller's entry cap bounds the work.
pub(crate) fn read_dir_at(
    directory: &Path,
) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<SnapshotEntry>>>> {
    let disk = std::fs::read_dir(directory).map(|entries| {
        entries.map(|entry| {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?.into());
            Ok(SnapshotEntry { path, kind })
        })
    });
    let Some(overlay) = current_overlay() else {
        return Ok(Box::new(disk?));
    };
    let key = overlay.joined_key(directory);
    let prefix = match &key {
        _ if overlay.serves(directory) => String::new(),
        Some(key) => format!("{key}/"),
        None => return Ok(Box::new(disk?)),
    };
    let mut committed = BTreeMap::new();
    for (path, content) in &overlay.entries {
        if let (Some(below), true) = (path.strip_prefix(&prefix), content.is_some()) {
            match below.split_once('/') {
                Some((name, _)) => committed.insert(name.to_string(), EntryKind::Directory),
                None => committed.insert(below.to_string(), EntryKind::File),
            };
        }
    }
    let disk = match disk {
        // A link took the place of a committed directory: what it leads to is
        // not in the commit, and every file the directory held is pending.
        Ok(_) if !committed.is_empty() && overlay.reached_by_link(&prefix) => None,
        Ok(disk) => Some(disk),
        Err(error) if committed.is_empty() => return Err(error),
        Err(_) => None,
    };
    let disk = disk.into_iter().flatten();
    let listed = list_at_head(directory.to_path_buf(), disk, committed);
    Ok(Box::new(listed))
}

/// The entries of `disk` that `HEAD` holds, then what `HEAD` adds: `committed`
/// has the kind of each name with a committed file the overlay restores.
fn list_at_head(
    directory: PathBuf,
    mut disk: impl Iterator<Item = std::io::Result<SnapshotEntry>>,
    mut committed: BTreeMap<String, EntryKind>,
) -> impl Iterator<Item = std::io::Result<SnapshotEntry>> {
    std::iter::from_fn(move || {
        for entry in disk.by_ref() {
            let Ok(mut entry) = entry else {
                return Some(entry);
            };
            let restored = (entry.file_name().to_str()).and_then(|name| committed.remove(name));
            if let Some(kind) = restored {
                entry.kind = kind;
            } else if absent_at_head(&entry.path)
                || (entry.kind.is_dir() && directory_absent_at_head(&entry.path))
            {
                continue;
            }
            return Some(Ok(entry));
        }
        let (name, kind) = committed.pop_first()?;
        let path = directory.join(name);
        Some(Ok(SnapshotEntry { path, kind }))
    })
}

/// What a read of `root.join(relative)` should observe under the installed
/// overlay. Without an overlay every path reads the working tree.
pub(crate) fn lookup(root: &Path, relative: &Path) -> CommittedSourceRead {
    CURRENT_OVERLAY.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(CommittedSourceRead::Worktree, |overlay| {
                overlay.lookup(root, relative)
            })
    })
}

/// `true` when the installed overlay for `root` records a snapshot input
/// (RIPR-SPEC-0258) in `directory` that differs from `HEAD`, or `directory`
/// sits in an ignored directory. The root also checks its ancestor runner configs.
/// Without an overlay the working tree matches
/// `HEAD` for every such file, so this is `false`.
#[cfg(any(test, feature = "lang-typescript"))]
pub(crate) fn snapshot_inputs_differ_in(root: &Path, directory: &Path) -> bool {
    CURRENT_OVERLAY.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|overlay| overlay.snapshot_inputs_differ_in(root, directory))
    })
}

/// `true` when the installed overlay for `root` could not verify the
/// superproject above a submodule checkout (RIPR-SPEC-0258).
#[cfg(feature = "lang-typescript")]
pub(crate) fn superproject_unverified(root: &Path) -> bool {
    CURRENT_OVERLAY.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|overlay| overlay.serves(root) && overlay.superproject_unverified)
    })
}

/// `true` when the installed overlay for `root` records any snapshot input
/// (RIPR-SPEC-0258) that differs from `HEAD`, anywhere under `root`. The Rust
/// file-backed snapshot reading (#12189) has no single directory to ask about,
/// so it reads "the working tree and `HEAD` disagree about a snapshot input"
/// as unknown and keeps today's grade. Without an overlay the working tree
/// matches `HEAD` for every such file, so this is `false`.
pub(crate) fn any_snapshot_input_differs(root: &Path) -> bool {
    CURRENT_OVERLAY.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|overlay| overlay.serves(root) && !overlay.snapshot_inputs.is_empty())
    })
}

/// Root-relative `/`-separated paths of every tracked `*.snap` file under
/// `root`, from one `ls-files` call, or `None` when the repository cannot
/// answer (no repository, the tool unavailable, over the output limit). A
/// `--worktree` run installs no overlay, so a `.snap` file the working tree
/// holds but the repository does not track (untracked or ignored) is a local
/// file CI never sees (#7708); this list lets the snapshot reader tell.
/// `None` means "unknown", and the caller keeps the working-tree read it
/// always did.
pub(crate) fn tracked_snapshot_files(root: &Path) -> Option<HashSet<String>> {
    tracked_files_matching(root, |path| path.ends_with(".snap"))
}

#[derive(Clone)]
enum IgnoredDirectoryPrefixCacheEntry {
    Known(Vec<String>),
    Unavailable,
}

thread_local! {
    static IGNORED_DIRECTORY_PREFIX_CACHE: RefCell<HashMap<PathBuf, IgnoredDirectoryPrefixCacheEntry>> =
        RefCell::new(HashMap::new());
}

/// Drop cached ignored-prefix answers for the current thread.
pub(crate) fn clear_ignored_directory_prefix_command_cache() {
    IGNORED_DIRECTORY_PREFIX_CACHE.with(|cache| cache.borrow_mut().clear());
}

/// Git-ignored directory prefixes under `root`, root-relative and
/// `/`-separated, from one `git status` call. `None` when the repository
/// cannot answer (no repository, inherited selector, unavailable Git): the
/// workspace walk keeps legacy behavior. `Some` with an empty vector means
/// no ignored directories were reported.
///
/// The first answer per workspace root on this thread is retained for the
/// rest of the command, including an unavailable result, so later walks do
/// not repeat the same `git status` call (#20757).
pub(crate) fn git_ignored_directory_prefixes(root: &Path) -> Option<Vec<String>> {
    if crate::git::inherited_repository_selector().is_some() {
        return None;
    }
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    if crate::analysis::syntax::run_memo::scope_active() {
        return git_ignored_directory_prefixes_uncached(&root);
    }
    if let Some(entry) =
        IGNORED_DIRECTORY_PREFIX_CACHE.with(|cache| cache.borrow().get(&root).cloned())
    {
        return match entry {
            IgnoredDirectoryPrefixCacheEntry::Known(directories) => Some(directories),
            IgnoredDirectoryPrefixCacheEntry::Unavailable => None,
        };
    }
    let answer = git_ignored_directory_prefixes_uncached(&root);
    let entry = match &answer {
        Some(directories) => IgnoredDirectoryPrefixCacheEntry::Known(directories.clone()),
        None => IgnoredDirectoryPrefixCacheEntry::Unavailable,
    };
    IGNORED_DIRECTORY_PREFIX_CACHE.with(|cache| cache.borrow_mut().insert(root, entry));
    answer
}

fn git_ignored_directory_prefixes_uncached(root: &Path) -> Option<Vec<String>> {
    let deadline = crate::app::env_or_default_git_timeout(std::env::var("RIPR_GIT_TIMEOUT"))
        .ok()
        .flatten();
    let status = git_bytes(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--",
            ".",
        ],
        deadline,
    )
    .ok()?;
    let prefix =
        String::from_utf8(git_bytes(root, &["rev-parse", "--show-prefix"], deadline).ok()?).ok()?;
    let prefix = prefix.trim_end_matches(['\n', '\r']);
    let records = parse_porcelain_z(&status, prefix).ok()?;
    let directories: Vec<String> = records
        .ignored_directories
        .into_iter()
        .filter_map(|path| path.strip_prefix(prefix).map(str::to_string))
        .filter(|path| !path.is_empty())
        .collect();
    Some(directories)
}

/// Untracked, gitignored paths under `root` (#17559), root-relative and
/// `/`-separated: the routed ignored-file records plus every ignored
/// directory record, less the tracked (force-added) files inside those
/// directories. One `git status` and one `ls-files` call; `None` when the
/// repository cannot answer for `root` (no repository, an inherited
/// repository selector, a stub `.git`, nothing tracked, the tool
/// unavailable, a malformed record). `None` means "unknown", never "not
/// ignored" or "ignored".
#[cfg(feature = "lang-typescript")]
pub(crate) fn ignored_untracked_paths(root: &Path) -> Option<IgnoredUntrackedPaths> {
    let status = git_bytes(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--",
            ".",
        ],
        None,
    )
    .ok()?;
    let prefix =
        String::from_utf8(git_bytes(root, &["rev-parse", "--show-prefix"], None).ok()?).ok()?;
    let prefix = prefix.trim_end_matches(['\n', '\r']);
    let records = parse_porcelain_z(&status, prefix).ok()?;
    let below_root = |paths: Vec<String>| -> Vec<String> {
        paths
            .into_iter()
            .filter_map(|path| path.strip_prefix(prefix).map(str::to_string))
            .filter(|path| !path.is_empty())
            .collect()
    };
    let files: HashSet<String> = below_root(records.ignored_files).into_iter().collect();
    let directories = below_root(records.ignored_directories);
    // The identity checks run here too: a status from another repository's
    // work tree is discarded with this `None`.
    let tracked_within = tracked_files_matching(root, |path| {
        directories
            .iter()
            .any(|directory| path_is_under(path, directory))
    })?;
    Some(IgnoredUntrackedPaths {
        files,
        directories,
        tracked_within,
    })
}

/// The answer of [`ignored_untracked_paths`].
#[cfg(feature = "lang-typescript")]
#[derive(Debug, Default)]
pub(crate) struct IgnoredUntrackedPaths {
    files: HashSet<String>,
    directories: Vec<String>,
    tracked_within: HashSet<String>,
}

#[cfg(feature = "lang-typescript")]
impl IgnoredUntrackedPaths {
    /// Whether the root-relative `/`-separated `path` is untracked and
    /// gitignored. A tracked file is never ignored, even inside an ignored
    /// directory.
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.files.contains(path)
            || (!self.tracked_within.contains(path)
                && self
                    .directories
                    .iter()
                    .any(|directory| path_is_under(path, directory)))
    }
}

#[cfg(feature = "lang-typescript")]
fn path_is_under(path: &str, directory: &str) -> bool {
    path.strip_prefix(directory)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Select tracked paths under this workspace using the same repository identity checks.
pub(crate) fn tracked_files_matching(
    root: &Path,
    keep: impl Fn(&str) -> bool,
) -> Option<HashSet<String>> {
    // An inherited repository selector would make `ls-files` answer for
    // another repository, and a `.git` entry that git does not accept as this
    // directory's own (a stub, a damaged one) would make it answer for a
    // parent. Either is "unknown", never "untracked".
    if crate::git::inherited_repository_selector().is_some() {
        return None;
    }
    let canonical = root.canonicalize().ok()?;
    // The nearest `.git` entry on the path must be the work tree git itself
    // found; otherwise git skipped a stub and answered for an outer one.
    let nearest = canonical
        .ancestors()
        .find(|directory| directory.join(".git").exists())?;
    if crate::git::discovered_work_tree_toplevel(&canonical, Duration::from_secs(30)).as_deref()
        != Some(nearest)
    {
        return None;
    }
    let listing = git_bytes(root, &["ls-files", "-z", "--", "."], None).ok()?;
    let tracked: Vec<&str> = listing
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .filter_map(|path| std::str::from_utf8(path).ok())
        .collect();
    // A repository that tracks nothing under `root` (a scratch copy inside an
    // ignored directory, a repository with nothing staged yet) cannot say
    // which files CI would see: unknown, not "untracked".
    if tracked.is_empty() {
        return None;
    }
    Some(
        tracked
            .into_iter()
            .filter(|path| keep(path))
            .map(str::to_string)
            .collect(),
    )
}

/// Read `root.join(relative)` as source bytes: committed bytes for a dirty
/// path, `Ok(None)` for a dirty path with no content at `HEAD`, and the
/// working-tree bytes otherwise.
pub(crate) fn read_source_bytes(root: &Path, relative: &Path) -> std::io::Result<Option<Vec<u8>>> {
    read_selected_bytes(root, relative, |path| {
        crate::bounded_input::read_repository_file_bytes(path)
    })
}

/// The text source an `include!` of `relative` pastes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FragmentRead {
    /// The bytes the analyzed snapshot holds.
    Bytes(Vec<u8>),
    /// The working tree holds an uncommitted file there, and `HEAD` holds no
    /// regular file or could not be read: its text is unknown.
    RefusedAtHead,
    /// Missing, outside the repository, not a regular file or over `limit`.
    Unread,
}

/// Read the `include!` target `root.join(relative)` from the analyzed
/// snapshot: `HEAD` for a dirty path under a committed-history diff, whatever
/// its extension (#21828), and the working tree otherwise. A link is followed
/// inside the repository only, and the file it names is looked up under its
/// own path, since that is the path Git reports as edited.
pub(crate) fn read_include_fragment(root: &Path, relative: &Path, limit: u64) -> FragmentRead {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return FragmentRead::Unread;
    };
    let Ok(target) = std::fs::canonicalize(root.join(relative)) else {
        // A committed file the disk has lost.
        return match lookup(root, relative) {
            CommittedSourceRead::Committed(bytes) if bytes.len() as u64 <= limit => {
                FragmentRead::Bytes(bytes)
            }
            _ => FragmentRead::Unread,
        };
    };
    let Ok(resolved) = target.strip_prefix(&canonical_root) else {
        return FragmentRead::Unread;
    };
    let mut path = relative;
    let mut read = lookup(root, relative);
    if read == CommittedSourceRead::Worktree && resolved != relative {
        path = resolved;
        read = lookup(root, resolved);
    }
    let bytes = match read {
        CommittedSourceRead::Committed(bytes) => bytes,
        CommittedSourceRead::AbsentAtHead if is_ignored(root, path) => {
            return FragmentRead::Unread;
        }
        CommittedSourceRead::AbsentAtHead => return FragmentRead::RefusedAtHead,
        CommittedSourceRead::Worktree => {
            // Refused before open: a FIFO blocks it, and an oversized file
            // is not buffered.
            if !std::fs::metadata(&target)
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= limit)
            {
                return FragmentRead::Unread;
            }
            match read_source_bytes(root, path) {
                Ok(Some(bytes)) => bytes,
                Ok(None) | Err(_) => return FragmentRead::Unread,
            }
        }
    };
    if bytes.len() as u64 > limit {
        return FragmentRead::Unread;
    }
    FragmentRead::Bytes(bytes)
}

/// Whether `relative` reads as absent only because Git ignores it.
fn is_ignored(root: &Path, relative: &Path) -> bool {
    current_overlay().is_some_and(|overlay| {
        overlay.serves(root)
            && normalized_key(relative).is_some_and(|key| {
                !overlay.entries.contains_key(&key) && overlay.ignored.contains(&key)
            })
    })
}

fn read_unrouted_head(root: &Path, key: &str, deadline: Option<Duration>) -> UnroutedHead {
    let listing = git_bytes(
        root,
        &["--literal-pathspecs", "ls-tree", "-z", "HEAD", "--", key],
        deadline,
    )
    .map_err(|error| error.to_string())
    .and_then(|listing| parse_ls_tree_z(&listing));
    let entry = match listing {
        Ok(entries) => entries.into_iter().find(|(path, _)| path == key),
        Err(reason) => return UnroutedHead::Unread(reason),
    };
    match entry {
        None => UnroutedHead::Absent,
        Some((_, entry)) if !is_regular_file_mode(&entry.mode) => UnroutedHead::Unsupported,
        Some((_, entry)) => {
            match git_bytes(root, &["cat-file", "blob", entry.object.as_str()], deadline) {
                Ok(bytes) => UnroutedHead::Blob(bytes),
                Err(error) => UnroutedHead::Unread(error.to_string()),
            }
        }
    }
}

/// What a read of `path`, already joined onto the analysis root, should
/// observe under the installed overlay. A path outside the root, or a run
/// without an overlay, reads the working tree.
///
/// Configuration readers hold joined paths rather than the root and a
/// relative path, so the overlay finds its own root in them (#21936).
fn lookup_joined<T>(
    path: &Path,
    observe: impl FnOnce(Option<(&CommittedSourceOverlay, &str)>) -> T,
) -> T {
    CURRENT_OVERLAY.with(|slot| {
        let borrowed = slot.borrow();
        let Some(overlay) = borrowed.as_deref() else {
            return observe(None);
        };
        let key = overlay.joined_key(path);
        observe(key.as_deref().map(|key| (overlay, key)))
    })
}

/// The committed bytes of a joined `path`: `None` reads the working tree. A
/// path `HEAD` does not hold is a `NotFound` error, the same answer a missing
/// file gives, and one `HEAD` holds as something other than a regular file is
/// an error of another kind.
pub(crate) fn committed_bytes_at(path: &Path) -> Option<std::io::Result<Vec<u8>>> {
    lookup_joined(path, |found| {
        let (overlay, key) = found?;
        if overlay.unsupported_head.contains(key) {
            return Some(Err(std::io::Error::other("unsupported committed object")));
        }
        match overlay.entries.get(key) {
            Some(Some(bytes)) => Some(Ok(bytes.clone())),
            None if !overlay.ignored.contains(key) => None,
            _ => Some(Err(std::io::ErrorKind::NotFound.into())),
        }
    })
}

/// The bytes of a joined path at the analysed snapshot. In the working tree
/// only a regular file is read, up to the shared input limit: a FIFO there
/// would block the open, and a link to a device has no end (#17514).
pub(crate) fn read_bytes_at(path: &Path) -> std::io::Result<Vec<u8>> {
    committed_bytes_at(path)
        .unwrap_or_else(|| crate::bounded_input::read_repository_file_bytes(path))
}

/// The text of a joined path at the analysed snapshot, read as
/// [`read_bytes_at`] does.
pub(crate) fn read_text_at(path: &Path) -> std::io::Result<String> {
    match committed_bytes_at(path) {
        Some(bytes) => utf8_text(bytes?),
        None => crate::bounded_input::read_repository_artifact(path),
    }
}

/// The committed text of a joined `path`, `None` when the working tree answers
/// for it. More than `limit` bytes is an error, as text that is not UTF-8 is.
pub(crate) fn committed_text_at(path: &Path, limit: u64) -> Option<std::io::Result<String>> {
    Some(committed_bytes_at(path)?.and_then(|bytes| {
        if bytes.len() as u64 > limit {
            return Err(std::io::Error::other("the committed file is too large"));
        }
        utf8_text(bytes)
    }))
}

fn utf8_text(bytes: Vec<u8>) -> std::io::Result<String> {
    String::from_utf8(bytes)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

/// [`Path::is_file`] of a joined path at the analysed snapshot.
pub(crate) fn is_file_at(path: &Path) -> bool {
    file_presence_at(path).unwrap_or_else(|| path.is_file())
}

/// [`Path::exists`] of a joined path at the analysed snapshot. A directory
/// exists there when it does on disk and `HEAD` holds a file in it.
pub(crate) fn exists_at(path: &Path) -> bool {
    file_presence_at(path).unwrap_or_else(|| path.exists() && !directory_absent_at_head(path))
}

/// [`Path::is_dir`] of a joined path at the analysed snapshot.
pub(crate) fn is_dir_at(path: &Path) -> bool {
    match file_presence_at(path) {
        Some(true) => false,
        _ if path.is_dir() => !directory_absent_at_head(path),
        _ => restored_path(path).is_some(),
    }
}

/// [`Path::canonicalize`] of a joined path at the analysed snapshot.
pub(crate) fn canonicalize_at(path: &Path) -> std::io::Result<PathBuf> {
    match restored_path(path) {
        Some(real) => Ok(real),
        None if absent_at_head(path) => Err(std::io::ErrorKind::NotFound.into()),
        None => path.canonicalize(),
    }
}

/// The real path of the file or directory the overlay restores at a joined
/// `path`, whatever the disk has there; `None` when the disk answers for it.
fn restored_path(path: &Path) -> Option<PathBuf> {
    lookup_joined(path, |found| {
        let (overlay, key) = found?;
        let mut entries = overlay.entries.iter();
        let restored = entries
            .any(|(file, content)| content.is_some() && (file == key || is_below(file, key)));
        let root = overlay.canonical_root.as_ref().unwrap_or(&overlay.root);
        restored.then(|| root.join(key))
    })
}

/// What a joined `path` is at the analysed snapshot, as
/// [`std::fs::symlink_metadata`] would say in a clean checkout.
pub(crate) fn entry_kind_at(path: &Path) -> std::io::Result<EntryKind> {
    if file_presence_at(path) == Some(true) {
        Ok(EntryKind::File)
    } else if restored_path(path).is_some() {
        Ok(EntryKind::Directory)
    } else if absent_at_head(path) || directory_absent_at_head(path) {
        Err(std::io::ErrorKind::NotFound.into())
    } else {
        std::fs::symlink_metadata(path).map(|metadata| metadata.file_type().into())
    }
}

/// Whether a file found on disk at a joined `path` is not part of the
/// analysed snapshot. A walk of the working tree skips these.
pub(crate) fn absent_at_head(path: &Path) -> bool {
    file_presence_at(path) == Some(false)
}

/// Whether a directory found on disk at a joined `path` holds no file at
/// `HEAD`, so a clean checkout has no such directory.
pub(crate) fn directory_absent_at_head(path: &Path) -> bool {
    lookup_joined(path, |found| {
        let Some((overlay, key)) = found else {
            return false;
        };
        let ignored = &overlay.ignored;
        // Only a directory with something uncommitted in it can be new.
        let mut names = (ignored.files.iter())
            .chain(&ignored.links)
            .chain(&ignored.nested_repositories);
        let suspect = ignored.contains(key)
            || ignored.contains(&format!("{key}/_"))
            || names.any(|name| is_below(name, key))
            || (overlay.entries.iter())
                .any(|(file, content)| content.is_none() && is_below(file, key));
        suspect && !overlay.holds_files_in(key)
    })
}

/// Whether `HEAD` holds a file at a joined `path`, or `None` when the working
/// tree answers for it.
pub(crate) fn file_presence_at(path: &Path) -> Option<bool> {
    lookup_joined(path, |found| {
        let (overlay, key) = found?;
        match overlay.entries.get(key) {
            Some(content) => Some(content.is_some()),
            None => overlay.ignored.contains(key).then_some(false),
        }
    })
}

/// Whether a regular file exists at the `HEAD` snapshot for name-only layout
/// resolution. Worktree-only alternates (untracked under a committed-source
/// overlay) are absent; clean tracked paths not listed in the overlay match
/// `HEAD` through the worktree.
pub(crate) fn head_regular_file_present(workspace_root: &Path, file: &Path) -> Option<bool> {
    let relative = file.strip_prefix(workspace_root).ok()?;
    if let Some(overlay) = current_overlay()
        && overlay.serves(workspace_root)
    {
        let key = normalized_key(relative)?;
        if overlay.untracked.contains(&key) {
            return Some(false);
        }
        if let Some(content) = overlay.entries.get(&key) {
            return Some(content.is_some());
        }
        return overlay.regular_file_at_head(&key);
    }
    match lookup(workspace_root, relative) {
        CommittedSourceRead::Committed(_) => Some(true),
        CommittedSourceRead::AbsentAtHead => Some(false),
        CommittedSourceRead::Worktree => worktree_regular_file_present(workspace_root, relative),
    }
}

fn worktree_regular_file_present(workspace_root: &Path, relative: &Path) -> Option<bool> {
    match std::fs::symlink_metadata(workspace_root.join(relative)) {
        Ok(meta) if meta.is_file() => Some(true),
        Ok(_) => Some(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

fn regular_file_at_head_by_path(root: &Path, key: &str) -> Option<bool> {
    let listing = git_bytes(
        root,
        &["--literal-pathspecs", "ls-tree", "-z", "HEAD", "--", key],
        None,
    )
    .ok()?;
    for (path, entry) in parse_ls_tree_z(&listing).ok()? {
        if path == key {
            return Some(is_regular_file_mode(&entry.mode));
        }
    }
    Some(false)
}

/// Paths of the regular files `HEAD` holds under `root`, relative to it. A
/// path that is not UTF-8 is left out: no lookup key can name it, so it must
/// not fail the answer for every other path.
fn regular_files_at_head(root: &Path) -> Option<HashSet<String>> {
    let listing = git_bytes(root, &["ls-tree", "-r", "-z", "HEAD"], None).ok()?;
    Some(
        listing
            .split(|byte| *byte == 0)
            .filter_map(|record| std::str::from_utf8(record).ok())
            .filter_map(|record| record.split_once('\t'))
            .filter(|(meta, _)| meta.split(' ').next().is_some_and(is_regular_file_mode))
            .map(|(_, path)| path.to_string())
            .collect(),
    )
}

fn read_selected_bytes(
    root: &Path,
    relative: &Path,
    read_worktree: impl FnOnce(&Path) -> std::io::Result<Vec<u8>>,
) -> std::io::Result<Option<Vec<u8>>> {
    let path = root.join(relative);
    crate::analysis::input_boundary::observe_module_read(root, &path, false);
    match lookup(root, relative) {
        CommittedSourceRead::Worktree => read_worktree(&path).map(Some),
        CommittedSourceRead::Committed(bytes) => Ok(Some(bytes)),
        CommittedSourceRead::AbsentAtHead => match unread_unrouted_reason(root, relative) {
            Some(reason) => Err(std::io::Error::other(reason)),
            None => Ok(None),
        },
    }
}

/// Why `HEAD` could not be read at an unrouted dirty path; `None` when it was
/// read or the path is not one.
fn unread_unrouted_reason(root: &Path, relative: &Path) -> Option<String> {
    let overlay = current_overlay().filter(|overlay| overlay.serves(root))?;
    match overlay.unrouted_head(&normalized_key(relative)?)? {
        UnroutedHead::Unread(reason) => Some(reason.clone()),
        UnroutedHead::Blob(_) | UnroutedHead::Absent | UnroutedHead::Unsupported => None,
    }
}

/// Cargo authority must be a regular file at the selected snapshot. Symlinks
/// can otherwise read mutable bytes outside the snapshot's tracked inputs.
pub(crate) fn read_cargo_manifest(
    root: &Path,
    relative: &Path,
) -> std::io::Result<Option<Vec<u8>>> {
    if unsupported_head_object(root, relative) {
        return Err(std::io::Error::other(
            "unsupported committed manifest object",
        ));
    }
    if matches!(lookup(root, relative), CommittedSourceRead::Worktree) {
        match std::fs::symlink_metadata(root.join(relative)) {
            Ok(meta) if !meta.is_file() => {
                return Err(std::io::Error::other("manifest is not a regular file"));
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    read_selected_bytes(root, relative, |path| {
        crate::bounded_input::read_with_limit(path, crate::bounded_input::MAX_METADATA_TOML_BYTES)
    })
}

pub(crate) fn unsupported_head_object(root: &Path, relative: &Path) -> bool {
    CURRENT_OVERLAY.with(|slot| {
        let borrowed = slot.borrow();
        borrowed.as_ref().is_some_and(|overlay| {
            overlay.serves(root)
                && normalized_key(relative).is_some_and(|key| {
                    overlay.unsupported_head.contains(&key)
                        || matches!(
                            overlay.unrouted_head(&key),
                            Some(UnroutedHead::Unsupported | UnroutedHead::Unread(_))
                        )
                })
        })
    })
}

#[cfg(feature = "lang-typescript")]
mod snapshot_superproject;

/// Probe `root` for paths that differ from `HEAD` (tracked edits and
/// untracked adapter-routed files) and load their committed content. Returns
/// `Ok(None)` when the tree matches `HEAD` for every such path.
///
/// Fails closed: when the dirty set or a committed blob cannot be
/// established, the error names the failing step, because running the
/// analysis anyway would mix committed diff lines with working-tree bytes.
pub(crate) fn probe(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<Option<CommittedSourceOverlay>, CoreError> {
    // `None` is the caller's "no deadline" (`--git-timeout 0`), as for the
    // diff loader; output stays bounded either way.
    let deadline = git_timeout;
    // A clean top-level checkout still takes only its usual status call.
    let nested_prefix =
        if !cfg!(any(test, feature = "lang-typescript")) || root.join(".git").exists() {
            None
        } else {
            Some(repository_prefix(root, deadline)?)
        };
    let relative_root = nested_prefix.as_deref().unwrap_or("");
    let records = status_records(root, relative_root, true, deadline)?;
    let prefix = match nested_prefix.clone() {
        Some(prefix) => prefix,
        None => repository_prefix(root, deadline)?,
    };
    #[cfg(any(test, feature = "lang-typescript"))]
    let hidden_snapshot_configs =
        hidden_index_snapshot_configs(root, relative_root, true, true, deadline)?;
    #[cfg(not(any(test, feature = "lang-typescript")))]
    let hidden_snapshot_configs: Vec<String> = Vec::new();
    #[cfg(feature = "lang-typescript")]
    let superproject_unverified = snapshot_superproject::unverified(root, relative_root, deadline);
    #[cfg(not(feature = "lang-typescript"))]
    let superproject_unverified = false;
    // Git reports a new manifest, but not the bare directory that stops Cargo.
    let unreported_member = || {
        head_cargo_root::member_glob_meets_a_new_directory(root, |key| {
            root.join(key).join("Cargo.toml").is_file()
                || regular_files_at_head(root)
                    .is_none_or(|files| files.iter().any(|file| is_below(file, key)))
        })
    };
    if !superproject_unverified
        && records.dirty.is_empty()
        && records.ignored_files.is_empty()
        && records.ignored_directories.is_empty()
        && records.snapshot_inputs.is_empty()
        && hidden_snapshot_configs.is_empty()
        && records.nested_repositories.is_empty()
        && records.unread_names.is_empty()
        && records.unrouted.is_empty()
        && !unreported_member()
    {
        return Ok(None);
    }
    let parent_snapshot_config_changed = records
        .snapshot_inputs
        .iter()
        .any(|name| parent_ancestor_snapshot_config(name, &prefix))
        || hidden_snapshot_configs
            .iter()
            .any(|name| parent_ancestor_snapshot_config(name, &prefix));
    let below_root = |paths: Vec<String>| {
        paths
            .into_iter()
            .filter_map(|path| path.strip_prefix(prefix.as_str()).map(str::to_string))
            .filter(|path| !path.is_empty())
            .collect::<BTreeSet<_>>()
    };
    let mut dirty = below_root(records.dirty);
    let mut ignored = IgnoredPaths {
        files: below_root(records.ignored_files),
        directories: below_root(records.ignored_directories)
            .into_iter()
            .collect(),
        nested_repositories: below_root(records.nested_repositories)
            .into_iter()
            .collect(),
        links: below_root(records.unread_names)
            .into_iter()
            .filter(|path| {
                std::fs::symlink_metadata(root.join(path))
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
            })
            .collect(),
        tracked_within: BTreeSet::new(),
    };
    let unrouted = below_root(records.unrouted);
    // #5258: untracked routed paths stay in the dirty set (they have no
    // `HEAD` content, so the overlay reads them absent) and are also named
    // here, so the output layer can distinguish them from the edits
    // `--worktree` covers.
    let untracked = below_root(records.untracked);
    let mut snapshot_status_inputs = records.snapshot_inputs;
    for path in hidden_snapshot_configs {
        if path.starts_with(prefix.as_str()) {
            snapshot_status_inputs.push(path);
        }
    }
    let snapshot_inputs = below_root(snapshot_status_inputs);
    // Snapshot inputs (package.json, tsconfig.json, runner configs) are not
    // adapter-routed, so they are not in `dirty` even when they differ from
    // `HEAD`. Load their committed bytes into the overlay so config readers
    // (#19515) see `HEAD`, not an uncommitted edit. Jest snapshot files stay
    // in `snapshot_inputs` for demotion logic only and must not populate
    // `entries` / `dirty_paths`.
    for path in &snapshot_inputs {
        if committed_config_overlay_input(path) {
            dirty.insert(path.clone());
        }
    }
    if dirty.is_empty()
        && ignored.files.is_empty()
        && ignored.directories.is_empty()
        && ignored.nested_repositories.is_empty()
        && ignored.links.is_empty()
        && snapshot_inputs.is_empty()
        && !parent_snapshot_config_changed
        && unrouted.is_empty()
        && !unreported_member()
        && !superproject_unverified
    {
        return Ok(None);
    }
    let directories = ignored
        .directories
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    for chunk in directories.chunks(LS_TREE_CHUNK) {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
        args.extend(chunk.iter().copied());
        for record in git_bytes(root, &args, deadline)?.split(|byte| *byte == 0) {
            if let Ok(path) = utf8_path(record) {
                ignored.tracked_within.insert(path);
            }
        }
    }
    let mut head_blobs = BTreeMap::new();
    let dirty_list = dirty.iter().map(String::as_str).collect::<Vec<_>>();
    for chunk in dirty_list.chunks(LS_TREE_CHUNK) {
        // Literal pathspecs: a file named `:x` or `*.rs` is a path, not magic.
        let mut args = vec!["--literal-pathspecs", "ls-tree", "-r", "-z", "HEAD", "--"];
        args.extend(chunk.iter().copied());
        let listing = git_bytes(root, &args, deadline)?;
        for (path, entry) in parse_ls_tree_z(&listing)? {
            head_blobs.insert(path, entry);
        }
    }
    let mut entries = BTreeMap::new();
    let unsupported_head = head_blobs
        .iter()
        .filter(|(_, entry)| !is_regular_file_mode(&entry.mode))
        .map(|(path, _)| path.clone())
        .collect();
    for path in dirty {
        let content =
            match head_blobs.get(&path) {
                Some(LsTreeEntry { mode, object }) if is_regular_file_mode(mode) => Some(
                    git_bytes(root, &["cat-file", "blob", object.as_str()], deadline)?,
                ),
                _ => None,
            };
        entries.insert(path, content);
    }
    Ok(Some(CommittedSourceOverlay {
        root: root.to_path_buf(),
        canonical_root: root.canonicalize().ok(),
        absolute_root: absolute_lexical(root),
        entries,
        unsupported_head,
        unrouted: unrouted
            .into_iter()
            .map(|path| (path, OnceLock::new()))
            .collect(),
        deadline,
        ignored,
        untracked,
        snapshot_inputs,
        #[cfg(any(test, feature = "lang-typescript"))]
        parent_snapshot_config_changed,
        #[cfg(feature = "lang-typescript")]
        superproject_unverified,
        head_regular_files: OnceLock::new(),
        head_cargo_root: OnceLock::new(),
    }))
}

/// The deepest ancestor the TypeScript runner-config walk reads.
pub(crate) const SNAPSHOT_PARENT_LIMIT: usize = 16;

fn repository_prefix(root: &Path, deadline: Option<Duration>) -> Result<String, CoreError> {
    let bytes = git_bytes(root, &["rev-parse", "--show-prefix"], deadline)?;
    let prefix = String::from_utf8(bytes).map_err(|error| {
        format!(
            "committed-source probe: `git rev-parse --show-prefix` returned a non-UTF-8 prefix: {error}"
        )
    })?;
    Ok(prefix.trim_end_matches(['\n', '\r']).to_owned())
}

/// A runner config in an ancestor directory shared by every package under
/// `prefix` sits outside the overlay's source namespace.
fn parent_ancestor_snapshot_config(name: &str, prefix: &str) -> bool {
    !name.starts_with(prefix)
        && !name.ends_with(".snap")
        && Path::new(name)
            .parent()
            .is_some_and(|dir| Path::new(prefix).starts_with(dir))
}

/// `git status` reports nothing for a path the index marks skip-worktree
/// (`ls-files -v` tag `S`, which sparse checkout sets by itself) or
/// assume-unchanged (a lowercase tag), even when the file was edited or
/// removed. Returns every matching runner config path.
#[cfg(any(test, feature = "lang-typescript"))]
pub(super) fn hidden_index_snapshot_configs(
    directory: &Path,
    prefix: &str,
    include_current: bool,
    include_descendants: bool,
    deadline: Option<Duration>,
) -> Result<Vec<String>, CoreError> {
    let mut specs = parent_snapshot_pathspecs(prefix, include_current);
    if include_descendants {
        specs.extend(descendant_snapshot_pathspecs(prefix));
    }
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec![
        "--no-literal-pathspecs",
        "ls-files",
        "-v",
        "-z",
        "--full-name",
        "--",
    ];
    args.extend(specs.iter().map(String::as_str));
    let listing = git_bytes(directory, &args, deadline)?;
    let mut out = Vec::new();
    for record in listing.split(|byte| *byte == 0) {
        if let [tag, b' ', path @ ..] = record
            && (*tag == b'S' || tag.is_ascii_lowercase())
            && snapshot_input(path)
        {
            out.push(utf8_path(path)?);
        }
    }
    Ok(out)
}

/// A source probe already covers the local config names through ".".
/// A superproject probe selects only config names, starting in this directory.
fn status_records(
    root: &Path,
    prefix: &str,
    include_sources: bool,
    deadline: Option<Duration>,
) -> Result<StatusRecords, CoreError> {
    let parent_specs = parent_snapshot_pathspecs(prefix, !include_sources);
    let mut args = Vec::new();
    if !parent_specs.is_empty() {
        // Our explicit glob pathspecs must work under GIT_LITERAL_PATHSPECS.
        args.push("--no-literal-pathspecs");
    }
    args.extend([
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--ignored=matching",
        "--",
    ]);
    if include_sources {
        args.push(".");
    }
    args.extend(parent_specs.iter().map(String::as_str));
    let status = git_bytes(root, &args, deadline)?;
    Ok(parse_porcelain_z(&status, prefix)?)
}

/// Select immediate files, including deleted names absent from read_dir.
/// The existing snapshot_input predicate decides which returned names count.
fn parent_snapshot_pathspecs(prefix: &str, include_current: bool) -> Vec<String> {
    let mut specs = Vec::new();
    let depth = Path::new(prefix)
        .components()
        .count()
        .min(SNAPSHOT_PARENT_LIMIT);
    for distance in usize::from(!include_current)..=depth {
        let parent = "../".repeat(distance);
        specs.push(format!(":(literal){parent}package.json"));
        specs.push(format!(":(glob){parent}*.config.*"));
        specs.push(format!(":(glob){parent}vitest.workspace.*"));
    }
    specs
}

/// Runner-config names anywhere under the analysis root's repository prefix.
#[cfg(any(test, feature = "lang-typescript"))]
fn descendant_snapshot_pathspecs(prefix: &str) -> Vec<String> {
    let rooted = if prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", prefix.trim_end_matches('/'))
    };
    vec![
        format!(":(glob){rooted}**/package.json"),
        format!(":(glob){rooted}**/*.config.*"),
        format!(":(glob){rooted}**/vitest.workspace.*"),
    ]
}

/// Untracked and gitignored files a language adapter routes, root-relative
/// and `/`-separated, in order, from one `git status` call. The untracked
/// half (RIPR-SPEC-0116) is what a working-tree read cannot contain: it diffs
/// tracked files only (`git diff <merge-base>`). The ignored half (#7467)
/// covers the ignored-file records plus routed files found under ignored
/// directories (see [`CommittedSourceOverlay::ignored_source_paths`]);
/// neither the committed-history diff nor the working-tree diff analyzes
/// them. The output layer names both instead of letting an empty or partial
/// result read as covering them. Fails closed like [`probe`]: a status that
/// cannot be read is an error, not an empty list.
pub(crate) fn untracked_and_ignored_routed_paths(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<(Vec<String>, Vec<String>), CoreError> {
    let (untracked, ignored) = untracked_and_counted_ignored_routed_paths(root, git_timeout)?;
    // The note advises `git add -f`, so it leaves out Rust files the crate
    // does not declare (#17747). They still count as local source below.
    let ignored = ignored
        .into_iter()
        .filter(|path| !undeclared_rust_module::is_undeclared_rust_module(root, path))
        .collect();
    Ok((untracked, ignored))
}

/// The members of `paths` Git reports as untracked and not ignored (#20388).
///
/// `paths` are root-relative and `/`-separated. Git is asked about exactly
/// these names, taken literally, and only a name it returns counts: a
/// tracked, ignored, missing or submodule path is not returned, and a read
/// that fails is an error, so an unknown answer never reads as untracked. No
/// paths means no Git process.
pub(crate) fn untracked_among(
    root: &Path,
    paths: &BTreeSet<String>,
    git_timeout: Option<Duration>,
) -> Result<BTreeSet<String>, CoreError> {
    let mut untracked = BTreeSet::new();
    let asked = paths.iter().map(String::as_str).collect::<Vec<_>>();
    for chunk in asked.chunks(OPEN_PATHS_CHUNK) {
        let mut args = vec![
            "--literal-pathspecs",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
        ];
        args.extend(chunk);
        for record in git_bytes(root, &args, git_timeout)?.split(|byte| *byte == 0) {
            if let Ok(path) = utf8_path(record)
                && paths.contains(&path)
            {
                untracked.insert(path);
            }
        }
    }
    Ok(untracked)
}

/// Whether an ignored Rust file exists that the gitignored-files note leaves
/// out because no module declares it (#17747). The note list alone cannot
/// say that no ignored source is present: the decisions that treat an empty
/// range as a clean checkout (the last-commit rescope and its rerun advice)
/// ask this too, so a stray ignored file keeps the range it kept before the
/// note stopped naming it. Fails closed like the list: an unreadable status
/// is an error.
pub(crate) fn ignored_source_left_out_of_note(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<bool, CoreError> {
    let (_, ignored) = untracked_and_counted_ignored_routed_paths(root, git_timeout)?;
    Ok(ignored
        .iter()
        .any(|path| undeclared_rust_module::is_undeclared_rust_module(root, path)))
}

/// [`untracked_and_ignored_routed_paths`] before the note-only filter: every
/// ignored routed file that counts as local source.
fn untracked_and_counted_ignored_routed_paths(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Result<(Vec<String>, Vec<String>), CoreError> {
    let status = git_bytes(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            // Ignored files are listed too (an ignored directory as one
            // `dir/` record): discovery does not apply `.gitignore`.
            "--ignored=matching",
            "--",
            ".",
        ],
        git_timeout,
    )?;
    // The strict reading answers a tree with nothing local without asking Git
    // for the prefix, so a failed prefix read cannot fail that check. Any other
    // status needs the prefix, which may skip a neighbour above a nested root.
    if parse_porcelain_z(&status, "").is_ok_and(|records| {
        records.untracked.is_empty()
            && records.ignored_files.is_empty()
            && records.ignored_directories.is_empty()
    }) {
        return Ok((Vec::new(), Vec::new()));
    }
    let prefix = String::from_utf8(git_bytes(
        root,
        &["rev-parse", "--show-prefix"],
        git_timeout,
    )?)
    .map_err(|_utf8_error| {
        "committed-source probe: `git rev-parse --show-prefix` returned a non-UTF-8 prefix"
            .to_string()
    })?;
    let prefix = prefix.trim_end_matches(['\n', '\r']);
    let records = parse_porcelain_z(&status, prefix)?;
    if records.untracked.is_empty()
        && records.ignored_files.is_empty()
        && records.ignored_directories.is_empty()
    {
        return Ok((Vec::new(), Vec::new()));
    }
    let below_root = |paths: Vec<String>| {
        paths
            .into_iter()
            .filter_map(|path| path.strip_prefix(prefix).map(str::to_string))
            .filter(|path| !path.is_empty())
            .collect::<BTreeSet<_>>()
    };
    let untracked = below_root(records.untracked).into_iter().collect();
    let mut ignored: BTreeSet<String> = below_root(records.ignored_files)
        .into_iter()
        .filter(|path| super::language::route(Path::new(path)).is_some())
        .filter(|path| !is_cargo_build_output(root, path))
        .filter(|path| !is_vendored_dependency_path(path))
        .collect();
    // Tracked force-added files inside ignored directories keep their
    // working-tree reads; resolve them the same way [`probe`] does so they
    // stay out of the disclosed set.
    let directories = below_root(records.ignored_directories)
        .into_iter()
        .filter(|path| !is_cargo_build_output(root, path))
        .filter(|path| !is_vendored_dependency_path(path))
        .collect::<Vec<_>>();
    let mut tracked_within = BTreeSet::new();
    for chunk in directories.chunks(LS_TREE_CHUNK) {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
        args.extend(chunk.iter().map(String::as_str));
        for record in git_bytes(root, &args, git_timeout)?.split(|byte| *byte == 0) {
            if let Ok(path) = utf8_path(record) {
                tracked_within.insert(path);
            }
        }
    }
    ignored.extend(expand_ignored_directories(
        root,
        &directories,
        &tracked_within,
    ));
    let ignored = ignored
        .into_iter()
        .filter(|path| !declares_generated_output(root, path))
        .collect();
    Ok((untracked, ignored))
}

/// Cargo's root-level `target/` build directory. Generated build output there
/// (for example `target/release/build/*/out/lib.rs`) is never a source file a
/// developer could stage, so the gitignored-files disclosure leaves it out
/// rather than naming paths the suggested `git add -f` repair should not apply
/// to. Cargo marks the directory it generates with `CACHEDIR.TAG`, but only
/// when cargo itself creates `target/`: when ripr's own `target/ripr` cache
/// came first, cargo writes no tag (#17333). Cargo's `.rustc_info.json` at the
/// target root (absent under `CARGO_CACHE_RUSTC_INFO=0`) and the
/// `<profile>/.cargo-lock` every build takes mark the directory too. A
/// `target/` without any of these markers is authored content and stays
/// disclosed, as do genuine ignored sources elsewhere, including a nested
/// `target/` inside a crate.
fn is_cargo_build_output(root: &Path, path: &str) -> bool {
    if path != "target" && !path.starts_with("target/") {
        return false;
    }
    let target = root.join("target");
    target.join("CACHEDIR.TAG").is_file()
        || target.join(".rustc_info.json").is_file()
        || std::fs::read_dir(&target).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.path().join(".cargo-lock").is_file())
        })
}

/// Vendored dependency and generated-output directories (#13597). Files under
/// them are installed or built by a tool, not written by the user, so the
/// gitignored-files note and the `ignored_working_tree_source_paths` list leave
/// them out: advising `git add -f` on an installed `node_modules/` tree is
/// wrong and floods the output. `dist` and `build` count only at the root of
/// the checked-out tree, where they are conventional output directories; a
/// nested `build/` stays listed because it may hold hand-written sources.
/// Build-tool cache directories (#17575) count anywhere: Playwright component
/// tests rebuild `playwright/.cache/` on every run, and `.next/`, `.nuxt/`,
/// `.svelte-kit/`, `.turbo/`, `.parcel-cache/`, `.vite/` and `.angular/`
/// hold framework bundles, so advising `git add -f` on them is wrong too.
/// Report directories count anywhere as well (#20453): `lcov-report/`,
/// `htmlcov/` and `.nyc_output/` hold the scripts a coverage tool writes. A
/// `coverage/` or per-target `dist-<name>/` directory counts only at the
/// root, like `dist`.
fn is_vendored_dependency_path(path: &str) -> bool {
    const ANYWHERE: [&str; 17] = [
        "node_modules",
        ".venv",
        "venv",
        "site-packages",
        "bower_components",
        "vendor",
        ".cache",
        ".next",
        ".nuxt",
        ".svelte-kit",
        ".turbo",
        ".parcel-cache",
        ".vite",
        ".angular",
        "lcov-report",
        "htmlcov",
        ".nyc_output",
    ];
    let mut components = path.split('/').filter(|part| !part.is_empty());
    // `dist-tools.ts` is a file at the root, not an output directory.
    if let Some(first) = components.clone().next()
        && (matches!(first, "dist" | "build" | "coverage")
            || (first.starts_with("dist-") && !first.contains('.')))
    {
        return true;
    }
    components.any(|part| ANYWHERE.contains(&part))
}

/// Bytes read from the top of an ignored file when looking for a generator
/// marker. Generators put the marker in the first lines; the cap keeps the
/// disclosure from reading whole files.
const GENERATED_MARKER_BYTES: u64 = 4 * 1024;
/// Lines searched for a generator marker, the same window rustfmt uses.
const GENERATED_MARKER_LINES: usize = 5;

/// Whether a gitignored file says, in a comment among its first lines, that a
/// tool generated it (#17747). Examples: the `_version.py` that
/// setuptools-scm, hatch-vcs and vcs-versioning write ("file generated by
/// setuptools-scm / don't change, don't track in version control"), protobuf
/// and bindgen output (`@generated`, "automatically generated by"), and Go-style
/// `Code generated ... DO NOT EDIT` banners. A file that is both ignored and
/// marked generated is build output: the gitignored-files note would tell the
/// user to force-add it with `git add -f`, which leads to committing build
/// output, so it is left out of the disclosure. A hand-written ignored file
/// carries no such marker and stays disclosed (#7467). Unreadable files stay
/// disclosed too.
fn declares_generated_output(root: &Path, path: &str) -> bool {
    use std::io::{BufRead, Read};

    let Ok(file) = std::fs::File::open(root.join(path)) else {
        return false;
    };
    std::io::BufReader::new(file.take(GENERATED_MARKER_BYTES))
        .split(b'\n')
        .take(GENERATED_MARKER_LINES)
        .map_while(Result::ok)
        .any(|line| is_generator_marker_line(&String::from_utf8_lossy(&line)))
}

/// A comment line (`#`, `//`, `/*` or `*`) carrying a generator's own marker.
/// A code line that merely mentions one is not a marker.
fn is_generator_marker_line(line: &str) -> bool {
    let line = line.trim_start();
    let is_comment = line.starts_with('#')
        || line.starts_with("//")
        || line.starts_with("/*")
        || line.starts_with('*');
    if !is_comment {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    // A bare "do not edit" is also a hand-written warning ("# do not edit
    // below this line"), so it counts only beside the word "generated", as
    // in Go's `Code generated ... DO NOT EDIT.` banner.
    lower.contains("@generated")
        || (lower.contains("do not edit") && lower.contains("generated"))
        || lower.contains("don't track in version control")
        || lower.contains("file generated by")
        || lower.contains("automatically generated by")
}

const MAX_IGNORED_WALK_ENTRIES: usize = 200_000;

/// Routed source files below ignored directories, as root-relative
/// `/`-separated keys. No-follow like discovery: a symlinked directory is
/// not descended and symlinked files are not sources. Names that are not
/// valid UTF-8 key no overlay lookup and cannot be named in JSON, so they
/// are skipped rather than invented lossily. The walk visits at most
/// [`MAX_IGNORED_WALK_ENTRIES`] entries so a `target/` or `node_modules/` tree
/// cannot dominate a check; past the cap the disclosure may be incomplete but
/// never invents a path.
fn expand_ignored_directories(
    root: &Path,
    directories: &[String],
    tracked_within: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut visited = 0usize;
    let mut stack: Vec<(PathBuf, String)> = directories
        .iter()
        .map(|directory| (root.join(directory), directory.clone()))
        .collect();
    while let Some((directory, key)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_IGNORED_WALK_ENTRIES {
                return out;
            }
            // `file_type` does not follow links, so symlinked entries match
            // neither arm below.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let child_key = format!("{key}/{name}");
            if kind.is_dir() {
                if is_vendored_dependency_path(&child_key) {
                    continue;
                }
                stack.push((entry.path(), child_key));
            } else if kind.is_file()
                && !tracked_within.contains(&child_key)
                && super::language::route(Path::new(&child_key)).is_some()
            {
                out.insert(child_key);
            }
        }
    }
    out
}

fn is_regular_file_mode(mode: &str) -> bool {
    mode == "100644" || mode == "100755"
}

/// POSIX single-quote `text` so a repair command pasted from a refusal targets
/// the selected root even when it contains spaces or quotes.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Whether Git's stderr says the index file itself is damaged, as opposed to
/// unreadable, misconfigured or a failure unrelated to the index.
fn index_damage_reported(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    [
        "index file smaller than expected",
        "index file corrupt",
        "bad index file",
        "unknown index entry format",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn git_bytes(root: &Path, args: &[&str], deadline: Option<Duration>) -> Result<Vec<u8>, CoreError> {
    let describe = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    let output = crate::git::run_git_output_with_optional_deadline_and_limit(
        root,
        args,
        deadline,
        MAX_GIT_OUTPUT_BYTES,
    )
    .map_err(|error| {
        error.with_context(format!("committed-source probe: `git {describe}` failed"))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.lines().next().unwrap_or("unknown git error").trim();
        // A bare repository resolves a base and then has no work tree to
        // read status from. That state has its own next action (check out a
        // work tree), not a probe failure to print raw (#14104). A non-bare
        // repository with a broken `core.worktree` says the same; it gets its
        // own repair (#17408).
        if output.status.code() == Some(128) && stderr.contains("must be run in a work tree") {
            return Err(CoreError::repository_root_unusable(
                crate::analysis::no_work_tree_message(root, deadline),
            ));
        }
        // Exit 128 is Git's generic fatal. Only a diagnostic that says the
        // index itself is damaged earns rebuild advice; a permission, config
        // or revision failure keeps Git's reason alone, since deleting a valid
        // index would discard staged work (#10567).
        let repair = if output.status.code() == Some(128) && index_damage_reported(&stderr) {
            let quoted = shell_quote(&root.to_string_lossy());
            format!(
                ". Git reports a damaged index. Rebuilding it from HEAD discards staged changes \
                 that differ from HEAD, so first copy the index file Git names aside (`.git/index`, \
                 or `index` under a linked worktree's gitdir). Then remove it, run \
                 `git -C {quoted} reset` to rebuild it, re-stage what you need, and re-run."
            )
        } else {
            String::new()
        };
        return Err(format!(
            "committed-source probe: `git {describe}` exited with {}: {detail}{repair}",
            output.status
        )
        .into());
    }
    Ok(output.stdout)
}

/// Repo-relative paths from `git status --porcelain -z`, limited to routed
/// source and the Cargo and pytest configuration read through the overlay.
#[derive(Debug, Default, PartialEq, Eq)]
struct StatusRecords {
    /// Tracked paths that differ from `HEAD`, and untracked routed files.
    /// Rename and copy records carry a second (original) path; both sides
    /// are dirty.
    dirty: Vec<String>,
    /// The subset of `dirty` that is untracked (`??` records; #5258):
    /// neither the committed diff nor `--worktree` analyzes these, so the
    /// uncommitted-edits note must not offer `--worktree` as their remedy.
    untracked: Vec<String>,
    ignored_files: Vec<String>,
    /// Ignored directories, without the trailing `/`.
    ignored_directories: Vec<String>,
    /// Snapshot inputs (RIPR-SPEC-0258) that differ from `HEAD`, routed or
    /// not.
    snapshot_inputs: Vec<String>,
    /// Every other path that differs from `HEAD`, tracked or untracked but
    /// not ignored (#21828). A non-UTF-8 name is left out: no lookup key can
    /// name it.
    unrouted: Vec<String>,
    /// Untracked repositories and worktrees, without the trailing `/`.
    nested_repositories: Vec<String>,
    /// Untracked and ignored files no reading takes by name.
    unread_names: Vec<String>,
}

/// Whether [`parse_porcelain_z`] records `path` outside `unrouted`.
fn recorded_input(path: &[u8]) -> bool {
    overlay_input(path) || snapshot_input(path)
}

fn routed(path: &[u8]) -> bool {
    super::language::route(Path::new(String::from_utf8_lossy(path).as_ref())).is_some()
}

fn cargo_authority_input(path: &[u8]) -> bool {
    let Ok(path) = std::str::from_utf8(path) else {
        return false;
    };
    let path = Path::new(path);
    // The toolchain files select the compiler Cargo runs (#19134 row 6).
    path.file_name().is_some_and(|name| {
        name == "Cargo.toml"
            || name == ".cargo"
            || name == "rust-toolchain.toml"
            || name == "rust-toolchain"
    }) || (path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == ".cargo")
        && path
            .file_name()
            .is_some_and(|name| name == "config" || name == "config.toml"))
}

/// A `Cargo.lock`, which pins the dependency versions some readings audit.
fn cargo_lock_input(path: &[u8]) -> bool {
    file_name(path) == Some("Cargo.lock")
}

fn file_name(path: &[u8]) -> Option<&str> {
    std::str::from_utf8(path).ok()?.rsplit('/').next()
}

/// A path whose `HEAD` content the overlay holds when it is dirty: a source,
/// or a file that decides what is built, collected or imported (#21936). A
/// configuration `tsconfig.json` extends can have any name, and some readings
/// ask only whether a file of a given name exists.
fn overlay_input(path: &[u8]) -> bool {
    routed(path)
        || cargo_authority_input(path)
        || cargo_lock_input(path)
        || file_name(path).is_some_and(|name| {
            name.ends_with(".json")
                || crate::config::PYTEST_CONFIG_FILE_NAMES.contains(&name)
                || name.starts_with("__init__.")
                || [".so", ".pyd", ".pyc"]
                    .iter()
                    .any(|end| name.ends_with(end))
                || super::language::presence_input(name)
        })
}

/// A file the TypeScript committed-snapshot reading reads (a `.ts` or `.js`
/// runner config is also routed); a non-UTF-8 name is not one.
fn snapshot_input(path: &[u8]) -> bool {
    std::str::from_utf8(path).is_ok_and(|path| super::language::snapshot_input(Path::new(path)))
}

/// Snapshot-input paths whose committed bytes belong in the overlay `entries`
/// map for config readers (#19515). `.snap` files are excluded: they are not
/// read through `read_config_capped` and must not surface as `dirty_paths`.
fn committed_config_overlay_input(path: &str) -> bool {
    if path.ends_with(".snap") {
        return false;
    }
    let Some(name) = Path::new(path).file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with("tsconfig") || name.starts_with("jsconfig") || snapshot_input(path.as_bytes())
}

/// An ignored record inside a `target/ripr` output tree (at the repository
/// top or under a nested root), ripr's own self-ignoring output (#14315).
fn ripr_output_path(path: &[u8]) -> bool {
    let path = path.strip_suffix(b"/").unwrap_or(path);
    let tree = b"target/ripr";
    let nested = b"/target/ripr";
    path == tree
        || path.ends_with(nested)
        || path.starts_with(b"target/ripr/")
        || path
            .windows(nested.len() + 1)
            .any(|window| window == b"/target/ripr/")
}

/// Whether a repository-relative `git status` path lies under `selected_prefix`
/// when the probe's working directory is that prefix (empty = repository top).
fn status_path_within_selected_root(path: &[u8], selected_prefix: &str) -> bool {
    if selected_prefix.is_empty() {
        return true;
    }
    let prefix = selected_prefix.as_bytes();
    let prefix = prefix.strip_suffix(b"/").unwrap_or(prefix);
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.first() == Some(&b'/'))
}

fn non_utf8_routed_may_skip(path: &[u8], index_status: u8, selected_prefix: &str) -> bool {
    (index_status == b'?' || index_status == b'!')
        && (routed(path) || cargo_authority_input(path))
        && !status_path_within_selected_root(path, selected_prefix)
}

fn parse_porcelain_z(bytes: &[u8], selected_prefix: &str) -> Result<StatusRecords, String> {
    let mut out = StatusRecords::default();
    let mut records = bytes.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        let (Some(index_status), Some(path)) = (record.first(), record.get(3..)) else {
            return Err(format!(
                "committed-source probe: malformed status record `{}`",
                String::from_utf8_lossy(record)
            ));
        };
        let worktree_status = record.get(1).copied().unwrap_or(b' ');
        let has_original =
            matches!(index_status, b'R' | b'C') || matches!(worktree_status, b'R' | b'C');
        let original = if has_original { records.next() } else { None };
        if *index_status == b'!' {
            // ripr's own disposable output is never a source a diff could
            // miss; once it ignores itself (#14315) it must not cost a walk
            // of the cache, nor fail a check whose git probes do.
            if ripr_output_path(path) {
                continue;
            }
            if let Some(directory) = path.strip_suffix(b"/") {
                // A non-UTF-8 directory name keys no overlay lookup anyway.
                if let Ok(directory) = utf8_path(directory) {
                    out.ignored_directories.push(directory);
                }
            } else {
                // Libraries often ignore their lockfile. The commit says
                // nothing about it, and dropping it would leave every pinned
                // dependency unknown, so the one on disk stays readable.
                if overlay_input(path) && !cargo_lock_input(path) {
                    match utf8_path(path) {
                        Ok(named) => out.ignored_files.push(named),
                        Err(_error) if non_utf8_routed_may_skip(path, b'!', selected_prefix) => {}
                        Err(error) => return Err(error),
                    }
                }
                if snapshot_input(path) {
                    match utf8_path(path) {
                        Ok(named) => out.snapshot_inputs.push(named),
                        Err(_error) if non_utf8_routed_may_skip(path, b'!', selected_prefix) => {}
                        Err(error) => return Err(error),
                    }
                }
                if !overlay_input(path)
                    && let Ok(path) = utf8_path(path)
                {
                    out.unread_names.push(path);
                }
            }
            continue;
        }
        if *index_status == b'?' {
            // A name that is not UTF-8 keys no overlay lookup.
            if let Some(directory) = path.strip_suffix(b"/") {
                if let Ok(directory) = utf8_path(directory) {
                    out.nested_repositories.push(directory);
                }
                continue;
            }
            if !overlay_input(path)
                && let Ok(path) = utf8_path(path)
            {
                out.unread_names.push(path);
            }
        }
        if snapshot_input(path) {
            out.snapshot_inputs.push(utf8_path(path)?);
        }
        if overlay_input(path) {
            // A tracked routed path must decode: the overlay reads it by
            // name. An untracked (`??`) neighbour above a nested root only
            // keys a note and cannot be opened, so skip it instead of failing
            // an otherwise clean tree (#21214).
            let named = match utf8_path(path) {
                Ok(named) => named,
                Err(_error) if non_utf8_routed_may_skip(path, *index_status, selected_prefix) => {
                    continue;
                }
                Err(error) => return Err(error),
            };
            // #5258: `??` marks an untracked path — no adapter-routed read
            // of it can be covered by either diff mode.
            if *index_status == b'?' && routed(path) {
                out.untracked.push(named.clone());
            }
            out.dirty.push(named);
        }
        for path in std::iter::once(path).chain(original) {
            if !recorded_input(path)
                && let Ok(path) = utf8_path(path)
            {
                out.unrouted.push(path);
            }
        }
        if let Some(original) = original {
            if overlay_input(original) {
                match utf8_path(original) {
                    Ok(named) => out.dirty.push(named),
                    Err(_error)
                        if non_utf8_routed_may_skip(original, *index_status, selected_prefix) => {}
                    Err(error) => return Err(error),
                }
            }
            if snapshot_input(original) {
                out.snapshot_inputs.push(utf8_path(original)?);
            }
        }
    }
    Ok(out)
}

#[derive(Debug)]
struct LsTreeEntry {
    mode: String,
    object: String,
}

/// Parse `git ls-tree -z` output into (cwd-relative path, entry) pairs.
fn parse_ls_tree_z(bytes: &[u8]) -> Result<Vec<(String, LsTreeEntry)>, String> {
    let mut out = Vec::new();
    for record in bytes.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let text = utf8_path(record)?;
        let Some((meta, path)) = text.split_once('\t') else {
            return Err(format!(
                "committed-source probe: malformed ls-tree record `{text}`"
            ));
        };
        let mut parts = meta.split_whitespace();
        let (Some(mode), Some(_kind), Some(object)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "committed-source probe: malformed ls-tree record `{text}`"
            ));
        };
        out.push((
            path.to_string(),
            LsTreeEntry {
                mode: mode.to_string(),
                object: object.to_string(),
            },
        ));
    }
    Ok(out)
}

fn utf8_path(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(bytes.to_vec()).map_err(|_utf8_error| {
        format!(
            "committed-source probe: path `{}` is not valid UTF-8; refusing a lossy committed-content lookup. Rename the file to a UTF-8 name, then re-run: `git mv` and commit the rename for a tracked file (a staged rename still lists the old name), or a plain filesystem rename for an untracked or ignored one",
            String::from_utf8_lossy(bytes)
        )
    })
}

mod head_cargo_root;
pub(crate) use head_cargo_root::{CargoMetadataRoot, HeadCargoRoot, cargo_metadata_root};
mod undeclared_rust_module;

#[cfg(test)]
mod tests;
