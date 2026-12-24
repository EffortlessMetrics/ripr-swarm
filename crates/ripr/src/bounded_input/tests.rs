#![cfg(not(ripr_lib_test_skip = "bounded_input"))]
use super::*;

fn temp_file(name: &str, contents: &[u8]) -> Result<std::path::PathBuf, String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-bounded-input-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let path = dir.join("input");
    std::fs::write(&path, contents).map_err(|err| format!("write input: {err}"))?;
    Ok(path)
}

#[test]
fn reads_input_at_limit_and_rejects_one_byte_over() -> Result<(), String> {
    let path = temp_file("limit", b"12345")?;
    let text = read_to_string_with_limit(&path, 5).map_err(|err| err.to_string())?;
    assert_eq!(text, "12345");
    let bytes = read_with_limit(&path, 5).map_err(|err| err.to_string())?;
    assert_eq!(bytes, b"12345");

    let err = read_to_string_with_limit(&path, 4)
        .err()
        .ok_or("5-byte file must exceed a 4-byte limit")?;
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(
        err.to_string()
            .contains("input exceeds the 4 byte input limit;"),
        "{err}"
    );
    let err = read_with_limit(&path, 4)
        .err()
        .ok_or("5-byte file must exceed a 4-byte limit")?;
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(
        err.to_string()
            .contains("input exceeds the 4 byte input limit;"),
        "{err}"
    );
    Ok(())
}

#[test]
fn repository_byte_read_avoids_doubling_for_an_eof_probe() -> Result<(), String> {
    let input = vec![0x42; 1024 * 1024];
    let path = temp_file("regular-size-hint", &input)?;
    let bytes = read_repository_file_bytes(path).map_err(|err| err.to_string())?;
    assert_eq!(bytes.len(), input.len());
    assert!(bytes == input);
    assert!(bytes.capacity() < 2 * input.len(), "{}", bytes.capacity());
    Ok(())
}

#[test]
fn file_size_hint_never_decides_eof_or_the_byte_limit() -> Result<(), Box<dyn std::error::Error>> {
    const LIMIT: u64 = 256 * 1024;
    let short = read_reader_with_size_hint(&b"tiny"[..], LIMIT, LIMIT)?;
    assert_eq!(short, b"tiny");
    assert!(short.capacity() < LIMIT as usize);

    // A short first read and a stale, low hint must still deliver every byte.
    let exact = (&b"x"[..]).chain(std::io::repeat(b'y').take(LIMIT - 1));
    let bytes = read_reader_with_size_hint(exact, LIMIT, LIMIT / 2)?;
    assert_eq!(bytes.len(), LIMIT as usize);
    assert_eq!(bytes.first(), Some(&b'x'));
    assert_eq!(bytes.last(), Some(&b'y'));

    let mut grown = std::io::repeat(0).take(LIMIT + 2);
    let err = read_reader_with_size_hint(&mut grown, LIMIT, LIMIT)
        .err()
        .ok_or("growth past the cap must be refused")?;
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(grown.limit(), 1, "read only the single over-limit probe");
    Ok(())
}

#[test]
fn file_size_hint_preserves_read_errors() {
    struct Fault;
    impl Read for Fault {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
    }
    for count in [2, 128 * 1024] {
        let reader = std::io::repeat(0).take(count).chain(Fault);
        let result = read_reader_with_size_hint(reader, 256 * 1024, 256 * 1024);
        assert_eq!(
            result.err().map(|err| err.kind()),
            Some(std::io::ErrorKind::PermissionDenied)
        );
    }
}

#[test]
fn stream_read_is_bounded_and_reports_mib_limit() -> Result<(), String> {
    // An endless reader stands in for stdin fed from /dev/zero: an
    // unbounded read never returns.
    let err = read_reader_to_string_with_limit(std::io::repeat(b'a'), 16)
        .err()
        .ok_or("endless stream must be refused")?;
    assert!(err.to_string().contains("16 byte input limit"), "{err}");
    assert!(
        oversize_error(MAX_CLI_INPUT_BYTES)
            .to_string()
            .contains("268435456 byte input limit (256 MiB)"),
    );
    Ok(())
}

#[test]
fn stream_byte_read_keeps_non_utf8_bytes() -> Result<(), String> {
    // `--diff -` decodes non-UTF-8 itself (#4584), so the byte read
    // must not reject or rewrite them.
    let bytes = read_reader(&b"+caf\xe9\n"[..]).map_err(|err| err.to_string())?;
    assert_eq!(bytes, b"+caf\xe9\n");
    Ok(())
}

#[test]
fn missing_file_keeps_not_found_kind() -> Result<(), String> {
    let path = std::env::temp_dir().join("ripr-bounded-input-definitely-missing/input");
    let err = read_to_string(&path)
        .err()
        .ok_or("missing file must fail")?;
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    Ok(())
}

#[test]
fn read_required_input_names_path_and_recovery_without_os_errno() -> Result<(), String> {
    let missing =
        std::env::temp_dir().join("ripr-bounded-input-definitely-missing/required-input.json");
    let err = read_required_input(
        "read baseline create source",
        &missing,
        Some("Run `ripr gate evaluate` first, or pass the correct path"),
    )
    .err()
    .ok_or("missing required input must fail")?;
    let expected_path = crate::output::path::display_path(&missing);
    assert!(
        err.starts_with(&format!(
            "read baseline create source {expected_path} failed:"
        )),
        "{err}"
    );
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("Run `ripr gate evaluate` first, or pass the correct path"),
        "{err}"
    );
    // The raw OS errno must not leak for the missing-file class (#9851).
    assert!(!err.contains("os error"), "{err}");
    Ok(())
}

#[test]
fn read_required_input_omits_recovery_when_none_exists() -> Result<(), String> {
    let missing =
        std::env::temp_dir().join("ripr-bounded-input-definitely-missing/bare-input.json");
    let err = read_required_input("read receipt", &missing, None)
        .err()
        .ok_or("missing required input must fail")?;
    assert!(err.contains("failed: not found"), "{err}");
    assert!(!err.contains("os error"), "{err}");
    Ok(())
}

#[test]
fn read_required_input_reads_existing_file() -> Result<(), String> {
    let path = temp_file("required-ok", b"{}")?;
    let text = read_required_input("read baseline create source", &path, None)?;
    assert_eq!(text, "{}");
    Ok(())
}

#[test]
fn directory_input_names_the_cause_without_the_host_errno() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-bounded-input-dir-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let text = read_to_string(&dir);
    let bytes = read_with_limit(&dir, MAX_CLI_INPUT_BYTES);
    #[cfg(windows)]
    let open_kind = std::fs::File::open(&dir).err().map(|err| err.kind());
    let _ = std::fs::remove_dir(&dir);
    let err = text.err().ok_or("a directory must not read as text")?;
    // Unix opens a directory and refuses it after; Windows keeps the
    // `PermissionDenied` its open returns. The text is the same on both.
    #[cfg(unix)]
    assert_eq!(err.kind(), std::io::ErrorKind::IsADirectory);
    #[cfg(windows)]
    assert_eq!(Some(err.kind()), open_kind);
    assert_eq!(
        err.to_string(),
        "is a directory, not a file; pass the path of a file"
    );
    assert_eq!(read_failure_detail(&err), err.to_string());
    let err = bytes.err().ok_or("a directory must not read as bytes")?;
    assert_eq!(
        err.to_string(),
        "is a directory, not a file; pass the path of a file"
    );
    assert!(!err.to_string().contains("os error"), "{err}");
    Ok(())
}

#[test]
fn read_failure_detail_prefers_plain_not_found() {
    let not_found = std::io::Error::from(std::io::ErrorKind::NotFound);
    assert_eq!(read_failure_detail(&not_found), "not found");
    let other = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    assert_eq!(read_failure_detail(&other), "denied");
}

#[cfg(unix)]
#[test]
fn character_device_is_refused_instead_of_read_forever() -> Result<(), String> {
    let err = read_to_string_with_limit(Path::new("/dev/zero"), 1024)
        .err()
        .ok_or("/dev/zero must be refused")?;
    assert!(err.to_string().contains("1024 byte input limit"), "{err}");
    Ok(())
}

#[test]
fn metadata_toml_reads_regular_file_at_limit_and_refuses_one_byte_over() -> Result<(), String> {
    let path = temp_file("meta-limit", b"a = 1\n")?;
    let text = read_metadata_toml_with_limit(&path, 6).map_err(|err| err.to_string())?;
    assert_eq!(text, "a = 1\n");
    let err = read_metadata_toml_with_limit(&path, 5)
        .err()
        .ok_or("6-byte file must exceed a 5-byte limit")?;
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(err.to_string().contains("5 byte metadata limit"), "{err}");
    Ok(())
}

#[test]
fn metadata_toml_refuses_directories_without_reading() -> Result<(), String> {
    let path = temp_file("meta-dir", b"")?;
    let dir = path.parent().ok_or("parent")?;
    let err = read_metadata_toml(dir)
        .err()
        .ok_or("a directory must be refused")?;
    assert!(err.to_string().contains("is a directory"), "{err}");
    Ok(())
}

/// A user-named input that is not a regular file is refused before it is
/// opened, so a FIFO at that path cannot block the read forever (#19227).
#[cfg(unix)]
#[test]
fn a_user_named_input_refuses_a_fifo_instead_of_blocking() -> Result<(), String> {
    let fifo = make_fifo("regular-fifo")?;
    // A FIFO with no writer blocks `open` forever; run the reads on a
    // thread so a regression fails the test instead of hanging it.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = fifo.clone();
    std::thread::spawn(move || {
        let _ = tx.send((
            read_regular_input(&probe),
            read_regular_artifact_text(&probe),
            read_regular_bytes(&probe),
            read_regular_artifact_bytes_and_text(&probe),
            read_required_input("input", &probe, None),
        ));
    });
    let (text, artifact, bytes, artifact_bytes, required) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("reading a FIFO as a user-named input blocked: {err}"))?;
    for outcome in [
        text.err(),
        artifact.err(),
        bytes.err(),
        artifact_bytes.err(),
    ] {
        let err = outcome.ok_or("a FIFO must be refused")?;
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("is not a regular file"), "{err}");
    }
    let message = required.err().ok_or("a FIFO must be refused")?;
    assert!(message.contains("is not a regular file"), "{message}");
    Ok(())
}

/// The control for the case above: a regular file is still read, and the
/// artifact reader still decodes the UTF-16 mark a shell redirect writes.
#[test]
fn a_user_named_input_reads_a_regular_file() -> Result<(), String> {
    let path = temp_file("regular-ok", b"plain text")?;
    assert_eq!(
        read_regular_input(&path).map_err(|err| err.to_string())?,
        "plain text"
    );
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(
        "plain text"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes()),
    );
    let path = temp_file("regular-utf16", &utf16)?;
    assert_eq!(
        read_regular_artifact_text(&path).map_err(|err| err.to_string())?,
        "plain text"
    );
    assert_eq!(
        read_regular_bytes(&path).map_err(|err| err.to_string())?,
        utf16
    );
    assert_eq!(
        read_required_input("input", &path, None).map_err(|err| err.to_string())?,
        "plain text"
    );
    Ok(())
}

/// A FIFO with no writer in a fresh temp dir (Unix-only `mkfifo`).
#[cfg(unix)]
fn make_fifo(name: &str) -> Result<std::path::PathBuf, String> {
    let path = temp_file(name, b"")?;
    let fifo = path.with_file_name("fifo");
    let _ = std::fs::remove_file(&fifo);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    Ok(fifo)
}

#[test]
fn repository_artifact_reads_a_regular_file_within_its_cap() -> Result<(), String> {
    let path = temp_file("artifact-limit", b"{\"a\":1}")?;
    let text = read_repository_artifact_with_limit(&path, 7).map_err(|err| err.to_string())?;
    assert_eq!(text, "{\"a\":1}");
    let oversize = read_repository_artifact_with_limit(&path, 6)
        .err()
        .ok_or("an artifact over its cap must be refused")?;
    assert_eq!(oversize.kind(), std::io::ErrorKind::InvalidData);
    let missing = read_repository_artifact(path.with_file_name("absent"))
        .err()
        .ok_or("a missing artifact must stay an error")?;
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    Ok(())
}

#[cfg(unix)]
#[test]
fn repository_artifact_refuses_fifo_device_and_links_to_them() -> Result<(), String> {
    let path = temp_file("artifact-fifo", b"")?;
    let fifo = path.with_file_name("fifo");
    let _ = std::fs::remove_file(&fifo);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let link = path.with_file_name("zero-link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/dev/zero", &link).map_err(|err| err.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    let probes = [
        fifo.clone(),
        link.clone(),
        std::path::PathBuf::from("/dev/zero"),
    ];
    std::thread::spawn(move || {
        let outcomes = probes
            .iter()
            .map(|probe| read_repository_artifact(probe).map_err(|err| err.to_string()))
            .collect::<Vec<_>>();
        let _ = tx.send(outcomes);
    });
    let outcomes = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("reading a non-regular artifact blocked: {err}"))?;
    for outcome in outcomes {
        let err = outcome
            .err()
            .ok_or("a non-regular artifact must be refused")?;
        assert!(err.contains("is not a regular file"), "{err}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn metadata_toml_refuses_fifo_and_device_instead_of_blocking() -> Result<(), String> {
    let fifo = make_fifo("meta-fifo")?;
    // A FIFO with no writer blocks `open` forever; run the read on a
    // thread so a regression fails the test instead of hanging it.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = fifo.clone();
    std::thread::spawn(move || {
        let _ = tx.send(read_metadata_toml(&probe).map_err(|err| err.to_string()));
    });
    let outcome = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("reading a FIFO as metadata TOML blocked: {err}"))?;
    let err = outcome.err().ok_or("a FIFO must be refused")?;
    assert!(err.contains("is not a regular file"), "{err}");
    let err = read_metadata_toml("/dev/zero")
        .err()
        .ok_or("/dev/zero must be refused")?;
    assert!(err.to_string().contains("is not a regular file"), "{err}");
    Ok(())
}

#[test]
fn failure_detail_drops_only_the_errno_token_and_keeps_a_trailing_hint() {
    // #15255 review: the Windows held-file hint (#17912) follows the errno;
    // stripping must not take it with the token.
    let held = std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "Access is denied. (os error 5); the file is likely held open by another program",
    );
    assert_eq!(
        read_failure_detail(&held),
        "Access is denied.; the file is likely held open by another program"
    );
    assert_eq!(
        strip_os_error_token("Is a directory (os error 21)"),
        "Is a directory"
    );
    assert_eq!(strip_os_error_token("no token here"), "no token here");
    assert_eq!(strip_os_error_token("cut (os error 5"), "cut");
}

#[test]
fn repository_artifact_leaf_is_regular_file_matches_symlink_metadata() -> Result<(), String> {
    let path = temp_file("artifact-leaf", b"x")?;
    assert!(super::repository_artifact_leaf_is_regular_file(&path));
    assert!(!super::repository_artifact_leaf_is_regular_file(
        &path.with_file_name("missing")
    ));
    Ok(())
}

#[cfg(unix)]
#[test]
fn repository_artifact_leaf_rejects_fifo_and_symlink_without_following() -> Result<(), String> {
    let path = temp_file("artifact-leaf-base", b"x")?;
    let dir = path
        .parent()
        .ok_or_else(|| format!("temp artifact path {} has no parent", path.display()))?
        .to_path_buf();
    let fifo = dir.join("fifo-leaf");
    let _ = std::fs::remove_file(&fifo);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    assert!(!super::repository_artifact_leaf_is_regular_file(&fifo));
    let link = dir.join("link-leaf");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/dev/zero", &link).map_err(|err| err.to_string())?;
    assert!(!super::repository_artifact_leaf_is_regular_file(&link));
    Ok(())
}
