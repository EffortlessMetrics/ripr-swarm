//! A place to run `cargo metadata` that holds what `HEAD` holds (#21936).
//!
//! Cargo reads manifests from the disk, so a committed-history run that
//! probes the working tree learns the targets and features of the user's
//! uncommitted `Cargo.toml`. When a file Cargo reads differs from `HEAD`, the
//! probe runs in a temporary copy instead: the committed manifests, lockfile,
//! configuration and toolchain files, plus an empty file for every committed
//! Rust source Cargo could discover as a target. Cargo only asks whether
//! those sources exist, so their content is not copied.

use super::{CommittedSourceOverlay, git_bytes, is_regular_file_mode, normalized_key};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// More files than this leaves the committed layout unknown.
const MAX_FILES: usize = 20_000;

/// Each committed link costs one read of its target; more than this leaves
/// the committed layout unknown.
const MAX_LINKS: usize = 64;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Where a `cargo metadata` probe for one analysis root runs.
pub(crate) enum CargoMetadataRoot {
    /// Every file Cargo reads matches `HEAD`, or no committed-history run is
    /// active: probe the working tree.
    Worktree,
    /// Probe this copy, then [`HeadCargoRoot::relocate`] the answer.
    Head(Arc<HeadCargoRoot>),
    /// The working tree differs and `HEAD` cannot be laid out here. A probe
    /// would answer for another manifest, so there is no metadata.
    Unknown,
}

/// A temporary copy of the committed Cargo inputs, removed on drop.
#[derive(Debug)]
pub(crate) struct HeadCargoRoot {
    /// The directory created for this copy and removed with it.
    owned: PathBuf,
    /// The package or workspace root inside `owned`.
    path: PathBuf,
    /// The analysis root the copy stands for, in the spelling Cargo reports.
    analysed: PathBuf,
}

impl Drop for HeadCargoRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.owned);
    }
}

impl HeadCargoRoot {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Rename every path below the copy in a `cargo metadata` document to the
    /// analysis root it stands for.
    pub(crate) fn relocate(&self, value: &mut serde_json::Value) {
        let (Some(from), Some(to)) = (self.path.to_str(), self.analysed.to_str()) else {
            return;
        };
        relocate(value, from, to);
    }
}

fn relocate(value: &mut serde_json::Value, from: &str, to: &str) {
    match value {
        serde_json::Value::String(text) => {
            if text.contains(from) {
                *text = text.replace(from, to);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                relocate(item, from, to);
            }
        }
        serde_json::Value::Object(fields) => {
            for field in fields.values_mut() {
                relocate(field, from, to);
            }
        }
        _ => {}
    }
}

/// Where to run `cargo metadata` for `root` under the installed overlay.
pub(crate) fn cargo_metadata_root(root: &Path) -> CargoMetadataRoot {
    let Some(overlay) = super::current_overlay().filter(|overlay| overlay.serves(root)) else {
        return CargoMetadataRoot::Worktree;
    };
    if !overlay.cargo_layout_differs() {
        return CargoMetadataRoot::Worktree;
    }
    overlay
        .head_cargo_root
        .get_or_init(|| build(&overlay).map(Arc::new))
        .clone()
        .map_or(CargoMetadataRoot::Unknown, CargoMetadataRoot::Head)
}

impl CommittedSourceOverlay {
    /// Whether a file `cargo metadata` reads, or a source it could discover
    /// as a target, differs between the working tree and `HEAD`.
    fn cargo_layout_differs(&self) -> bool {
        self.entries.iter().any(|(path, content)| {
            cargo_reads(path)
                || (discoverable_source(path)
                    && (content.is_none() || !self.root.join(path).exists()))
        }) || self.ignored.files.iter().any(|path| cargo_reads(path))
            || member_glob_meets_a_new_directory(&self.root, |key| self.holds_files_in(key))
    }
}

/// Whether a `members` glob matches a directory `HEAD` does not hold. Cargo
/// refuses the whole workspace over one with no manifest, even an empty one,
/// which Git never reports. An edited root manifest is not asked: it moves the
/// probe to the copy by itself.
pub(super) fn member_glob_meets_a_new_directory(
    root: &Path,
    at_head: impl Fn(&str) -> bool,
) -> bool {
    let manifest = std::fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok());
    let members = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("workspace")?.get("members")?.as_array());
    members.into_iter().flatten().any(|member| {
        let pattern = member.as_str().unwrap_or_default();
        if !pattern.contains(['*', '?', '[']) {
            return false;
        }
        // Only a glob in the last part gets a precise answer.
        let parent = pattern.rsplit_once('/').map_or("", |(parent, _)| parent);
        let parent = parent.trim_start_matches("./");
        let Ok(entries) = std::fs::read_dir(root.join(parent)) else {
            return true;
        };
        entries.flatten().any(|entry| {
            let key = Path::new(parent).join(entry.file_name());
            entry.file_name() != ".git"
                && entry.path().is_dir()
                && !normalized_key(&key).is_some_and(|key| at_head(&key))
        })
    })
}

fn cargo_reads(path: &str) -> bool {
    super::cargo_authority_input(path.as_bytes()) || super::cargo_lock_input(path.as_bytes())
}

/// Whether some package's target discovery could look for this source:
/// `build.rs`, `src/*.rs`, `src/bin/**`, and one or two levels below `tests/`,
/// `examples/` and `benches/`. The package may sit in any directory.
fn discoverable_source(path: &str) -> bool {
    let Some((directory, name)) = path.rsplit_once('/') else {
        return path.ends_with(".rs");
    };
    if !name.ends_with(".rs") {
        return false;
    }
    if name == "build.rs" || directory == "src" || directory.ends_with("/src") {
        return true;
    }
    let mut parents = directory.rsplit('/');
    let near = [parents.next(), parents.next()];
    near.iter()
        .flatten()
        .any(|parent| matches!(*parent, "bin" | "tests" | "examples" | "benches"))
}

fn build(overlay: &CommittedSourceOverlay) -> Option<HeadCargoRoot> {
    let root = overlay.canonical_root.as_deref()?;
    let mut files = BTreeSet::new();
    let mut links = Vec::new();
    let listing = git_bytes(&overlay.root, &["ls-tree", "-r", "-z", "HEAD"], None).ok()?;
    for record in listing.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
        let tab = record.iter().position(|byte| *byte == b'\t')?;
        let mut meta = std::str::from_utf8(&record[..tab]).ok()?.split(' ');
        let mode = meta.next()?;
        let object = meta.nth(1)?;
        let Ok(path) = std::str::from_utf8(&record[tab + 1..]) else {
            continue;
        };
        if is_regular_file_mode(mode) {
            if cargo_reads(path) || discoverable_source(path) {
                files.insert(path.to_string());
            }
        } else if cargo_reads(path) || path.ends_with(".rs") {
            // Neither Cargo nor this copy knows what such a link resolves to.
            return None;
        } else if mode == LINK_MODE {
            links.push((path.to_string(), object.to_string()));
        } else if std::fs::metadata(root.join(path)).is_ok_and(|target| target.is_dir()) {
            // A submodule can bring in manifests or sources this copy would
            // silently lack.
            return None;
        }
        if files.len() > MAX_FILES {
            return None;
        }
    }
    if !files.contains("Cargo.toml") || links.len() > MAX_LINKS {
        return None;
    }
    let links = links
        .into_iter()
        .map(|(path, object)| {
            let target = git_bytes(&overlay.root, &["cat-file", "blob", &object], None).ok()?;
            Some((path, String::from_utf8(target).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut contents = files
        .into_iter()
        .map(|path| {
            let bytes = if cargo_reads(&path) {
                committed_bytes(overlay, root, &path)?
            } else {
                Vec::new()
            };
            Some((path, bytes))
        })
        .collect::<Option<Vec<_>>>()?;
    if !contents.iter().any(|(path, _)| path == "Cargo.lock")
        && !overlay.entries.contains_key("Cargo.lock")
        && let Ok(bytes) =
            crate::bounded_input::read_repository_file_bytes(&root.join("Cargo.lock"))
    {
        // A gitignored lockfile is a build input the commit says nothing
        // about, and every other reader uses the one on disk.
        contents.push(("Cargo.lock".to_string(), bytes));
    }
    if governed_from_above(root, &contents) {
        return None;
    }

    let temporary = std::env::temp_dir().canonicalize().ok()?;
    let owned =
        crate::analysis::plain_drive_verbatim_path(&temporary, cfg!(windows)).join(format!(
            "ripr-head-cargo-{}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
    // `create_dir` refuses a name that already exists, planted or not.
    std::fs::create_dir(&owned).ok()?;
    // Cargo's search for an enclosing workspace stops at `target/package`, so
    // a manifest above the temporary directory cannot claim the copy.
    let path = owned.join("target").join("package").join("root");
    let copy = HeadCargoRoot {
        path,
        owned,
        analysed: crate::analysis::plain_drive_verbatim_path(root, cfg!(windows)),
    };
    for (relative, bytes) in contents {
        // A tree entry never climbs, but nothing here should rest on that.
        let target = copy.path.join(normalized_key(Path::new(&relative))?);
        std::fs::create_dir_all(target.parent()?).ok()?;
        std::fs::write(target, bytes).ok()?;
    }
    for (relative, target) in links {
        if !stays_inside(&relative, &target) {
            // A link out of the tree matters only when it leads to a directory
            // a member or target path could go through.
            if std::fs::metadata(root.join(&relative)).is_ok_and(|target| target.is_dir()) {
                return None;
            }
            continue;
        }
        let link = copy.path.join(normalized_key(Path::new(&relative))?);
        std::fs::create_dir_all(link.parent()?).ok()?;
        make_link(&target, &link)?;
    }
    // The committed toolchain file may point Cargo at a binary of its own.
    if crate::config::repository_toolchain_path_pin(&copy.path).is_some() {
        return None;
    }
    Some(copy)
}

/// The tree mode of a symbolic link.
const LINK_MODE: &str = "120000";

/// Whether the link at `path` names something below the root without leaving
/// it on the way.
fn stays_inside(path: &str, target: &str) -> bool {
    let mut depth = path.matches('/').count();
    for part in target.split('/') {
        match part {
            ".." if depth == 0 => return false,
            ".." => depth -= 1,
            "" | "." => {}
            _ => depth += 1,
        }
    }
    !target.starts_with('/')
}

#[cfg(unix)]
fn make_link(target: &str, link: &Path) -> Option<()> {
    std::os::unix::fs::symlink(target, link).ok()
}

/// Creating a link needs a privilege here, so a tree with one stays unknown.
#[cfg(not(unix))]
fn make_link(_target: &str, _link: &Path) -> Option<()> {
    None
}

fn committed_bytes(overlay: &CommittedSourceOverlay, root: &Path, path: &str) -> Option<Vec<u8>> {
    match overlay.entries.get(path) {
        Some(bytes) => bytes.clone(),
        None => crate::bounded_input::read_repository_file_bytes(&root.join(path)).ok(),
    }
}

/// Whether a directory above the analysis root may own its workspace. The
/// overlay knows nothing above the root, so the copy could not hold it.
fn governed_from_above(root: &Path, contents: &[(String, Vec<u8>)]) -> bool {
    let owns_workspace = contents
        .iter()
        .find(|(path, _)| path == "Cargo.toml")
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|manifest| manifest.contains_key("workspace"));
    !owns_workspace
        && root
            .ancestors()
            .skip(1)
            .any(|above| above.join("Cargo.toml").exists())
}
