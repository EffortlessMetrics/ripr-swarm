//! Exact on-disk spelling of a path, read from directory listings (#16385).
//!
//! Opening or stat-ing a path answers in the host's letter-case rules: on
//! Windows and on a default macOS volume `tests/helper.py` opens
//! `tests/Helper.py`, on Linux it does not. A probe of a *candidate* path,
//! one whose spelling comes from an import string, a module name or a config
//! target, therefore reads differently per platform, and the same checkout
//! produces different evidence. Directory listings carry each entry's real
//! spelling on every platform, so the decisions here read them instead.
//!
//! The tools ripr models agree: CPython's path finder matches module names
//! against the directory listing exactly on every platform (PEP 235, unless
//! `PYTHONCASEOK` is set), and `tsc` resolves `paths` targets against real
//! file names. A name present only in another letter case is not the name.
//!
//! Probes of names a tool creates itself (`.git`, `Cargo.toml`,
//! `CACHEDIR.TAG`) and of paths read from git or discovery, which already
//! carry their on-disk spelling, do not need this.
//!
//! The listing-cache types serve the TypeScript adapter and the leaf probes
//! serve the Python adapter, so each half compiles only with its language.

#[cfg(feature = "lang-typescript")]
use std::collections::{HashMap, HashSet};
#[cfg(feature = "lang-typescript")]
use std::path::Component;
use std::path::Path;
#[cfg(feature = "lang-typescript")]
use std::sync::Arc;

#[cfg(feature = "lang-typescript")]
/// How a root-relative path is spelled on disk.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) enum DiskSpelling {
    /// Every component is listed in exactly this spelling.
    Exact,
    /// Some component is listed only in another letter case.
    CaseVariant,
    /// Some component is listed in no letter case.
    Absent,
    /// A directory on the way could not be listed, or the path is not a
    /// plain relative path.
    Unknown,
}

#[cfg(feature = "lang-typescript")]
/// One directory's entry names.
#[derive(Debug, Default)]
pub(crate) struct DirNames {
    exact: HashSet<String>,
    /// Lowercased name → how many entries fold to it.
    lowered: HashMap<String, usize>,
}

#[cfg(feature = "lang-typescript")]
impl DirNames {
    /// Every entry name in the absolute directory `dir`, or `None` when any
    /// part of the listing fails.
    pub(crate) fn read(dir: &Path) -> Option<Self> {
        let mut names = Self::default();
        for entry in crate::analysis::committed_source::read_dir_at(dir).ok()? {
            let name = entry.ok()?.file_name().to_string_lossy().into_owned();
            *names.lowered.entry(name.to_lowercase()).or_default() += 1;
            names.exact.insert(name);
        }
        Some(names)
    }

    /// Whether `name` is listed in exactly this spelling. `None` when an
    /// entry differing only in letter case is listed, with or without it.
    pub(crate) fn spells(&self, name: &str) -> Option<bool> {
        let exact = self.exact.contains(name);
        let folded = self.folded_count(name);
        (folded == usize::from(exact)).then_some(exact)
    }

    /// Whether some entry is `name` in any letter case.
    pub(crate) fn lists_folded(&self, name: &str) -> bool {
        self.folded_count(name) > 0
    }

    /// Whether some entry's name, lowercased, satisfies `matches`.
    pub(crate) fn any_folded(&self, mut matches: impl FnMut(&str) -> bool) -> bool {
        self.lowered.keys().any(|name| matches(name))
    }

    fn folded_count(&self, name: &str) -> usize {
        self.lowered.get(&name.to_lowercase()).copied().unwrap_or(0)
    }
}

#[cfg(feature = "lang-typescript")]
/// The spelling of `relative` under `root`, listing each directory on the
/// way through `names_in` (absolute directory → its names), so a caller can
/// supply a cached listing.
pub(crate) fn spelling_with(
    root: &Path,
    relative: &Path,
    mut names_in: impl FnMut(&Path) -> Option<Arc<DirNames>>,
) -> DiskSpelling {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let name = match component {
            Component::CurDir => continue,
            Component::Normal(name) => name,
            _ => return DiskSpelling::Unknown,
        };
        let Some(names) = names_in(&current) else {
            return DiskSpelling::Unknown;
        };
        let name = name.to_string_lossy();
        if !names.exact.contains(name.as_ref()) {
            return if names.lists_folded(&name) {
                DiskSpelling::CaseVariant
            } else {
                DiskSpelling::Absent
            };
        }
        current.push(name.as_ref());
    }
    DiskSpelling::Exact
}

#[cfg(feature = "lang-python")]
/// Whether the last component of `path` is listed in its parent directory
/// under exactly its own spelling. Call it only after the host reported
/// `path` present: it answers `false` only when the listing proves no entry
/// carries that spelling (the host folded letter case to find it), and
/// `true` when the parent cannot be listed, so an unreadable directory keeps
/// the host's answer rather than inventing an absence.
///
/// Only the last component is read: callers probe one candidate name below
/// a directory whose spelling is already known.
pub(crate) fn leaf_listed_exactly(path: &Path) -> bool {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return true;
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let Ok(entries) = crate::analysis::committed_source::read_dir_at(parent) else {
        return true;
    };
    let mut readable = true;
    for entry in entries {
        match entry {
            Ok(entry) if entry.file_name() == name => return true,
            Ok(_) => {}
            Err(_) => readable = false,
        }
    }
    !readable
}

#[cfg(feature = "lang-python")]
/// Whether the analysed snapshot can hold what the disk holds at `path`: an
/// uncommitted file, or a directory of nothing else, shadows no import in a
/// committed-history run (#21936).
pub(crate) fn in_snapshot(path: &Path) -> bool {
    use crate::analysis::committed_source::{absent_at_head, directory_absent_at_head};
    !absent_at_head(path) && !directory_absent_at_head(path)
}

#[cfg(feature = "lang-python")]
/// [`Path::exists`] in the modeled tools' letter-case rules: a path present
/// only under another letter case does not exist.
pub(crate) fn exists_exactly(path: &Path) -> bool {
    crate::analysis::committed_source::exists_at(path) && leaf_listed_exactly(path)
}

#[cfg(feature = "lang-python")]
/// [`Path::is_file`] in the modeled tools' letter-case rules.
pub(crate) fn is_file_exactly(path: &Path) -> bool {
    crate::analysis::committed_source::is_file_at(path) && leaf_listed_exactly(path)
}

#[cfg(feature = "lang-python")]
/// [`Path::is_dir`] in the modeled tools' letter-case rules.
pub(crate) fn is_dir_exactly(path: &Path) -> bool {
    crate::analysis::committed_source::is_dir_at(path) && leaf_listed_exactly(path)
}

#[cfg(feature = "lang-python")]
/// [`std::fs::symlink_metadata`] in the modeled tools' letter-case rules: a
/// path present only under another letter case reads as
/// [`std::io::ErrorKind::NotFound`].
pub(crate) fn symlink_metadata_exactly(path: &Path) -> std::io::Result<std::fs::Metadata> {
    let metadata = std::fs::symlink_metadata(path)?;
    if in_snapshot(path) && leaf_listed_exactly(path) {
        Ok(metadata)
    } else {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }
}

#[cfg(test)]
mod tests;
