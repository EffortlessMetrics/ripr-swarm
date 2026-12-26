//! Select concrete package operands for optional raw Go transport from a bounded worktree.
//! No ambient workspace search, committed snapshot substitution or process execution.

use super::{Input, Ownership, PackageFacts, SnapshotError, hash_field, manifest, parent, resolve};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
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

/// Interface to the syntax and role producer. Package resolution supplies the
/// ordinary name before the adapter decides whether a source is selectable.
pub trait SourcePolicy {
    /// Identity of the parser and role policy used for this selection.
    fn generation(&self) -> &str;
    /// Identify the package identifier in these exact bytes. Path exclusions
    /// must be applied here so excluded declarations cannot supply ordinary names.
    fn header(&self, path: &str, bytes: &[u8]) -> SourceAdmission;
    /// Whether the adapter selects this source with the resolved ordinary name.
    /// A skipped/uncertain source withholds its directory from raw transport.
    fn selected(&self, path: &str, bytes: &[u8], ordinary_package: Option<&str>) -> bool;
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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
    /// Concrete selected root. Worktree discovery canonicalizes this path.
    pub root: PathBuf,
    /// Concrete selected module directory; this is the working directory.
    pub cwd: PathBuf,
    /// Exact GOWORK environment value: the literal "off" or an absolute go.work path.
    pub gowork: OsString,
    /// Explicit workspace members keyed by declared module path; each value is
    /// its selected-root-relative manifest. Empty in standalone mode.
    pub workspace_members: BTreeMap<String, String>,
    /// Budgets used for this selection.
    pub limits: Limits,
    /// Number of retained project and source files in the snapshot.
    pub input_files: usize,
    /// Consumed path, content and parser-generation bytes.
    pub input_bytes: usize,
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
#[cfg_attr(
    all(test, not(unix)),
    expect(
        dead_code,
        reason = "only the unix worktree inventory constructs the I/O variants"
    )
)]
pub enum SelectionError {
    /// The selected absolute root or a required file could not be read safely.
    Unavailable,
    /// Reading or opening a filesystem input failed. Root paths are not copied into telemetry.
    Io(std::io::ErrorKind),
    /// A filesystem entry name could not be represented in the portable inventory.
    PathEncoding {
        /// Offset of the first invalid UTF-8 byte.
        valid_up_to: usize,
    },
    /// A directory entry, retained path or project/source byte limit was exceeded.
    DiscoveryLimit,
    /// The selected manifest could not establish an unredirected module.
    Module,
    /// The explicit workspace or one of its members was unavailable or unsupported.
    Workspace,
    /// The shared package resolver refused the snapshot.
    Snapshot(SnapshotError),
    /// No eligible directory, or a zero package cap. Never run Go with no operands.
    NoPackages {
        /// Otherwise eligible directories excluded by a zero cap.
        omitted_packages: usize,
        /// Directories lacking the authority for a literal operand.
        limited_directories: Vec<String>,
    },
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
    limits: Limits,
    policy: &impl SourcePolicy,
) -> Result<Selection, SelectionError> {
    if !root.is_absolute() {
        return Err(SelectionError::Unavailable);
    }
    let root = root
        .canonicalize()
        .map_err(|error| SelectionError::Io(error.kind()))?;
    let files = inventory::read(&root, limits, policy.generation().len())?;
    select_snapshot(&root, &files, manifest_path, workspace, limits, policy)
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
    limits: Limits,
    policy: &impl SourcePolicy,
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
    let parser_generation = policy.generation();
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
            match policy.header(path, bytes) {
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
    let (gowork, workspace_members) = match workspace {
        Workspace::Off => (OsString::from("off"), BTreeMap::new()),
        Workspace::RootFile => (
            root.join("go.work").into_os_string(),
            workspace::members(
                files.get("go.work").map(Vec::as_slice),
                manifest_path,
                &facts,
            )?,
        ),
    };
    hash_field(&mut digest, facts.currentness.as_bytes());
    hash_field(&mut digest, manifest_path.as_bytes());
    digest.update([u8::from(workspace == Workspace::RootFile)]);
    digest.update((limits.packages as u64).to_be_bytes());
    let mut directories = BTreeMap::new();
    for (path, fact) in &facts.sources {
        if fact.manifest == Some(manifest_path) {
            let dir = parent(path);
            let bytes = files.get(*path).ok_or(SelectionError::Unavailable)?;
            let selected = policy.selected(path, bytes, fact.ordinary_package);
            digest.update([u8::from(selected)]);
            let literal = match &fact.ownership {
                Ownership::Module(id) => id
                    .directory
                    .is_none_or(|p| !p.contains("...") && !p.ends_with(".go")),
                _ => false,
            };
            directories
                .entry(dir)
                .and_modify(|valid| *valid &= literal && selected)
                .or_insert(literal && selected);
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
        return Err(SelectionError::NoPackages {
            omitted_packages,
            limited_directories,
        });
    }
    Ok(Selection {
        cwd: root.join(module_dir),
        root: root.to_owned(),
        gowork,
        workspace_members,
        limits,
        input_files: files.len(),
        input_bytes: limits.bytes - remaining,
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

/// The files whose movement changes the project graph (RIPR-SPEC-0414). A diff
/// touching one is disclosed; checksum files move no dependency version.
pub(crate) fn declares_project_graph(name: &str) -> bool {
    matches!(name, "go.mod" | "go.work")
}

/// Every non-source input the selector reads and digests.
fn is_project_file(name: &str) -> bool {
    declares_project_graph(name) || matches!(name, "go.sum" | "go.work.sum")
}

#[cfg(test)]
mod tests;
