//! A place to run `cargo metadata` that holds what `HEAD` holds (#21936).
//!
//! Cargo reads manifests from the disk, so a committed-history run that
//! probes the working tree learns the targets and features of the user's
//! uncommitted `Cargo.toml`. When a file Cargo reads differs from `HEAD`, the
//! probe runs in a temporary copy instead: the committed manifests, lockfile,
//! configuration and toolchain files, plus an empty file for every committed
//! Rust source, since Cargo only asks whether a target's source exists.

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
    /// No file Cargo reads is known to differ from `HEAD`, or no
    /// committed-history run is active: probe the working tree.
    Worktree,
    /// Probe this copy, then [`HeadCargoRoot::relocate`] the answer.
    Head(Arc<HeadCargoRoot>),
    /// The working tree differs and `HEAD` cannot be laid out here. A probe of
    /// the working tree may answer for another manifest.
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
    /// Whether a manifest or another Cargo file is uncommitted. When none is,
    /// a refusal in the copy is about the copy's place, not the commit.
    pub(crate) manifests_differ: bool,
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
    /// Whether a file `cargo metadata` reads differs from `HEAD`, or a source
    /// it could take for a target was added or removed.
    fn cargo_layout_differs(&self) -> bool {
        self.manifests_differ()
            || (self.entries.iter()).any(|(path, content)| {
                path.ends_with(".rs") && (content.is_none() || !self.root.join(path).exists())
            })
            || (self.ignored.files.iter()).any(|path| path.ends_with(".rs"))
            || (self.ignored.links.iter())
                .any(|path| path.ends_with(".rs") || self.root.join(path).is_dir())
            || (self.uncommitted_directories()).any(|path| {
                path.split('/')
                    .any(|part| matches!(part, "src" | "tests" | "examples" | "benches"))
            })
            || member_glob_meets_a_new_directory(&self.root, |key| self.holds_files_in(key))
    }

    fn manifests_differ(&self) -> bool {
        (self.entries.keys())
            .chain(&self.ignored.files)
            .any(|path| cargo_reads(path))
            || (self.uncommitted_directories()).any(|path| {
                path.split('/').any(|part| part == ".cargo")
                    || self.root.join(path).join("Cargo.toml").exists()
            })
    }

    fn uncommitted_directories(&self) -> impl Iterator<Item = &String> {
        (self.ignored.directories.iter()).chain(&self.ignored.nested_repositories)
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
    let manifest = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml"))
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
        if pattern.contains("**") {
            return true;
        }
        let mut matched = vec![PathBuf::new()];
        for part in pattern.split('/').filter(|part| *part != ".") {
            if !part.contains(['*', '?', '[']) {
                matched.iter_mut().for_each(|path| path.push(part));
                continue;
            }
            // Every directory counts as a match: one too many costs a copy. Git
            // reports a new link, and following one here could loop.
            matched = (matched.iter())
                .filter_map(|path| Some((path, std::fs::read_dir(root.join(path)).ok()?)))
                .flat_map(|(path, entries)| {
                    (entries.flatten())
                        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                        .map(|entry| path.join(entry.file_name()))
                })
                .collect();
        }
        (matched.iter())
            .filter(|path| root.join(path).is_dir())
            .any(|path| !normalized_key(path).is_some_and(|key| at_head(&key)))
    })
}

/// Whether the committed text of a Cargo file sends Cargo to a file the copy
/// lacks: a path that leaves the root or names it in full, or an included
/// configuration.
fn needs_more_than_the_copy(root: &Path, path: &str, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let includes = path.contains(".cargo/")
        && (text.parse::<toml::Table>()).is_ok_and(|table| table.contains_key("include"));
    // Paths in a configuration start beside its `.cargo` directory.
    let base = path.replace(".cargo/", "");
    includes
        || text.split(['"', '\'']).any(|value| {
            (value.split('/').any(|part| part == "..") && !stays_inside(&base, value))
                || Path::new(value).starts_with(root)
        })
}

fn cargo_reads(path: &str) -> bool {
    super::cargo_authority_input(path.as_bytes()) || super::cargo_lock_input(path.as_bytes())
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
            if cargo_reads(path) || path.ends_with(".rs") {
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
    if governed_from_above(root, &contents)
        || (contents.iter()).any(|(path, bytes)| needs_more_than_the_copy(root, path, bytes))
    {
        return None;
    }

    let owned = private_directory()?;
    // Cargo's search for an enclosing workspace stops at `target/package`, so
    // a manifest above the temporary directory cannot claim the copy.
    let path = owned.join("target").join("package").join("root");
    let copy = HeadCargoRoot {
        path,
        owned,
        analysed: crate::analysis::plain_drive_verbatim_path(root, cfg!(windows)),
        manifests_differ: overlay.manifests_differ(),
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

/// Create a directory for the copy that no other user can put Cargo settings
/// above: Cargo obeys a `.cargo/config.toml` in any parent directory, and that
/// file can name a program to run. `/tmp` is open to every user.
fn private_directory() -> Option<PathBuf> {
    let cargo_home = (home::cargo_home().ok()).and_then(|path| path.canonicalize().ok());
    let name = format!(
        "ripr-head-cargo-{}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
        (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
            .map_or(0, |elapsed| elapsed.as_nanos())
    );
    let caches = home::home_dir().map(|home| home.join(".cache"));
    if let Some(caches) = caches.as_ref().filter(|path| path.is_absolute()) {
        let _ = std::fs::create_dir(caches);
    }
    [Some(std::env::temp_dir()), caches]
        .into_iter()
        .flatten()
        .filter_map(|base| base.canonicalize().ok())
        .find_map(|base| {
            let owned =
                crate::analysis::plain_drive_verbatim_path(&base, cfg!(windows)).join(&name);
            // This refuses a name that already exists, planted or not.
            create_private(&owned).ok()?;
            let safe = base.ancestors().all(|above| {
                let settings = above.join(".cargo");
                let own_home = cargo_home.as_ref() == Some(&settings);
                let absent = |file: PathBuf| file.symlink_metadata().is_err();
                closed_to_others(above, &owned)
                    && absent(above.join("rust-toolchain.toml"))
                    && absent(above.join("rust-toolchain"))
                    && (own_home
                        || absent(settings.join("config.toml")) && absent(settings.join("config")))
            });
            if !safe {
                let _ = std::fs::remove_dir(&owned);
            }
            safe.then_some(owned)
        })
}

#[cfg(unix)]
fn create_private(directory: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(directory)
}

/// Whether only the owner of `owned`, a directory just created here, or root
/// can add files to `directory`.
#[cfg(unix)]
fn closed_to_others(directory: &Path, owned: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(found), Ok(mine)) = (std::fs::metadata(directory), std::fs::metadata(owned)) else {
        return false;
    };
    (found.uid() == 0 || found.uid() == mine.uid()) && found.mode() & 0o022 == 0
}

/// The temporary directory is the user's own here.
#[cfg(not(unix))]
fn create_private(directory: &Path) -> std::io::Result<()> {
    std::fs::create_dir(directory)
}

#[cfg(not(unix))]
fn closed_to_others(_directory: &Path, _owned: &Path) -> bool {
    true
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
