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

#[cfg(unix)]
#[test]
fn a_prefix_reader_opens_only_a_regular_file() -> Result<(), String> {
    let fifo = make_fifo("open-prefix-fifo")?;
    for path in [fifo.as_path(), Path::new("/dev/zero"), Path::new("/")] {
        assert_eq!(
            super::open_repository_file(path)
                .map(|_| ())
                .map_err(|err| err.kind()),
            Err(std::io::ErrorKind::InvalidInput),
            "{}",
            path.display()
        );
    }
    let regular = temp_file("open-prefix-regular", b"text")?;
    super::open_repository_file(&regular)
        .map(|_| ())
        .map_err(|err| err.to_string())
}
