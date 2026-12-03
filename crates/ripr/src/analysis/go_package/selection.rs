//! Select concrete package operands for optional raw Go transport from a bounded worktree.
//! No ambient workspace search, committed snapshot substitution or process execution.

use super::{Input, Ownership, PackageFacts, SnapshotError, hash_field, manifest, parent, resolve};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod inventory;
mod workspace;

/// The source producer supplies a parser-derived package identifier span or
/// explicitly excludes the file. An admitted source with no span stays limited.
pub enum SourceAdmission {
    /// Retain the parser's half-open byte span into these exact bytes.
    Parsed(Option<std::ops::Range<usize>>),
    /// The adapter's role policy excluded this file from package ownership.
    Excluded,
}

/// Explicit Go workspace policy within the selected worktree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Workspace {
    /// The transport must set GOWORK=off.
    Off,
    /// Select exactly the regular go.work at the selected root.
    RootFile,
}

/// Inclusive limits on enumerated directory entries, input bytes (including
/// retained paths and parser generation), and selected package directories.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Includes irrelevant entries and directories before pruning.
    pub entries: usize,
    /// Aggregate bytes for retained project/source paths and their contents.
    pub bytes: usize,
    /// Maximum literal directory operands in one selection.
    pub packages: usize,
}

/// A bounded raw transport input. Recompute and compare before using it for
/// a live worktree. The digest describes selection, not tool output or build context.
#[derive(Debug, Eq, PartialEq)]
pub struct Selection {
    /// Concrete selected root after canonicalization.
    pub root: PathBuf,
    /// Concrete selected module directory; this is the working directory.
    pub cwd: PathBuf,
    /// Explicit GOWORK file. None requires the literal environment value "off".
    pub gowork: Option<PathBuf>,
    /// Declared portable module path.
    pub module: String,
    /// Selected-root-relative manifest path.
    pub manifest: String,
    /// Literal, sorted package operands, relative to cwd. Never empty.
    pub packages: Vec<String>,
    /// Eligible package directories omitted by the package cap.
    pub omitted_packages: usize,
    /// Selected-module directories withheld because a source lacks authority
    /// or cannot be addressed by a literal Go package operand.
    pub limited_directories: Vec<String>,
    /// Portable digest including selection policy, source and project bytes.
    pub currentness: String,
}

/// No runnable selection was produced.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SelectionError {
    /// The selected absolute root or a required file could not be read safely.
    Unavailable,
    /// A directory entry, retained path or project/source byte limit was exceeded.
    DiscoveryLimit,
    /// The selected manifest could not establish an unredirected module.
    Module,
    /// The explicit workspace or one of its members was unavailable or unsupported.
    Workspace,
    /// The shared package resolver refused the snapshot.
    Snapshot(SnapshotError),
    /// No eligible directory, or a zero package cap. Never run Go with no operands.
    NoPackages,
}

/// Discover one worktree and select packages from the named root-relative
/// manifest. The source producer supplies its parser range or exclusion. All
/// discovered Go bytes, including excluded bytes, participate in currentness.
/// Inspect a stable worktree. This observation grants no process or cache authority.
#[cfg(unix)]
pub fn select_worktree(
    root: &Path,
    manifest_path: &str,
    workspace: Workspace,
    parser_generation: &str,
    limits: Limits,
    source_input: impl Fn(&str, &[u8]) -> SourceAdmission,
) -> Result<Selection, SelectionError> {
    if !root.is_absolute() {
        return Err(SelectionError::Unavailable);
    }
    let root = root
        .canonicalize()
        .map_err(|_| SelectionError::Unavailable)?;
    let files = inventory::read(&root, limits, parser_generation.len())?;
    select_snapshot(
        &root,
        &files,
        manifest_path,
        workspace,
        parser_generation,
        limits,
        source_input,
    )
}

/// Select from a complete repository-provided inventory of Go source and
/// project files (go.mod, go.sum, go.work, go.work.sum). Paths are normalized
/// relative to the supplied concrete root. For committed input the caller must
/// materialize and verify the same snapshot before passing a cwd to a live tool.
pub fn select_snapshot(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    manifest_path: &str,
    workspace: Workspace,
    parser_generation: &str,
    limits: Limits,
    source_input: impl Fn(&str, &[u8]) -> SourceAdmission,
) -> Result<Selection, SelectionError> {
    if !root.is_absolute()
        || root
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(SelectionError::Unavailable);
    }
    if files.len() > limits.entries {
        return Err(SelectionError::DiscoveryLimit);
    }
    let mut remaining = limits
        .bytes
        .checked_sub(parser_generation.len())
        .ok_or(SelectionError::DiscoveryLimit)?;
    let mut inputs = BTreeMap::new();
    let mut digest = Sha256::new();
    digest.update(b"ripr.go-list-selection.v1\0");
    for (path, bytes) in files {
        remaining = remaining
            .checked_sub(path.len())
            .and_then(|left| left.checked_sub(bytes.len()))
            .ok_or(SelectionError::DiscoveryLimit)?;
        hash_field(&mut digest, path.as_bytes());
        hash_field(&mut digest, bytes);
        let input = if path.ends_with(".go") {
            match source_input(path, bytes) {
                SourceAdmission::Parsed(span) => Input::Source(bytes, span),
                SourceAdmission::Excluded => Input::File(Some(bytes)),
            }
        } else {
            Input::File(Some(bytes))
        };
        inputs.insert(path.as_str(), input);
    }
    let facts = resolve(&inputs, parser_generation, limits.entries, limits.bytes)
        .map_err(SelectionError::Snapshot)?;
    let module = usable_module(&facts, manifest_path).ok_or(SelectionError::Module)?;
    let gowork = match workspace {
        Workspace::Off => None,
        Workspace::RootFile => {
            workspace::check(
                files.get("go.work").map(Vec::as_slice),
                manifest_path,
                &facts,
            )?;
            Some(root.join("go.work"))
        }
    };
    hash_field(&mut digest, facts.currentness.as_bytes());
    hash_field(&mut digest, manifest_path.as_bytes());
    digest.update([u8::from(gowork.is_some())]);
    digest.update((limits.packages as u64).to_be_bytes());
    let mut directories = BTreeMap::new();
    for (path, fact) in &facts.sources {
        if fact.manifest == Some(manifest_path) {
            let dir = parent(path);
            let literal = match &fact.ownership {
                Ownership::Module(id) => id
                    .directory
                    .is_none_or(|p| !p.contains("...") && !p.ends_with(".go")),
                _ => false,
            };
            directories
                .entry(dir)
                .and_modify(|valid| *valid &= literal)
                .or_insert(literal);
        }
    }
    let mut packages = Vec::new();
    let mut limited_directories = Vec::new();
    let mut omitted_packages = 0;
    let module_dir = parent(manifest_path);
    for (dir, valid) in directories {
        if !valid {
            limited_directories.push(dir.to_owned());
        } else if packages.len() == limits.packages {
            omitted_packages += 1;
        } else if dir == module_dir {
            packages.push(".".to_owned());
        } else {
            let relative = dir
                .strip_prefix(module_dir)
                .ok_or(SelectionError::Module)?
                .trim_start_matches('/');
            packages.push(format!("./{relative}"));
        }
    }
    if packages.is_empty() {
        return Err(SelectionError::NoPackages);
    }
    Ok(Selection {
        cwd: root.join(module_dir),
        root: root.to_owned(),
        gowork,
        module: module.to_owned(),
        manifest: manifest_path.to_owned(),
        packages,
        limited_directories,
        omitted_packages,
        currentness: format!("sha256:{:x}", digest.finalize()),
    })
}

fn usable_module<'a>(facts: &PackageFacts<'a>, path: &str) -> Option<&'a str> {
    let module = facts.modules.get(path)?.as_ref().ok()?;
    module
        .unresolved_replacements
        .is_empty()
        .then_some(module.path)
}

pub(crate) fn is_project_file(name: &str) -> bool {
    matches!(name, "go.mod" | "go.sum" | "go.work" | "go.work.sum")
}
