#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{append_line, write};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn fresh_dir(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-file-write-{label}-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    Ok(dir)
}

fn leftovers(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(|err| format!("read_dir: {err}"))? {
        let name = entry
            .map_err(|err| format!("dir entry: {err}"))?
            .file_name()
            .to_string_lossy()
            .into_owned();
        if name.ends_with(".tmp") {
            names.push(name);
        }
    }
    Ok(names)
}

#[test]
fn failed_stream_keeps_success_looking_json_private_and_retry_publishes_all_bytes()
-> Result<(), String> {
    use std::io::Write as _;
    const PREVIOUS: &[u8] = b"{\"status\":\"passed\",\"run\":\"previous\"}\n";
    const PREFIX: &[u8] = b"{\"status\":\"passed\",\"run\":\"replacement\"}\n";
    const COMPLETE: &[u8] = b"{\"status\":\"passed\",\"run\":\"replacement\"}\n \n";
    for bytes in [PREVIOUS, PREFIX, COMPLETE] {
        let record: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|err| format!("JSON setup: {err}"))?;
        assert_eq!(record["status"], "passed");
    }
    let dir = fresh_dir("failed-success-looking-json")?;
    let result = (|| {
        for existing in [false, true] {
            let path = dir.join(if existing {
                "existing.json"
            } else {
                "new.json"
            });
            if existing {
                fs::write(&path, PREVIOUS).map_err(|err| format!("seed: {err}"))?;
            }
            let fill = |file: &mut std::fs::File, inject_failure: bool| {
                // This prefix alone is valid JSON claiming success. Error
                // handling must keep even valid-looking partial output private.
                file.write_all(PREFIX)?;
                if inject_failure {
                    return Err(std::io::Error::other("task-owned report write failure"));
                }
                file.write_all(b" \n")
            };
            let Err(error) = super::write_with(&path, |file| fill(file, true)) else {
                return Err("failed report stream returned success".to_string());
            };
            assert_eq!(error.kind(), std::io::ErrorKind::Other);
            assert_eq!(error.to_string(), "task-owned report write failure");
            if existing {
                assert_eq!(fs::read(&path).map_err(|err| err.to_string())?, PREVIOUS);
            } else {
                assert!(!path.try_exists().map_err(|err| err.to_string())?);
            }
            assert_eq!(leftovers(&dir)?, Vec::<String>::new());
            super::write_with(&path, |file| fill(file, false))
                .map_err(|err| format!("retry: {err}"))?;
            assert_eq!(fs::read(&path).map_err(|err| err.to_string())?, COMPLETE);
            assert_eq!(leftovers(&dir)?, Vec::<String>::new());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

#[test]
fn replaces_a_longer_file_completely_and_leaves_no_temp() -> Result<(), String> {
    let dir = fresh_dir("replace")?;
    let path = dir.join("report.json");
    fs::write(&path, "x".repeat(4096)).map_err(|err| format!("seed: {err}"))?;
    write(&path, b"{}\n").map_err(|err| format!("write: {err}"))?;
    assert_eq!(
        fs::read(&path).map_err(|err| format!("read: {err}"))?,
        b"{}\n"
    );
    assert_eq!(leftovers(&dir)?, Vec::<String>::new());
    write(&dir.join("nested/dir/out.md"), b"# ok\n")
        .map_err(|err| format!("nested write: {err}"))?;
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn a_destination_name_near_the_filename_limit_is_still_written() -> Result<(), String> {
    // A temporary name derived from the destination's name would pass the
    // 255-byte filename limit here and turn a valid `--out` into an error.
    let dir = fresh_dir("long-name")?;
    let path = dir.join(format!("{}.json", "r".repeat(245)));
    write(&path, b"{}\n").map_err(|err| format!("write: {err}"))?;
    assert_eq!(
        fs::read(&path).map_err(|err| format!("read: {err}"))?,
        b"{}\n"
    );
    assert_eq!(leftovers(&dir)?, Vec::<String>::new());
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn a_read_only_destination_is_refused_and_left_untouched() -> Result<(), String> {
    let dir = fresh_dir("read-only")?;
    let path = dir.join("report.json");
    fs::write(&path, b"previous").map_err(|err| format!("seed: {err}"))?;
    let writable = fs::metadata(&path)
        .map_err(|err| format!("metadata: {err}"))?
        .permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).map_err(|err| format!("chmod: {err}"))?;
    let outcome = write(&path, b"replacement");
    let contents = fs::read(&path).map_err(|err| format!("read: {err}"));
    let leftover = leftovers(&dir);
    let _ = fs::set_permissions(&path, writable);
    let _ = fs::remove_dir_all(&dir);
    let Err(error) = outcome else {
        return Err("a read-only destination was replaced".to_string());
    };
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(contents?, b"previous");
    assert_eq!(leftover?, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_refused_destination_is_left_untouched() -> Result<(), String> {
    let dir = fresh_dir("refused")?;
    let blocker = dir.join("report.json");
    fs::create_dir(&blocker).map_err(|err| format!("seed dir: {err}"))?;
    fs::write(blocker.join("keep"), b"keep").map_err(|err| format!("seed keep: {err}"))?;
    let Err(error) = write(&blocker, b"new") else {
        return Err("a directory destination was replaced".to_string());
    };
    assert!(
        error.to_string().contains("not a regular file"),
        "unexpected error: {error}"
    );
    assert_eq!(
        fs::read(blocker.join("keep")).map_err(|err| format!("read keep: {err}"))?,
        b"keep"
    );
    assert_eq!(leftovers(&dir)?, Vec::<String>::new());
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlinked_destination_is_refused_and_its_target_kept() -> Result<(), String> {
    let dir = fresh_dir("symlink")?;
    let target = dir.join("target.json");
    fs::write(&target, b"original").map_err(|err| format!("seed: {err}"))?;
    let link = dir.join("report.json");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| format!("symlink: {err}"))?;
    if write(&link, b"new").is_ok() {
        return Err("a symlinked destination was written".to_string());
    }
    assert_eq!(
        fs::read(&target).map_err(|err| format!("read: {err}"))?,
        b"original"
    );
    assert_eq!(leftovers(&dir)?, Vec::<String>::new());
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn replacing_a_file_keeps_its_permissions() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = fresh_dir("mode")?;
    let path = dir.join("report.md");
    fs::write(&path, b"old").map_err(|err| format!("seed: {err}"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640))
        .map_err(|err| format!("chmod: {err}"))?;
    write(&path, b"new").map_err(|err| format!("write: {err}"))?;
    let mode = fs::metadata(&path)
        .map_err(|err| format!("stat: {err}"))?
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o640);
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn append_line_creates_parent_and_preserves_prior_records() -> Result<(), String> {
    let dir = fresh_dir("jsonl-ok")?;
    let path = dir.join("nested").join("ledger.jsonl");
    append_line(&path, r#"{"n":1}"#).map_err(|err| format!("append 1: {err}"))?;
    append_line(&path, r#"{"n":2}"#).map_err(|err| format!("append 2: {err}"))?;
    let text = fs::read_to_string(&path).map_err(|err| format!("read: {err}"))?;
    assert_eq!(text, "{\"n\":1}\n{\"n\":2}\n");
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn append_line_inserts_separator_when_file_lacks_trailing_newline() -> Result<(), String> {
    let dir = fresh_dir("jsonl-sep")?;
    let path = dir.join("ledger.jsonl");
    fs::write(&path, r#"{"n":1}"#).map_err(|err| format!("seed: {err}"))?;
    append_line(&path, r#"{"n":2}"#).map_err(|err| format!("append: {err}"))?;
    let text = fs::read_to_string(&path).map_err(|err| format!("read: {err}"))?;
    assert_eq!(text, "{\"n\":1}\n{\"n\":2}\n");
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn append_line_rejects_embedded_newlines() -> Result<(), String> {
    match append_line(Path::new("ledger.jsonl"), "{\"n\":1}\n{\"n\":2}") {
        Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => Ok(()),
        Err(err) => Err(format!("expected InvalidInput, got {err}")),
        Ok(()) => Err("multiline jsonl record must fail".to_string()),
    }
}

#[cfg(unix)]
#[test]
fn append_line_refuses_a_symlink_and_keeps_its_target() -> Result<(), String> {
    let dir = fresh_dir("jsonl-symlink")?;
    let target = dir.join("target.jsonl");
    fs::write(&target, "{\"n\":1}\n").map_err(|err| format!("seed: {err}"))?;
    let link = dir.join("ledger.jsonl");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| format!("symlink: {err}"))?;
    if append_line(&link, r#"{"n":2}"#).is_ok() {
        return Err("a symlinked jsonl destination was appended".to_string());
    }
    assert_eq!(
        fs::read(&target).map_err(|err| format!("read: {err}"))?,
        b"{\"n\":1}\n"
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn a_full_disk_or_unwritable_destination_names_the_next_step() {
    let path = Path::new("target/ripr/reports/start-here.json");
    for (kind, step) in [
        (std::io::ErrorKind::StorageFull, "free space there"),
        (std::io::ErrorKind::QuotaExceeded, "free space there"),
        (
            std::io::ErrorKind::ReadOnlyFilesystem,
            "fix its permissions",
        ),
        (std::io::ErrorKind::PermissionDenied, "fix its permissions"),
    ] {
        for windows in [false, true] {
            let message =
                super::write_failure_message_for_host(path, &std::io::Error::from(kind), windows);
            assert!(message.contains("start-here.json"), "{kind:?}: {message}");
            assert!(message.contains(step), "{kind:?}: {message}");
            assert!(
                message.contains("write to another location, then rerun"),
                "{kind:?}: {message}"
            );
        }
    }
    // Other causes keep the plain OS reason: no guessed remedy.
    let message = super::write_failure_message_for_host(
        path,
        &std::io::Error::from(std::io::ErrorKind::InvalidData),
        false,
    );
    assert!(!message.contains("then rerun"), "{message}");
}
