use super::{Limits, Path, SelectionError};
use crate::analysis::workspace::is_ignored_dir_name;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
use std::{collections::BTreeMap, fs::File, io::Read};

/// Every non-source input the selector reads and digests.
fn is_project_file(name: &str) -> bool {
    matches!(name, "go.mod" | "go.work" | "go.sum" | "go.work.sum")
}

// Open each descendant relative to its already-open parent. Never follow a
// replaced directory or a symlink leaf. A replaced FIFO cannot block open.
pub(super) fn read(
    root: &Path,
    limits: Limits,
    generation_bytes: usize,
) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    let io_error =
        |errno: rustix::io::Errno| SelectionError::Io(std::io::Error::from(errno).kind());
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let root_fd = open(root, flags | OFlags::DIRECTORY, Mode::empty()).map_err(io_error)?;
    let mut stack = vec![(String::new(), Dir::new(root_fd).map_err(io_error)?)];
    let mut entries = limits.entries;
    let mut remaining = limits
        .bytes
        .checked_sub(generation_bytes)
        .ok_or(SelectionError::DiscoveryLimit)?;
    let mut files = BTreeMap::new();
    while let Some((directory, stream)) = stack.last_mut() {
        let Some(entry) = stream.read() else {
            stack.pop();
            continue;
        };
        let entry = entry.map_err(io_error)?;
        let name = entry
            .file_name()
            .to_str()
            .map_err(|error| SelectionError::PathEncoding {
                valid_up_to: error.valid_up_to(),
            })?;
        if matches!(name, "." | "..") {
            continue;
        }
        entries = entries
            .checked_sub(1)
            .ok_or(SelectionError::DiscoveryLimit)?;
        let parent = stream.fd().map_err(io_error)?;
        let kind = FileType::from_raw_mode(
            statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(io_error)?
                .st_mode,
        );
        if kind == FileType::Directory && is_ignored_dir_name(name) {
            continue;
        }
        let path = if directory.is_empty() {
            name.to_owned()
        } else {
            format!("{directory}/{name}")
        };
        if path.len() > 4096 {
            return Err(SelectionError::DiscoveryLimit);
        }
        let project = is_project_file(name);
        if kind == FileType::Directory && !project {
            let fd =
                openat(parent, name, flags | OFlags::DIRECTORY, Mode::empty()).map_err(io_error)?;
            stack.push((path, Dir::new(fd).map_err(io_error)?));
        } else if project || path.ends_with(".go") {
            if kind != FileType::RegularFile {
                return Err(SelectionError::Unavailable);
            }
            remaining = remaining
                .checked_sub(path.len())
                .ok_or(SelectionError::DiscoveryLimit)?;
            let fd = openat(parent, name, flags, Mode::empty()).map_err(io_error)?;
            let file = File::from(fd);
            if !file
                .metadata()
                .map_err(|error| SelectionError::Io(error.kind()))?
                .is_file()
            {
                return Err(SelectionError::Unavailable);
            }
            let mut bytes = Vec::new();
            file.take((remaining as u64).saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|error| SelectionError::Io(error.kind()))?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or(SelectionError::DiscoveryLimit)?;
            files.insert(path, bytes);
        }
    }
    Ok(files)
}
