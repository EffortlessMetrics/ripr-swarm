//! Rust sources on disk that the index does not hold (#20863).
//!
//! File discovery skips some paths that a `mod` declaration still mounts
//! (`src/generated.rs`, `src/fixtures/mod.rs`, a file headed `// @generated`,
//! a linked source file), and whole members whose sources are all such files.
//! Code there is compiled and may call anything, so a claim that nothing in
//! the workspace names a function has to read those files too. This module
//! reads them as plain text: every `*.rs` file below the workspace root that
//! the index does not hold because discovery skipped it. No module
//! resolution is attempted, so such a file that names the function withholds
//! the claim whether or not some target mounts it.
//!
//! A file the index lacks for another reason is not read unless a link
//! leads to it: one that no target compiles (an orphan, a module under
//! `#[cfg(any())]`) is ordinary source that discovery found and the module
//! walk left out, and the tests in it saying nothing is exactly what the
//! reader should learn (RIPR-SPEC-0153, RIPR-SPEC-0197).

use super::model::RustIndex;
use crate::config::RustLanguageConfig;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Upper bound on directory entries the walk visits; a larger tree is doubt.
/// Every entry counts, so the bound has to clear a JavaScript or Python
/// dependency tree beside the crate.
const WALK_ENTRY_LIMIT: usize = 500_000;

/// Upper bound on the skipped text kept; more is doubt.
const SKIPPED_TEXT_LIMIT: u64 = 16 * 1024 * 1024;

/// Upper bound on the text the cache-key walk digests. It keeps none of it,
/// and reads more than the analysis walk does (see [`cache_identity`]), so
/// its bound is higher.
const KEY_TEXT_LIMIT: u64 = 16 * SKIPPED_TEXT_LIMIT;

/// One source the walk read.
#[derive(Debug)]
pub(crate) struct SkippedSource {
    /// Every root-relative name the walk read it under: the module names it
    /// can be mounted by.
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) text: String,
}

/// What a cache key records about the skipped sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SkippedIdentity {
    /// No such source: the key stays as it was.
    Empty,
    /// Names and content digests of the sources.
    Digests(String),
    /// A state the tree stays in until it is changed: past a bound, or a
    /// path permission hides (named here, beside the digests of the rest).
    /// [`shared`] reports doubt for it, so what is computed under this key
    /// reads none of the skipped text and may be reused.
    Doubt(String),
    /// Any other read failure. A key holding this is never reused.
    Unknown,
}

/// What the analysis read of the skipped sources, kept on the index.
#[derive(Clone, Debug)]
pub(crate) enum SkippedReading {
    Read(Arc<[SkippedSource]>),
    /// Nothing was read for a reason the tree stays in: the key's own doubt,
    /// or a bound.
    Bounded,
    /// A read failed, so another run of the same tree may read more.
    Failed,
}

/// The skipped sources the readings may use, read once per index; the only
/// way to their text from outside this module. `None` is doubt, which every
/// reader answers by keeping credit.
///
/// The key's identity is asked first, from the pass the index shares with
/// its cache key: a [`SkippedIdentity::Doubt`] does not follow the skipped
/// text, so no reading made under it may follow that text either, whatever
/// the analysis walk's own bounds would allow.
pub(crate) fn shared<'a>(
    index: &'a RustIndex,
    workspace_root: &Path,
) -> Option<&'a [SkippedSource]> {
    let reading = index.skipped_rust_sources.get_or_init(|| {
        let providers = index.drop_in_manifests.providers_for(workspace_root);
        // The fallback only stands in for a root configuration that does
        // not load, and then the walk below is doubt anyway.
        match providers.skipped_sources(&RustLanguageConfig::default()) {
            SkippedIdentity::Doubt(_) | SkippedIdentity::Unknown => SkippedReading::Bounded,
            SkippedIdentity::Empty | SkippedIdentity::Digests(_) => {
                match read_for_index(index, workspace_root) {
                    Ok(sources) => SkippedReading::Read(Arc::from(sources)),
                    Err(Stop::Limit) => SkippedReading::Bounded,
                    Err(Stop::Unreadable) => SkippedReading::Failed,
                }
            }
        }
    });
    match reading {
        SkippedReading::Read(sources) => Some(sources),
        SkippedReading::Bounded | SkippedReading::Failed => None,
    }
}

/// Whether a result computed over `index` may be stored under a key that
/// recorded `key` for the skipped sources. The texts the analysis read must
/// be the ones the key digested, or an edit between the two reads would be
/// replayed once the tree returned to the keyed bytes; and a failed read
/// keeps credit for one run only. Nothing read is nothing to disagree about.
pub(crate) fn reading_matches_key(
    index: &RustIndex,
    workspace_root: &Path,
    key: &SkippedIdentity,
) -> bool {
    let sources = match index.skipped_rust_sources.get() {
        None | Some(SkippedReading::Bounded) => return true,
        Some(SkippedReading::Failed) => return false,
        Some(SkippedReading::Read(sources)) => sources,
    };
    let keyed: Vec<(BTreeSet<&str>, &str)> = match key {
        SkippedIdentity::Empty => Vec::new(),
        SkippedIdentity::Digests(identity) => identity
            .split('\0')
            .filter_map(|entry| entry.rsplit_once('='))
            .map(|(names, digest)| (names.split('|').collect(), digest))
            .collect(),
        // Neither is read under; see `shared`.
        SkippedIdentity::Doubt(_) | SkippedIdentity::Unknown => return false,
    };
    // The key walk has no index, so it also lists the second names of
    // indexed files, which the analysis walk passes over.
    let canonical_root = std::fs::canonicalize(workspace_root).ok();
    let indexed = |name: &str| {
        index.files.contains_key(Path::new(name))
            || std::fs::canonicalize(workspace_root.join(name)).is_ok_and(|target| {
                canonical_root
                    .as_ref()
                    .and_then(|root| target.strip_prefix(root).ok())
                    .is_some_and(|target| index.files.contains_key(target))
            })
    };
    let mut consumed = vec![false; keyed.len()];
    for source in sources.iter() {
        let names: Vec<String> = source.paths.iter().map(|path| slashed(path)).collect();
        let digest = crate::analysis::seam_cache::hash_str(&source.text);
        let found = keyed.iter().enumerate().position(|(position, entry)| {
            !consumed[position]
                && entry.1 == digest
                && names.iter().all(|name| entry.0.contains(name.as_str()))
                && entry
                    .0
                    .iter()
                    .all(|name| names.iter().any(|read| read == name) || indexed(name))
        });
        match found {
            Some(position) => consumed[position] = true,
            None => return false,
        }
    }
    keyed
        .iter()
        .zip(consumed)
        .all(|(entry, consumed)| consumed || entry.0.iter().all(|name| indexed(name)))
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The cache-key identity of what [`skipped_rust_sources`] reads below
/// `workspace_root`: verdicts depend on it and no other key input covers it.
///
/// No index exists when a key is built, so a link's second name for an
/// indexed file is read here and not by the analysis walk. That only adds
/// text the key already follows, and the higher bound keeps the extra text
/// from turning into doubt the analysis does not have. `fallback` stands in
/// for a root configuration that does not load, which the run's own loader
/// reports.
pub(crate) fn cache_identity(
    workspace_root: &Path,
    fallback: &RustLanguageConfig,
) -> SkippedIdentity {
    // A root that does not exist holds no source; that is not doubt.
    if std::fs::symlink_metadata(workspace_root)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return SkippedIdentity::Empty;
    }
    let config =
        crate::config::load_for_root(workspace_root).map(|config| config.languages().rust.clone());
    let walked = walk(
        &RustIndex::default(),
        workspace_root,
        config.as_ref().unwrap_or(fallback),
        KEY_TEXT_LIMIT,
        |text| crate::analysis::seam_cache::hash_str(&text),
    );
    let walked = match walked {
        Ok(walked) => walked,
        Err(Stop::Limit) => return SkippedIdentity::Doubt("overflow".to_string()),
        Err(Stop::Unreadable) => return SkippedIdentity::Unknown,
    };
    let mut entries: Vec<String> = walked
        .sources
        .iter()
        .map(|source| {
            let mut names: Vec<String> = source.paths.iter().map(|path| slashed(path)).collect();
            names.sort();
            format!("{}={}", names.join("|"), source.text)
        })
        .collect();
    entries.sort();
    if !walked.denied.is_empty() {
        // NUL is in no path, so a denied name cannot read as a digest.
        entries.extend(
            walked
                .denied
                .iter()
                .map(|path| format!("denied:{}", slashed(path))),
        );
        SkippedIdentity::Doubt(entries.join("\0"))
    } else if entries.is_empty() {
        SkippedIdentity::Empty
    } else {
        SkippedIdentity::Digests(entries.join("\0"))
    }
}

/// The text of every discovery-skipped `*.rs` file (any letter case) below
/// `workspace_root` that the index does not hold. `None` is doubt: an
/// unreadable configuration, directory or file, or a tree or text past the
/// bounds.
///
/// Discovery-skipped means generated by name, configured pattern or header
/// ([`GeneratedRustSources::is_generated_source`]), below a directory the
/// workspace walk never enters that sits inside a target's source tree
/// ([`in_mounted_ignored_dir`]), reached through a directory or file link
/// (discovery follows neither), or spelled with an upper-case extension. A
/// link that only gives a second name to an indexed file adds nothing and is
/// not read. The generated rules apply wherever the file lies, so a
/// generated-named file in a vendored crate or a root-level corpus is read
/// too; an ordinary-named file there is read only when a link leads to it.
///
/// [`GeneratedRustSources::is_generated_source`]: crate::analysis::language::GeneratedRustSources::is_generated_source
///
/// Not entered: a directory named `.git`, and any directory that itself
/// holds a `CACHEDIR.TAG` (Cargo writes one into every build directory,
/// whatever its name). A link under another name that points below either
/// is walked like any other. A symlinked directory or file is read when it
/// resolves inside the workspace root and skipped otherwise, so nothing
/// outside the repository is opened. A file reached by several names is
/// read and counted once. Text that is not UTF-8 is read lossily, which
/// keeps every ASCII name.
fn read_for_index(index: &RustIndex, workspace_root: &Path) -> Result<Vec<SkippedSource>, Stop> {
    let Ok(config) = crate::config::load_for_root(workspace_root) else {
        return Err(Stop::Unreadable);
    };
    let walked = walk(
        index,
        workspace_root,
        &config.languages().rust,
        SKIPPED_TEXT_LIMIT,
        |text| text,
    )?;
    if walked.denied.is_empty() {
        Ok(walked.sources)
    } else {
        Err(Stop::Unreadable)
    }
}

/// [`read_for_index`]'s sources, `None` for doubt.
#[cfg(test)]
fn skipped_rust_sources(index: &RustIndex, workspace_root: &Path) -> Option<Vec<SkippedSource>> {
    read_for_index(index, workspace_root).ok()
}

/// What one walk read.
struct Walked {
    sources: Vec<SkippedSource>,
    /// Root-relative paths permission hid; the rest was still read.
    denied: BTreeSet<PathBuf>,
}

/// Why a walk ended early.
enum Stop {
    /// Past the entry or text bound.
    Limit,
    /// A read failure other than permission.
    Unreadable,
}

/// `Ok(None)` when permission hides what `relative` names, which is recorded.
fn permitted<T>(
    result: std::io::Result<T>,
    relative: &Path,
    denied: &mut BTreeSet<PathBuf>,
) -> Result<Option<T>, Stop> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            denied.insert(relative.to_path_buf());
            Ok(None)
        }
        Err(_) => Err(Stop::Unreadable),
    }
}

fn list_dir(dir: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    #[cfg(test)]
    faults::check(dir)?;
    std::fs::read_dir(dir)?.collect()
}

fn entry_limit(_workspace_root: &Path) -> usize {
    #[cfg(test)]
    if let Some(limit) = faults::entry_limit(_workspace_root) {
        return limit;
    }
    WALK_ENTRY_LIMIT
}

/// [`skipped_rust_sources`] with the text bound and what is kept of each
/// text chosen by the caller.
fn walk(
    index: &RustIndex,
    workspace_root: &Path,
    config: &RustLanguageConfig,
    text_limit: u64,
    keep: impl Fn(String) -> String,
) -> Result<Walked, Stop> {
    let generated =
        crate::analysis::language::GeneratedRustSources::for_repo(workspace_root, config);
    let Ok(canonical_root) = std::fs::canonicalize(workspace_root) else {
        return Err(Stop::Unreadable);
    };
    let entry_limit = entry_limit(workspace_root);
    let mut denied: BTreeSet<PathBuf> = BTreeSet::new();
    // Each pending directory carries whether a directory link led to it.
    let mut pending: Vec<(PathBuf, bool)> = vec![(PathBuf::new(), false)];
    let mut visited: BTreeSet<(PathBuf, bool)> = BTreeSet::new();
    let mut entries_seen = 0usize;
    let mut text_bytes = 0u64;
    let mut read_files: BTreeMap<PathBuf, usize> = BTreeMap::new();
    let mut sources: Vec<SkippedSource> = Vec::new();
    while let Some((relative_dir, through_link)) = pending.pop() {
        let dir = workspace_root.join(&relative_dir);
        // A directory is walked once under its own name and once more when
        // a directory link leads to it: discovery follows no link, so every
        // file below one is skipped whatever its name, while the same file
        // under its own name may be ordinary source. The answer does not
        // depend on which name the listing gives first, each directory is
        // entered at most twice, and that ends every link loop.
        let canonical = std::fs::canonicalize(&dir);
        let Some(canonical_dir) = permitted(canonical, &relative_dir, &mut denied)? else {
            continue;
        };
        if !visited.insert((canonical_dir, through_link)) {
            continue;
        }
        // Sorted, so the names a file is read under do not follow the
        // listing order of one machine.
        let Some(mut entries) = permitted(list_dir(&dir), &relative_dir, &mut denied)? else {
            continue;
        };
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            entries_seen += 1;
            if entries_seen > entry_limit {
                return Err(Stop::Limit);
            }
            let name = entry.file_name();
            let relative = relative_dir.join(&name);
            let path = entry.path();
            let Some(kind) = permitted(entry.file_type(), &relative, &mut denied)? else {
                continue;
            };
            let inside_root = || {
                std::fs::canonicalize(&path).is_ok_and(|target| target.starts_with(&canonical_root))
            };
            let is_dir = kind.is_dir() || (kind.is_symlink() && path.is_dir());
            if is_dir {
                if name != ".git"
                    && !path.join("CACHEDIR.TAG").is_file()
                    && (!kind.is_symlink() || inside_root())
                {
                    pending.push((relative, through_link || kind.is_symlink()));
                }
                continue;
            }
            let extension = Path::new(&name).extension();
            let is_rust = extension.is_some_and(|extension| extension.eq_ignore_ascii_case("rs"));
            if !is_rust || index.files.contains_key(&relative) {
                continue;
            }
            // Discovery takes `.rs` only, and takes no file link.
            let odd_spelling = extension.is_some_and(|extension| extension != "rs");
            // A broken link, a link out of the repository, a FIFO or a
            // socket named like a source holds no source of this workspace.
            // Permission hiding an entry's own metadata (a directory that
            // lists but cannot be searched) is recorded, not passed over.
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    if !kind.is_symlink() && error.kind() == std::io::ErrorKind::PermissionDenied {
                        denied.insert(relative);
                    }
                    continue;
                }
            };
            if !metadata.is_file() || (kind.is_symlink() && !inside_root()) {
                continue;
            }
            // Asked only of a regular file: the header check opens it, and a
            // FIFO named like a source would block.
            if through_link || kind.is_symlink() {
                // A second name for a file the index holds adds no code.
                let indexed_target = std::fs::canonicalize(&path).is_ok_and(|target| {
                    target
                        .strip_prefix(&canonical_root)
                        .is_ok_and(|target| index.files.contains_key(target))
                });
                if indexed_target {
                    continue;
                }
            } else if !(odd_spelling
                || generated.is_generated_source(&relative)
                || in_mounted_ignored_dir(&relative))
            {
                continue;
            }
            // One file under several names is one text.
            let target = std::fs::canonicalize(&path);
            let Some(canonical) = permitted(target, &relative, &mut denied)? else {
                continue;
            };
            if let Some(&position) = read_files.get(&canonical) {
                let source = sources.get_mut(position).ok_or(Stop::Unreadable)?;
                source.paths.push(relative);
                continue;
            }
            text_bytes += metadata.len();
            if text_bytes > text_limit {
                return Err(Stop::Limit);
            }
            #[cfg(test)]
            let read = faults::check(&path)
                .and_then(|()| crate::bounded_input::read_repository_file_bytes(&path));
            #[cfg(not(test))]
            let read = crate::bounded_input::read_repository_file_bytes(&path);
            let Some(bytes) = permitted(read, &relative, &mut denied)? else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).into_owned();
            // The file may have grown since its size was read, and a lossy
            // reading can be longer than the bytes: charge what is kept.
            text_bytes =
                text_bytes.saturating_add((text.len() as u64).saturating_sub(metadata.len()));
            if text_bytes > text_limit {
                return Err(Stop::Limit);
            }
            read_files.insert(canonical, sources.len());
            sources.push(SkippedSource {
                paths: vec![relative],
                text: keep(text),
            });
        }
    }
    Ok(Walked { sources, denied })
}

/// Whether `relative` lies below a directory the workspace walk never enters
/// (`fixtures`, `node_modules`, `target`, ...) that itself sits below a
/// `src`, `tests`, `benches` or `examples` directory, where a `mod` can
/// mount it (`src/fixtures/mod.rs`). The same names higher up hold corpora
/// and dependencies, not modules.
fn in_mounted_ignored_dir(relative: &Path) -> bool {
    let mut in_source_tree = false;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            break;
        }
        let std::path::Component::Normal(name) = component else {
            continue;
        };
        let name = name.to_string_lossy();
        if in_source_tree && crate::analysis::workspace::is_ignored_dir_name(&name) {
            return true;
        }
        if matches!(name.as_ref(), "src" | "tests" | "benches" | "examples") {
            in_source_tree = true;
        }
    }
    false
}

/// Injected read failures and bounds, for states a test cannot make on disk
/// (root reads everything). Keyed by path, so parallel tests do not meet.
#[cfg(test)]
pub(crate) mod faults {
    use std::io::{Error, ErrorKind};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    static ERRORS: Mutex<Vec<(PathBuf, ErrorKind)>> = Mutex::new(Vec::new());
    static ENTRY_LIMITS: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

    /// Removes what was injected for one path when dropped.
    pub(crate) struct Injected(PathBuf);

    impl Drop for Injected {
        fn drop(&mut self) {
            ERRORS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(path, _)| *path != self.0);
            ENTRY_LIMITS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(path, _)| *path != self.0);
        }
    }

    /// The walk's listing or reading of `path` fails with `kind`.
    pub(crate) fn error(path: PathBuf, kind: ErrorKind) -> Injected {
        ERRORS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path.clone(), kind));
        Injected(path)
    }

    /// Walks of `root` stop past `limit` entries.
    pub(crate) fn entries(root: PathBuf, limit: usize) -> Injected {
        ENTRY_LIMITS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((root.clone(), limit));
        Injected(root)
    }

    pub(super) fn check(path: &Path) -> std::io::Result<()> {
        ERRORS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(failing, _)| failing == path)
            .map_or(Ok(()), |(_, kind)| Err(Error::from(*kind)))
    }

    pub(super) fn entry_limit(root: &Path) -> Option<usize> {
        ENTRY_LIMITS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(limited, _)| limited == root)
            .map(|(_, limit)| *limit)
    }
}

#[cfg(all(test, unix))]
mod tests;
