//! Writes that stay inside a workspace root even when a directory on the way
//! is swapped for a link after the containment check (#6688, CWE-367).
//!
//! [`super::ensure_path_within_root`] judges a path by name, and a later
//! write reopens that name, so a parent directory replaced by a link between
//! the two lands the write outside the root. On Unix, [`ContainedFile::open`]
//! opens the root once and reaches the destination's parent one component at
//! a time with `openat(O_NOFOLLOW | O_DIRECTORY)`, then reads, stages,
//! renames and links relative to that directory handle. A link swapped in
//! afterwards is never followed: a swap before the walk refuses, and a swap
//! after it leaves the handle on the directory that was checked.
//!
//! Non-claim: other platforms keep the path-based check-then-write of
//! [`super::ensure_path_within_root`]; Rust's standard library has no
//! descriptor-relative file API there, and the crate forbids `unsafe`.

#[cfg(unix)]
use std::path::Component;
use std::path::{Path, PathBuf};

/// One destination file whose parent directory has been opened inside the
/// workspace root.
pub(crate) struct ContainedFile {
    /// Root-relative spelling, for messages.
    display: PathBuf,
    #[cfg(unix)]
    name: std::ffi::OsString,
    #[cfg(unix)]
    parent: std::os::fd::OwnedFd,
    #[cfg(not(unix))]
    path: PathBuf,
}

impl ContainedFile {
    /// Check that `relative` stays inside `root` and open its parent
    /// directory, creating missing directories when `create_parents` is set.
    /// `what` names the artifact in refusals.
    pub(crate) fn open(
        root: &Path,
        relative: &Path,
        create_parents: bool,
        what: &str,
    ) -> Result<Self, String> {
        let path = root.join(relative);
        super::ensure_path_within_root(root, &path, what)?;
        let name = path.file_name().map(ToOwned::to_owned).ok_or_else(|| {
            format!(
                "refusing to write {what}: {} has no file name; pass a file path",
                relative.display()
            )
        })?;
        #[cfg(unix)]
        {
            let parent = unix::open_parent(root, &path, create_parents, what)?;
            Ok(Self {
                display: relative.to_path_buf(),
                name,
                parent,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = name;
            if create_parents && let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| {
                    format!(
                        "failed to create {}: {error}; check permissions on that path, then rerun",
                        parent.display()
                    )
                })?;
            }
            Ok(Self {
                display: relative.to_path_buf(),
                path,
            })
        }
    }

    /// Root-relative spelling of the destination.
    pub(crate) fn display(&self) -> std::path::Display<'_> {
        self.display.display()
    }

    /// Read the destination as UTF-8. On Unix a link at the destination is
    /// refused rather than followed.
    pub(crate) fn read_to_string(&self) -> std::io::Result<String> {
        #[cfg(unix)]
        {
            unix::read_to_string(&self.parent, &self.name)
        }
        #[cfg(not(unix))]
        {
            std::fs::read_to_string(&self.path)
        }
    }

    /// Atomically replace the destination with `bytes` through a fsynced
    /// staging file in the same directory.
    pub(crate) fn replace(&self, bytes: &[u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            unix::publish(&self.parent, &self.name, bytes, unix::Publish::Replace)
        }
        #[cfg(not(unix))]
        {
            super::replace_streamed(&self.path, |file| std::io::Write::write_all(file, bytes))
        }
    }

    /// Publish `bytes` only when nothing is at the destination yet; an entry
    /// that appeared meanwhile fails with `AlreadyExists`.
    pub(crate) fn create_new(&self, bytes: &[u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            unix::publish(&self.parent, &self.name, bytes, unix::Publish::NoReplace)
        }
        #[cfg(not(unix))]
        {
            super::create_new(&self.path, bytes).map_err(|error| match error {
                super::CreateNewError::Staging(error) | super::CreateNewError::Link(error) => error,
            })
        }
    }
}

/// The directory components that lead from `canonical_root` to `dir`: the
/// existing part as it resolves (so an in-workspace alias is walked through
/// its real directory), then any components that do not exist yet.
#[cfg(unix)]
fn components_below_root(
    canonical_root: &Path,
    dir: &Path,
) -> std::io::Result<Vec<std::ffi::OsString>> {
    let mut missing = Vec::new();
    let mut existing = dir;
    let resolved = loop {
        match existing.canonicalize() {
            Ok(resolved) => break resolved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return Err(error);
                };
                missing.push(name.to_owned());
                existing = parent;
            }
            Err(error) => return Err(error),
        }
    };
    let below = resolved.strip_prefix(canonical_root).map_err(|error| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("the destination directory resolves outside the workspace ({error})"),
        )
    })?;
    let mut components = Vec::new();
    for component in below.components().chain(
        missing
            .iter()
            .rev()
            .map(|name| Component::Normal(name.as_os_str())),
    ) {
        match component {
            Component::Normal(name) => components.push(name.to_owned()),
            Component::CurDir => {}
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the destination directory has a component that is not a plain name",
                ));
            }
        }
    }
    Ok(components)
}

#[cfg(unix)]
mod unix {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags};
    use std::ffi::OsStr;
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::Path;

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    pub(super) fn open_parent(
        root: &Path,
        path: &Path,
        create_parents: bool,
        what: &str,
    ) -> Result<OwnedFd, String> {
        let refuse = |error: std::io::Error| {
            format!(
                "refusing to write {what}: {} cannot be opened inside the workspace ({error}). \
                 A directory on the way is missing, or was replaced by a link while ripr was \
                 writing; check the path and rerun once the workspace is stable",
                path.display()
            )
        };
        let canonical_root = root.canonicalize().map_err(refuse)?;
        let dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(root);
        let components = super::components_below_root(&canonical_root, dir).map_err(refuse)?;
        // The root itself is the caller's explicit choice and may be a link;
        // everything below it is reached without following one.
        let root_fd = rustix::fs::open(
            &canonical_root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|errno| refuse(errno.into()))?;
        open_beneath(root_fd, &components, create_parents).map_err(refuse)
    }

    /// Walk `components` from `start` without following a link; with
    /// `create`, make each missing directory first.
    pub(super) fn open_beneath(
        start: OwnedFd,
        components: &[std::ffi::OsString],
        create: bool,
    ) -> std::io::Result<OwnedFd> {
        let mut dir = start;
        for name in components {
            let opened = match rustix::fs::openat(&dir, name.as_os_str(), DIR_FLAGS, Mode::empty())
            {
                Err(rustix::io::Errno::NOENT) if create => {
                    match rustix::fs::mkdirat(&dir, name.as_os_str(), Mode::from_raw_mode(0o777)) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(errno) => return Err(errno.into()),
                    }
                    rustix::fs::openat(&dir, name.as_os_str(), DIR_FLAGS, Mode::empty())
                }
                other => other,
            };
            dir = opened.map_err(std::io::Error::from)?;
        }
        Ok(dir)
    }

    pub(super) fn read_to_string(parent: &OwnedFd, name: &OsStr) -> std::io::Result<String> {
        let fd = rustix::fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut text = String::new();
        std::fs::File::from(fd).read_to_string(&mut text)?;
        Ok(text)
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) enum Publish {
        Replace,
        NoReplace,
    }

    pub(super) fn publish(
        parent: &OwnedFd,
        name: &OsStr,
        bytes: &[u8],
        publish: Publish,
    ) -> std::io::Result<()> {
        let existing = match rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Some(stat),
            Err(rustix::io::Errno::NOENT) => None,
            Err(errno) => return Err(errno.into()),
        };
        if publish == Publish::Replace
            && let Some(stat) = &existing
        {
            let kind = FileType::from_raw_mode(stat.st_mode);
            if !matches!(
                kind,
                FileType::RegularFile | FileType::Directory | FileType::Symlink
            ) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the destination is a device, FIFO or socket, not a regular file",
                ));
            }
        }
        let staging = super::super::staging_file_name();
        let tmp_name = staging.as_str();
        let tmp_fd = rustix::fs::openat(
            parent,
            tmp_name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        )?;
        let mut file = std::fs::File::from(tmp_fd);
        let result = (move || {
            // Carry over an existing file's mode; a link at the destination is
            // replaced, never followed, so its target's mode is not consulted.
            if publish == Publish::Replace
                && let Some(stat) = &existing
                && FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            {
                rustix::fs::fchmod(&file, Mode::from_raw_mode(stat.st_mode & 0o7777))?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            match publish {
                Publish::Replace => {
                    rustix::fs::renameat(parent, tmp_name, parent, name)?;
                }
                Publish::NoReplace => {
                    rustix::fs::linkat(parent, tmp_name, parent, name, AtFlags::empty())?;
                    let _ = rustix::fs::unlinkat(parent, tmp_name, AtFlags::empty());
                }
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = rustix::fs::unlinkat(parent, tmp_name, AtFlags::empty());
        }
        result
    }
}

#[cfg(all(test, unix))]
mod tests;
