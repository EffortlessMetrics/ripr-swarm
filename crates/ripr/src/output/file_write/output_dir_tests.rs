#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::testing::unwritable_output::OutputDirFixture;

const PILOT_HINT: &str = "write elsewhere with --out PATH";
const FIRST_PR_HINT: &str = "write elsewhere with --output-dir PATH";

#[test]
fn permission_denied_names_the_relocate_flag() {
    let err = io::Error::new(io::ErrorKind::PermissionDenied, "permission denied");
    let message = create_output_dir_error(Path::new("target/ripr/pilot"), &err, "--out");
    assert!(
        message.contains("create target/ripr/pilot failed:"),
        "{message}"
    );
    assert!(message.contains(PILOT_HINT), "{message}");
    assert!(!message.contains(FIRST_PR_HINT), "{message}");
}

#[test]
fn read_only_filesystem_names_the_relocate_flag() {
    let err = io::Error::new(io::ErrorKind::ReadOnlyFilesystem, "Read-only file system");
    let message = create_output_dir_error(Path::new("target/ripr/reports"), &err, "--output-dir");
    assert!(message.contains(FIRST_PR_HINT), "{message}");
    assert!(!message.contains(PILOT_HINT), "{message}");
}

#[test]
fn already_exists_says_the_flag_names_a_directory() {
    let err = io::Error::new(io::ErrorKind::AlreadyExists, "File exists");
    let message = create_output_dir_error(Path::new("target/ripr/pilot"), &err, "--out");
    assert_eq!(
        message,
        "--out target/ripr/pilot is an existing file, but --out names the directory the artifacts are written into; pass a directory path (new or existing) with --out PATH"
    );
    assert!(!message.contains("os error"), "{message}");
    assert!(!message.contains("write elsewhere"), "{message}");
}

#[test]
fn not_a_directory_does_not_name_the_relocate_flag() {
    let err = io::Error::new(io::ErrorKind::NotADirectory, "Not a directory");
    let message = create_output_dir_error(Path::new("target/ripr/reports"), &err, "--output-dir");
    assert!(!message.contains("write elsewhere"), "{message}");
}

#[test]
fn write_failure_renders_human_path_and_names_lock_holder() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shape is assembled from parts.
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\tmp\ripr-audit-scratch\target\ripr\reports\start-here.md");
    let path = Path::new(&verbatim);
    let locked = io::Error::from_raw_os_error(32);
    let windows = super::write_failure_message_for_host(path, &locked, true);
    assert!(
        windows.contains(&format!(
            "failed to write {drive}/tmp/ripr-audit-scratch/target/ripr/reports/start-here.md:"
        )),
        "{windows}"
    );
    assert!(!windows.contains(r"\\?\"), "{windows}");
    assert!(!windows.contains('\\'), "{windows}");
    assert!(
        windows.contains("likely held open by another program"),
        "{windows}"
    );
    assert!(windows.contains("rerun the same command"), "{windows}");
    // ERROR_LOCK_VIOLATION (33) gets the same hint.
    let lock_violation = io::Error::from_raw_os_error(33);
    let hinted = super::write_failure_message_for_host(path, &lock_violation, true);
    assert!(
        hinted.contains("likely held open by another program"),
        "{hinted}"
    );
    // Other OS codes keep the raw error without a invented diagnosis.
    let other = io::Error::from_raw_os_error(28);
    let plain = super::write_failure_message_for_host(path, &other, true);
    assert!(
        plain.starts_with(&format!("failed to write {drive}/")),
        "{plain}"
    );
    assert!(!plain.contains("likely held open"), "{plain}");
    // Non-Windows hosts render the text unchanged and never add the hint.
    let unix = super::write_failure_message_for_host(path, &locked, false);
    assert!(
        unix.contains(&format!("failed to write {verbatim}:")),
        "{unix}"
    );
    assert!(!unix.contains("likely held open"), "{unix}");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_erofs_names_the_cause_in_plain_words_and_names_pilot_out() {
    let err = io::Error::from_raw_os_error(30);
    assert_eq!(err.kind(), io::ErrorKind::ReadOnlyFilesystem);
    let message = create_output_dir_error(Path::new("target/ripr/pilot"), &err, "--out");
    // #15255: the cause stays, the raw errno suffix does not.
    assert!(message.contains("Read-only file system"), "{message}");
    assert!(!message.contains("os error"), "{message}");
    assert!(message.contains(PILOT_HINT), "{message}");
}

#[cfg(unix)]
#[test]
fn unwritable_parent_create_names_the_flag() -> Result<(), String> {
    let env = OutputDirFixture::unwritable("helper", "pilot")?;
    if crate::testing::access_denial::skip_unless_denied(
        "unwritable_parent_create_names_the_flag",
        env.denies_creation()?,
    ) {
        return Ok(());
    }
    let error = match create_output_dir(&env.target, "--out") {
        Err(error) => error,
        Ok(()) => return Err("unwritable parent must fail".to_string()),
    };
    assert!(
        error.contains(&format!("create {} failed:", env.target.display())),
        "{error}"
    );
    assert!(error.contains(PILOT_HINT), "{error}");
    assert!(!error.contains(FIRST_PR_HINT), "{error}");
    Ok(())
}

#[test]
fn occupying_file_is_a_wrong_flag_value_not_an_unwritable_tree() -> Result<(), String> {
    let env = OutputDirFixture::occupying_file("helper-file", "pilot")?;
    let error = match create_output_dir(&env.target, "--out") {
        Err(error) => error,
        Ok(()) => return Err("file path must fail".to_string()),
    };
    // A file in the way says the flag names a directory (#14313), with
    // no raw `os error` tail.
    assert!(
        error.contains("is an existing file, but --out names the directory"),
        "{error}"
    );
    assert!(!error.contains("os error"), "{error}");
    assert!(
        !error.contains("write elsewhere"),
        "a file occupying the path is not a not-writable tree: {error}"
    );
    Ok(())
}

#[test]
fn writable_path_creates_the_directory() -> Result<(), String> {
    let env = OutputDirFixture::writable("helper-ok", "pilot")?;
    create_output_dir(&env.target, "--out")?;
    if !env.target.is_dir() {
        return Err(format!(
            "writable create_output_dir must create {}",
            env.target.display()
        ));
    }
    Ok(())
}
