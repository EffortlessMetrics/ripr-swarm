#![cfg(not(ripr_lib_test_skip = "atomic_file"))]
use super::*;
use std::cell::{Cell, RefCell};

fn code(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}

/// Runs the retry loop against a scripted rename: `failures` are returned in
/// order, then the rename succeeds. Returns the result, the number of rename
/// calls and the waits taken.
fn run(
    windows: bool,
    failures: Vec<i32>,
    releasable: bool,
) -> (io::Result<()>, usize, Vec<Duration>) {
    let calls = Cell::new(0usize);
    let waits = RefCell::new(Vec::new());
    let mut remaining = failures.into_iter();
    let result = rename_replacing_with(
        windows,
        || {
            calls.set(calls.get() + 1);
            match remaining.next() {
                Some(raw) => Err(code(raw)),
                None => Ok(()),
            }
        },
        || releasable,
        |wait| waits.borrow_mut().push(wait),
    );
    (result, calls.get(), waits.into_inner())
}

#[test]
fn a_first_success_never_waits() {
    let (result, calls, waits) = run(true, vec![], true);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, 1);
    assert!(waits.is_empty(), "{waits:?}");
}

#[test]
fn windows_retries_a_held_destination_until_it_is_released() {
    for held_code in [
        WINDOWS_ERROR_ACCESS_DENIED,
        WINDOWS_ERROR_SHARING_VIOLATION,
        WINDOWS_ERROR_LOCK_VIOLATION,
    ] {
        let (result, calls, waits) = run(true, vec![held_code, held_code], true);
        assert!(result.is_ok(), "code {held_code}: {result:?}");
        assert_eq!(calls, 3, "code {held_code}");
        assert_eq!(
            waits,
            vec![Duration::from_millis(10), Duration::from_millis(20)],
            "code {held_code}"
        );
    }
}

#[test]
fn windows_gives_up_after_the_bound_and_keeps_the_os_error() {
    let held = vec![WINDOWS_ERROR_ACCESS_DENIED; RETRY_WAITS_MS.len() + 5];
    let (result, calls, waits) = run(true, held, true);
    assert_eq!(
        result.err().and_then(|err| err.raw_os_error()),
        Some(WINDOWS_ERROR_ACCESS_DENIED)
    );
    assert_eq!(calls, RETRY_WAITS_MS.len() + 1);
    let total: Duration = waits.iter().sum();
    assert_eq!(total, Duration::from_millis(1270));
}

#[test]
fn other_hosts_never_retry_the_same_codes() {
    let (result, calls, waits) = run(false, vec![WINDOWS_ERROR_ACCESS_DENIED], true);
    assert_eq!(
        result.err().and_then(|err| err.raw_os_error()),
        Some(WINDOWS_ERROR_ACCESS_DENIED)
    );
    assert_eq!(calls, 1);
    assert!(waits.is_empty(), "{waits:?}");
}

#[test]
fn windows_does_not_retry_an_error_that_is_not_a_held_file() {
    // ERROR_FILE_NOT_FOUND: the staged file vanished; waiting cannot help.
    let (result, calls, waits) = run(true, vec![2], true);
    assert_eq!(result.err().and_then(|err| err.raw_os_error()), Some(2));
    assert_eq!(calls, 1);
    assert!(waits.is_empty(), "{waits:?}");
}

#[test]
fn windows_does_not_retry_a_destination_that_cannot_be_released() {
    // A directory or read-only file refuses the rename with the same code.
    let (result, calls, waits) = run(true, vec![WINDOWS_ERROR_ACCESS_DENIED], false);
    assert_eq!(
        result.err().and_then(|err| err.raw_os_error()),
        Some(WINDOWS_ERROR_ACCESS_DENIED)
    );
    assert_eq!(calls, 1);
    assert!(waits.is_empty(), "{waits:?}");
}

#[test]
fn windows_stops_retrying_when_the_error_stops_looking_held() {
    let (result, calls, waits) = run(true, vec![WINDOWS_ERROR_ACCESS_DENIED, 2], true);
    assert_eq!(result.err().and_then(|err| err.raw_os_error()), Some(2));
    assert_eq!(calls, 2);
    assert_eq!(waits, vec![Duration::from_millis(10)]);
}

#[test]
fn the_hint_is_added_only_for_a_held_file_on_windows() {
    let hinted = with_holder_hint_for_host(code(WINDOWS_ERROR_ACCESS_DENIED), true, || true);
    assert_eq!(hinted.kind(), code(WINDOWS_ERROR_ACCESS_DENIED).kind());
    let text = hinted.to_string();
    assert!(text.ends_with(HOLDER_HINT), "{text}");
    assert!(text.contains("os error 5"), "{text}");

    let unix = with_holder_hint_for_host(code(WINDOWS_ERROR_ACCESS_DENIED), false, || true);
    assert!(!unix.to_string().contains(HOLDER_HINT), "{unix}");
    assert_eq!(unix.raw_os_error(), Some(WINDOWS_ERROR_ACCESS_DENIED));

    let permanent = with_holder_hint_for_host(code(WINDOWS_ERROR_ACCESS_DENIED), true, || false);
    assert!(!permanent.to_string().contains(HOLDER_HINT), "{permanent}");

    let other = with_holder_hint_for_host(code(2), true, || true);
    assert!(!other.to_string().contains(HOLDER_HINT), "{other}");
}

#[test]
fn a_real_rename_replaces_the_destination() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-replace-retry-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let from = dir.join("staged.tmp");
    let to = dir.join("report.json");
    std::fs::write(&from, b"new").map_err(|err| err.to_string())?;
    std::fs::write(&to, b"old").map_err(|err| err.to_string())?;
    rename_replacing(&from, &to).map_err(|err| err.to_string())?;
    let read = std::fs::read(&to).map_err(|err| err.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(read, b"new");
    Ok(())
}

/// The real Windows behaviour the retry exists for: a reader that opened the
/// destination without delete sharing lets go a moment later.
#[cfg(windows)]
#[test]
fn windows_rename_succeeds_once_a_reader_without_delete_sharing_lets_go() -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    let dir = std::env::temp_dir().join(format!("ripr-replace-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let from = dir.join("staged.tmp");
    let to = dir.join("attempt.json");
    std::fs::write(&from, b"new").map_err(|err| err.to_string())?;
    std::fs::write(&to, b"old").map_err(|err| err.to_string())?;
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(&to)
        .map_err(|err| err.to_string())?;
    // Held for good: one plain rename is refused, and the hint names the cause.
    let refused = std::fs::rename(&from, &to)
        .err()
        .ok_or("a rename onto a held file must be refused")?;
    assert!(is_transient_holder_code(&refused), "{refused:?}");
    let hinted = with_holder_hint(&to, refused).to_string();
    assert!(hinted.ends_with(HOLDER_HINT), "{hinted}");
    // Released shortly after: the retry rides it out.
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(reader);
    });
    let renamed = rename_replacing(&from, &to);
    release.join().map_err(|panic| {
        // `Box<dyn Any>`'s Debug prints only `Any { .. }`; recover the message.
        let detail = panic
            .downcast_ref::<&str>()
            .map(|detail| (*detail).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_string());
        format!("release thread panicked: {detail}")
    })?;
    renamed.map_err(|err| err.to_string())?;
    let read = std::fs::read(&to).map_err(|err| err.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(read, b"new");
    Ok(())
}
