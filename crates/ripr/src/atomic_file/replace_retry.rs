//! The final rename of an atomic replace, with a bounded Windows retry.
//!
//! On Windows a rename onto an existing file is refused while any other
//! process holds that file open without delete sharing, which is how most
//! programs open a file they only read (a virus scanner, search indexer, sync
//! client, pager or viewer). Those holds usually last milliseconds, so one
//! attempt turns a passing scan into a failed command (#17912).

use std::io;
use std::path::Path;
use std::time::Duration;

/// Windows `ERROR_ACCESS_DENIED`: what a rename onto a file another process
/// holds open reports.
const WINDOWS_ERROR_ACCESS_DENIED: i32 = 5;
/// Windows `ERROR_SHARING_VIOLATION`.
const WINDOWS_ERROR_SHARING_VIOLATION: i32 = 32;
/// Windows `ERROR_LOCK_VIOLATION`.
const WINDOWS_ERROR_LOCK_VIOLATION: i32 = 33;

/// Waits between attempts, about 1.3 s in total: long enough for a scanner
/// or indexer to let go, short enough that a file a person left open in
/// another program still fails promptly with the hint.
const RETRY_WAITS_MS: [u64; 7] = [10, 20, 40, 80, 160, 320, 640];

/// What the holder is likely to be and what to do about it (#7389).
pub(crate) const HOLDER_HINT: &str = "the file is likely held open by another program (an editor, search indexer, sync client, or antivirus) — close it there or wait for the scan to finish, then rerun the same command";

/// Whether `err` is one of the codes Windows reports while another process
/// holds the file. Plain constants, not `cfg`-gated, so the decision is
/// testable on every platform; callers pass the host.
fn is_transient_holder_code(err: &io::Error) -> bool {
    err.raw_os_error().is_some_and(|code| {
        code == WINDOWS_ERROR_ACCESS_DENIED
            || code == WINDOWS_ERROR_SHARING_VIOLATION
            || code == WINDOWS_ERROR_LOCK_VIOLATION
    })
}

/// Only an existing, writable regular file can be "held": a directory or a
/// read-only file at the destination refuses the rename for good, so waiting
/// would only delay that error.
fn destination_can_be_released(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && !metadata.permissions().readonly())
}

/// Rename `from` onto `to`, replacing it. On Windows a refusal that looks
/// like another program holding `to` is retried for about 1.3 s; everywhere
/// else, and for every other error, this is one `std::fs::rename`.
pub(crate) fn rename_replacing(from: &Path, to: &Path) -> io::Result<()> {
    rename_replacing_with(
        cfg!(windows),
        || std::fs::rename(from, to),
        || destination_can_be_released(to),
        std::thread::sleep,
    )
}

/// [`rename_replacing`] with the host, the rename, the destination probe and
/// the wait made explicit, so each answer is testable anywhere.
fn rename_replacing_with(
    windows: bool,
    mut rename: impl FnMut() -> io::Result<()>,
    mut destination_can_be_released: impl FnMut() -> bool,
    mut wait: impl FnMut(Duration),
) -> io::Result<()> {
    let mut last = match rename() {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };
    if !windows {
        return Err(last);
    }
    for wait_ms in RETRY_WAITS_MS {
        if !is_transient_holder_code(&last) || !destination_can_be_released() {
            return Err(last);
        }
        wait(Duration::from_millis(wait_ms));
        last = match rename() {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
    }
    Err(last)
}

/// Add [`HOLDER_HINT`] to a rename refusal that still looks like a held file
/// after the retries. The kind is kept; the text gains the hint, so every
/// caller's message names the likely cause without knowing the codes.
pub(crate) fn with_holder_hint(to: &Path, err: io::Error) -> io::Error {
    with_holder_hint_for_host(err, cfg!(windows), || destination_can_be_released(to))
}

fn with_holder_hint_for_host(
    err: io::Error,
    windows: bool,
    destination_can_be_released: impl FnOnce() -> bool,
) -> io::Error {
    if windows && is_transient_holder_code(&err) && destination_can_be_released() {
        io::Error::new(err.kind(), format!("{err}; {HOLDER_HINT}"))
    } else {
        err
    }
}

#[cfg(test)]
mod tests;
