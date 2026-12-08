//! Advisory output leaf acquisition. This is not ancestor or hard-link confinement.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Replace `path` with `bytes` so a reader sees the old file or the complete
/// new one, never a truncated or half-written file (see
/// [`crate::atomic_file::replace_streamed`]). An interrupted run, a full disk
/// or a failed write leaves the previous file untouched. An existing
/// destination that is not a regular file is refused, as before, and so is a
/// read-only one: a direct write was refused by its permissions, and a rename
/// would replace it regardless of them.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_with(path, |file| file.write_all(bytes))
}

/// [`write`] for output produced incrementally: `fill` streams into the
/// temporary file, which is published only when `fill` succeeds.
pub(crate) fn write_with(
    path: &Path,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    validate_destination(path)?;
    crate::atomic_file::replace_streamed(path, fill)
}

/// Append one JSONL record. `line` must not contain raw CR or LF; a trailing
/// newline is always written. If the existing file lacks a terminating newline,
/// one is inserted first so prior records stay intact.
pub(crate) fn append_line(path: &Path, line: &str) -> io::Result<()> {
    if line.contains('\n') || line.contains('\r') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "jsonl record must be a single line",
        ));
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    validate_destination(path)?;
    let mut file = open_append(path)?;
    let len = file.metadata()?.len();
    let mut payload = Vec::new();
    if len > 0 {
        file.seek(SeekFrom::Start(len - 1))?;
        let mut last = [0u8; 1];
        file.read_exact(&mut last)?;
        // POSIX requires an intervening seek when switching from read to write.
        file.seek(SeekFrom::End(0))?;
        if last[0] != b'\n' {
            payload.push(b'\n');
        }
    }
    payload.extend_from_slice(line.as_bytes());
    payload.push(b'\n');
    file.write_all(&payload)?;
    Ok(())
}

pub(crate) fn create_exclusive(path: &Path) -> io::Result<File> {
    open_new(path)
}

/// Open a persistent lock leaf without following a replacement symlink.
/// Lock files are never truncated or removed by their owners.
pub(crate) fn open_lock(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    apply_nofollow_flags(&mut options);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // Let another contender open the same leaf and reach try_lock;
        // continue denying delete sharing so the locked inode cannot be
        // replaced on Windows while the handle is held.
        options.share_mode(0x0000_0001 | 0x0000_0002);
    }
    open_regular(path, &options)
}

pub(crate) fn open_regular_read(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    apply_nofollow_flags(&mut options);
    open_regular(path, &options)
}

/// Rename does not follow the destination leaf, but refuse existing nonregular
/// destinations rather than silently replacing them.
pub(crate) fn validate_destination(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && metadata.permissions().readonly() => {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "output destination is read-only",
            ))
        }
        Ok(metadata) if metadata.file_type().is_file() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "output destination is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// `create_new` (O_CREAT|O_EXCL, CREATE_NEW) never opens an existing path,
/// symlink or otherwise, so every platform can create the temporary file
/// safely. The platform flags below are hardening where their values are
/// known, not the safety boundary.
fn open_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    apply_nofollow_flags(&mut options);
    open_regular(path, &options)
}

/// Inspect the last byte before appending a separator, then write. Parent
/// directories must already exist.
fn open_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).append(true).create(true);
    apply_nofollow_flags(&mut options);
    open_regular(path, &options)
}

fn apply_nofollow_flags(options: &mut OpenOptions) {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // O_NOFOLLOW | O_NONBLOCK: reject links; do not wait for a FIFO reader.
        options.custom_flags(0x0002_0000 | 0x0000_0800);
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // aarch64 uses the asm-generic values: O_NOFOLLOW is 0o100000 there,
        // and x86_64's 0x20000 would be O_LARGEFILE, which follows links.
        options.custom_flags(0x0000_8000 | 0x0000_0800);
    }
    #[cfg(all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(0x0000_0100 | 0x0000_0004);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // OPEN_REPARSE_POINT; deny write/delete sharing while validating/writing.
        options.custom_flags(0x0020_0000).share_mode(0x0000_0001);
    }
}

fn open_regular(path: &Path, options: &OpenOptions) -> io::Result<File> {
    let file = options.open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "opened output is not a regular file",
        ));
    }
    Ok(file)
}

/// Create a command output directory. When the tree is not writable, name the
/// flag that relocates the write so the raw OS error is not the only clue
/// (#4774).
pub(crate) fn create_output_dir(path: &Path, relocate_flag: &str) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|err| create_output_dir_error(path, &err, relocate_flag))
}

fn create_output_dir_error(path: &Path, err: &io::Error, relocate_flag: &str) -> String {
    let message = format!(
        "create {} failed: {}",
        path.display(),
        crate::bounded_input::read_failure_detail(err)
    );
    // The flag names a directory; a file in the way is a wrong flag value,
    // not an OS mystery, so say so instead of `File exists (os error 17)`
    // (#14313).
    if err.kind() == io::ErrorKind::AlreadyExists {
        return format!(
            "{relocate_flag} {} is an existing file, but {relocate_flag} names the directory the artifacts are written into; pass a directory path (new or existing) with {relocate_flag} PATH",
            crate::output::path::human_path(path)
        );
    }
    if err.kind() == io::ErrorKind::NotADirectory {
        return format!(
            "{relocate_flag} {} cannot be created because part of that path is a file, not a directory; pass a directory path with {relocate_flag} PATH",
            crate::output::path::human_path(path)
        );
    }
    if is_unwritable_output_dir(err) || err.kind() == io::ErrorKind::NotFound {
        format!("{message}; write elsewhere with {relocate_flag} PATH")
    } else {
        message
    }
}

fn is_unwritable_output_dir(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    )
}

/// Windows `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`: the transient
/// holder codes (editor, search indexer, sync client, antivirus) behind a
/// locked report write (#7389). Plain constants, not `cfg`-gated, so the
/// host-explicit message builder stays testable on every platform; only the
/// `windows` flag admits the hint.
const WINDOWS_ERROR_SHARING_VIOLATION: i32 = 32;
const WINDOWS_ERROR_LOCK_VIOLATION: i32 = 33;

fn is_windows_lock_violation(err: &io::Error) -> bool {
    err.raw_os_error().is_some_and(|code| {
        code == WINDOWS_ERROR_SHARING_VIOLATION || code == WINDOWS_ERROR_LOCK_VIOLATION
    })
}

/// Format a failed human-facing output-file write (#7389). The path renders
/// through the shared human renderer — one forward-slash spelling, verbatim
/// prefix stripped — so the error line matches the paths the surrounding run
/// already printed, and a Windows sharing/lock violation names the likely
/// transient holder class and the retry step instead of leaving the raw
/// `(os error 32)` text as the only clue.
pub(crate) fn write_failure_message(path: &Path, err: &io::Error) -> String {
    write_failure_message_for_host(path, err, cfg!(windows))
}

/// [`write_failure_message`] with the host made explicit so both answers are
/// testable anywhere (#4378 pattern).
pub(crate) fn write_failure_message_for_host(
    path: &Path,
    err: &io::Error,
    windows: bool,
) -> String {
    let mut message = format!(
        "failed to write {}: {err}",
        crate::output::path::human_path_text(&path.to_string_lossy(), windows)
    );
    if let Some(step) = crate::atomic_file::write_destination_next_step(err) {
        message.push_str("; ");
        message.push_str(step);
    } else if windows && is_windows_lock_violation(err) {
        message.push_str(
            "; the file is likely held open by another program (an editor, search indexer, sync client, or antivirus) — close it there or wait for the scan to finish, then rerun the same command",
        );
    }
    message
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod output_dir_tests;
