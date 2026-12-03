use super::{Limits, Path, SelectionError, is_project_file};
use crate::analysis::workspace::is_ignored_dir_name;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
use std::{collections::BTreeMap, fs::File, io::Read};

// Open each descendant relative to its already-open parent. Never follow a
// replaced directory or a symlink leaf. A replaced FIFO cannot block open.
pub(super) fn read(
    root: &Path,
    limits: Limits,
    generation_bytes: usize,
) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    let unavailable = |_| SelectionError::Unavailable;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let root_fd = open(root, flags | OFlags::DIRECTORY, Mode::empty()).map_err(unavailable)?;
    let mut stack = vec![(String::new(), Dir::new(root_fd).map_err(unavailable)?)];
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
        let entry = entry.map_err(unavailable)?;
        let name = entry
            .file_name()
            .to_str()
            .map_err(|_| SelectionError::Unavailable)?;
        if matches!(name, "." | "..") {
            continue;
        }
        entries = entries
            .checked_sub(1)
            .ok_or(SelectionError::DiscoveryLimit)?;
        let parent = stream.fd().map_err(unavailable)?;
        let kind = FileType::from_raw_mode(
            statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(unavailable)?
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
            let fd = openat(parent, name, flags | OFlags::DIRECTORY, Mode::empty())
                .map_err(unavailable)?;
            stack.push((path, Dir::new(fd).map_err(unavailable)?));
        } else if project || path.ends_with(".go") {
            if kind != FileType::RegularFile {
                return Err(SelectionError::Unavailable);
            }
            remaining = remaining
                .checked_sub(path.len())
                .ok_or(SelectionError::DiscoveryLimit)?;
            let fd = openat(parent, name, flags, Mode::empty()).map_err(unavailable)?;
            let file = File::from(fd);
            if !file
                .metadata()
                .map_err(|_| SelectionError::Unavailable)?
                .is_file()
            {
                return Err(SelectionError::Unavailable);
            }
            let mut bytes = Vec::new();
            file.take((remaining as u64).saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|_| SelectionError::Unavailable)?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or(SelectionError::DiscoveryLimit)?;
            files.insert(path, bytes);
        }
    }
    Ok(files)
}
