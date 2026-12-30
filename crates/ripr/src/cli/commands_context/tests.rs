#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

#[test]
fn a_metadata_failure_other_than_not_found_names_the_io_error() {
    let root = Path::new("fx");
    let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "sharing violation");
    let message = root_metadata_refusal(root, "check", &denied);
    assert!(message.contains("PermissionDenied"), "{message}");
    assert!(message.contains("sharing violation"), "{message}");
    assert!(!message.contains("is not a directory;"), "{message}");

    let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
    let message = root_metadata_refusal(root, "check", &missing);
    assert!(
        message.contains("is not a directory; pass the directory"),
        "{message}"
    );

    let file_parent = std::io::Error::new(std::io::ErrorKind::NotADirectory, "not a dir");
    let message = root_metadata_refusal(root, "check", &file_parent);
    assert!(
        message.contains("is not a directory; pass the directory"),
        "{message}"
    );
    assert!(!message.contains("could not be inspected"), "{message}");
}

struct Guard(std::path::PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_root(name: &str) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-4951-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root)
}

// #7781: the shared command-root gate refuses a checked-in `target` link
// that resolves outside the workspace, for every command that uses it.
#[cfg(unix)]
#[test]
fn command_root_refuses_target_symlink_escaping_the_workspace() -> Result<(), String> {
    let base = test_root("hostile-target")?;
    let _guard = Guard(base.clone());
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target")).map_err(|e| e.to_string())?;
    if std::env::var("RIPR_CACHE_DIR").is_ok_and(|value| !value.trim().is_empty()) {
        return Ok(());
    }
    let error = ensure_command_root(&ws, "agent brief")
        .err()
        .ok_or("hostile target link must be refused")?;
    assert!(
        error.starts_with("agent brief: refusing to write ripr output")
            && error.contains("RIPR_CACHE_DIR"),
        "{error}"
    );
    Ok(())
}

// #9127: `agent packet --json` writes the same terminal-safe refusal
// document as card/stub. A bidi/C1 character in the envelope stays raw
// after serde_json; the shared writer must spell it before stdout.
#[test]
fn packet_path_refusal_json_sanitizes_control_characters() -> Result<(), String> {
    let error = crate::core_error::CoreError::from("unknown seam \u{202e}probe:x\u{85}");
    let rendered = crate::output::limited_check::render_refusal_envelope(
        &crate::output::limited_check::RefusalEnvelopeContext {
            schema_version: crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION,
            scope: "repo",
            mode: None,
            root: Path::new("."),
            base: None,
        },
        &error,
    )?;
    assert!(
        rendered.contains('\u{202e}') && rendered.contains('\u{85}'),
        "packet envelope must still carry raw control/bidi characters before the writer: {rendered}"
    );
    // `refuse_json_envelope_checked` writes this prepared document through
    // `write_stdout_refusal_json` (the packet path). Assert the document
    // here so the unit test does not print JSON onto the harness stdout.
    let delivered = prepared_stdout_refusal_json(rendered);
    assert!(
        !delivered.contains('\u{202e}') && !delivered.contains('\u{85}'),
        "packet path must sanitize control/bidi characters: {delivered}"
    );
    assert!(
        delivered.contains("\\u202e") && delivered.contains("\\u0085"),
        "{delivered}"
    );
    assert!(delivered.ends_with('\n'), "{delivered:?}");
    let parsed: serde_json::Value =
        serde_json::from_str(&delivered).map_err(|err| err.to_string())?;
    assert_eq!(
        parsed["schema_version"],
        crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION
    );
    Ok(())
}

// Portable controls: names without trailing dots or spaces keep the
// generic refusal and acceptance on every platform.
#[test]
fn plain_directory_root_is_accepted() -> Result<(), String> {
    let root = test_root("plain-dir")?;
    let _guard = Guard(root.clone());
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    assert_eq!(ensure_command_root(&dir, "check"), Ok(()));
    Ok(())
}

#[test]
fn plain_missing_root_keeps_the_generic_refusal() -> Result<(), String> {
    let root = test_root("plain-missing")?;
    let _guard = Guard(root.clone());
    let missing = root.join("totally-missing-4951");
    let error = ensure_command_root(&missing, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("is not a directory"), "{error}");
    assert!(
        error.contains("pass the directory that contains"),
        "{error}"
    );
    assert!(!error.contains("Windows"), "{error}");
    Ok(())
}

#[test]
fn plain_existing_file_keeps_the_generic_refusal() -> Result<(), String> {
    let root = test_root("plain-file")?;
    let _guard = Guard(root.clone());
    let file = root.join("f.rs");
    std::fs::write(&file, b"x").map_err(|e| e.to_string())?;
    let error = ensure_command_root(&file, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("is not a directory"), "{error}");
    assert!(!error.contains("Windows"), "{error}");
    Ok(())
}

// Detection is syntactic and platform-scoped: plain names and directory
// references never count as stripped, on any platform.
#[test]
fn stripped_component_detection_rejects_plain_names_and_directory_references() {
    assert!(windows_stripped_components(Path::new("artifact.json")).is_empty());
    assert!(windows_stripped_components(Path::new("a/b.json")).is_empty());
    assert!(windows_stripped_components(Path::new(".")).is_empty());
    assert!(windows_stripped_components(Path::new("..")).is_empty());
    // A drive root carries no component name. `check-local-context`
    // forbids drive-letter path literals, so the shape is assembled
    // from parts.
    let drive_root = format!("{}\\", "F:");
    assert!(windows_stripped_components(Path::new(&drive_root)).is_empty());
}

#[cfg(windows)]
#[test]
fn stripped_component_detection_matches_final_and_interior_components() {
    // Assembled from parts for `check-local-context` (no drive-letter
    // path literals); the point is component scanning along the path.
    let typed = format!("{}/tmp/artifact.", "F:");
    assert_eq!(
        windows_stripped_components(Path::new(&typed)),
        vec!["artifact.".to_string()]
    );
    assert_eq!(
        windows_stripped_components(Path::new("x ")),
        vec!["x ".to_string()]
    );
    // #4958: an interior stripped component is detected even when the
    // final component is clean, and every stripped component is listed
    // when more than one strips.
    assert_eq!(
        windows_stripped_components(Path::new("a./b.json")),
        vec!["a.".to_string()]
    );
    assert_eq!(
        windows_stripped_components(Path::new("a./b./c.json")),
        vec!["a.".to_string(), "b.".to_string()]
    );
}

#[cfg(windows)]
#[test]
fn normalized_path_names_the_written_spelling() {
    assert_eq!(
        windows_normalized_path(Path::new("artifact."))
            .display()
            .to_string(),
        "artifact"
    );
    // Assembled from parts for `check-local-context` (no drive-letter
    // path literals): the interior `a.` normalizes, the rest is identity.
    let typed = format!("{}/tmp/a./b.json", "F:");
    assert_eq!(
        windows_normalized_path(Path::new(&typed))
            .display()
            .to_string(),
        format!("{}\\tmp\\a\\b.json", "F:")
    );
    assert_eq!(
        windows_normalized_path(Path::new("a/b.json"))
            .display()
            .to_string(),
        format!("a{}b.json", std::path::MAIN_SEPARATOR)
    );
}

// #4951: a typed trailing-dot root whose normalized sibling exists as a
// directory is accepted, and the rebind note names the real on-disk
// path the run will address.
#[cfg(windows)]
#[test]
fn windows_rebound_root_is_accepted_and_disclosed() -> Result<(), String> {
    let root = test_root("rebind")?;
    let _guard = Guard(root.clone());
    // std strips the trailing dot, so this creates the sibling `x`.
    std::fs::create_dir(root.join("x.")).map_err(|e| e.to_string())?;
    let typed = root.join("x.");
    assert_eq!(ensure_command_root(&typed, "check"), Ok(()));
    let note = windows_root_rebind_note(&typed, "check")
        .ok_or("rebind note missing for a stripped root")?;
    assert!(
        note.contains(&format!("check root {} rebinds to", typed.display())),
        "{note}"
    );
    assert!(
        note.contains("Windows strips trailing dots and spaces"),
        "{note}"
    );
    assert!(note.contains("\\x on this platform"), "{note}");
    Ok(())
}

// #4951: metadata resolves (to the stripped sibling `f`, a file), so the
// refusal names the resolution instead of the generic "not a directory".
#[cfg(windows)]
#[test]
fn windows_root_resolving_to_an_existing_file_names_the_condition() -> Result<(), String> {
    let root = test_root("resolves-to-file")?;
    let _guard = Guard(root.clone());
    // std strips the trailing dot, so this writes the sibling `f`.
    std::fs::write(root.join("f."), b"x").map_err(|e| e.to_string())?;
    let typed = root.join("f.");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(
        error.contains(&format!("check root {} resolves to ", typed.display())),
        "{error}"
    );
    assert!(
        error.contains(
            "which is not a directory on this platform (Windows strips trailing dots and spaces); pass a path without them"
        ),
        "{error}"
    );
    // The resolved entry is the stripped sibling, not the typed spelling.
    assert!(error.contains("\\f,"), "{error}");
    Ok(())
}

// #4951: nothing exists under the normalized name, so the refusal says
// the typed spelling cannot be addressed and names the normalized form.
#[cfg(windows)]
#[test]
fn windows_unaddressable_root_names_the_normalized_name() -> Result<(), String> {
    let root = test_root("unaddressable")?;
    let _guard = Guard(root.clone());
    let typed = root.join("x.");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("cannot be addressed as typed"), "{error}");
    assert!(
        error.contains("Windows strips trailing dots and spaces"),
        "{error}"
    );
    assert!(error.contains("\"x\""), "{error}");
    assert!(error.contains("pass a path without them"), "{error}");
    Ok(())
}

// Windows maps a file-typed parent to NotFound (ERROR_PATH_NOT_FOUND), so
// the normalized name genuinely has no directory under it there and the
// typed-name disclosure is literally true. The NotFound-only gate exists
// for every OTHER error kind (permissions, ...): those leave existence
// unknown, and claiming "does not exist" from them would be a false
// repair signal, so they keep the generic refusal.
#[cfg(windows)]
#[test]
fn windows_metadata_not_found_failure_names_the_normalized_name() -> Result<(), String> {
    let root = test_root("parent-is-file")?;
    let _guard = Guard(root.clone());
    std::fs::write(root.join("f.rs"), b"x").map_err(|e| e.to_string())?;
    let typed = root.join("f.rs").join("x.");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("cannot be addressed as typed"), "{error}");
    assert!(error.contains("\"x\""), "{error}");
    Ok(())
}

// Portable control (#4958): an interior layout with no stripped component
// keeps acceptance, no rebind note, and the generic refusal on every
// platform.
#[test]
fn plain_interior_layout_keeps_the_generic_behavior() -> Result<(), String> {
    let root = test_root("plain-interior")?;
    let _guard = Guard(root.clone());
    let child = root.join("x").join("child");
    std::fs::create_dir_all(&child).map_err(|e| e.to_string())?;
    assert_eq!(ensure_command_root(&child, "check"), Ok(()));
    assert_eq!(windows_root_rebind_note(&child, "check"), None);
    let missing = root.join("x").join("missing");
    let error = ensure_command_root(&missing, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("is not a directory"), "{error}");
    assert!(!error.contains("Windows"), "{error}");
    Ok(())
}

// #4958: an interior stripped component rebinds the whole lookup exactly
// like the landed final-component case — the run addresses <T>/x/child
// while <T>/x./child was typed — so the rebind note names the real
// on-disk path.
#[cfg(windows)]
#[test]
fn windows_interior_rebound_root_is_accepted_and_disclosed() -> Result<(), String> {
    let root = test_root("interior-rebind")?;
    let _guard = Guard(root.clone());
    // std strips the interior trailing dot, so this creates <T>/x/child.
    std::fs::create_dir_all(root.join("x.").join("child")).map_err(|e| e.to_string())?;
    let typed = root.join("x.").join("child");
    assert_eq!(ensure_command_root(&typed, "check"), Ok(()));
    let note = windows_root_rebind_note(&typed, "check")
        .ok_or("rebind note missing for an interior stripped component")?;
    assert!(
        note.contains(&format!("check root {} rebinds to", typed.display())),
        "{note}"
    );
    assert!(
        note.contains("Windows strips trailing dots and spaces"),
        "{note}"
    );
    // The resolved path is the normalized interior component's subtree,
    // not the typed spelling.
    assert!(note.contains("\\x\\child on this platform"), "{note}");
    Ok(())
}

// #4958: the interior component rebinds to the existing <T>/x, and the
// final `child` under it is a file, so the resolves-to refusal names the
// resolution instead of the generic "not a directory".
#[cfg(windows)]
#[test]
fn windows_interior_root_resolving_to_a_file_names_the_condition() -> Result<(), String> {
    let root = test_root("interior-resolves-to-file")?;
    let _guard = Guard(root.clone());
    std::fs::create_dir_all(root.join("x")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("x").join("child"), b"x").map_err(|e| e.to_string())?;
    let typed = root.join("x.").join("child");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(
        error.contains(&format!("check root {} resolves to ", typed.display())),
        "{error}"
    );
    assert!(
        error.contains(
            "which is not a directory on this platform (Windows strips trailing dots and spaces); pass a path without them"
        ),
        "{error}"
    );
    // The resolved entry is the normalized interior subtree, not the
    // typed spelling.
    assert!(error.contains("\\x\\child,"), "{error}");
    Ok(())
}

// #4958: the interior component rebinds to <T>/x but no `child` exists
// under it, so the NotFound refusal names the interior stripped component
// and its normalized form instead of keeping the generic refusal.
#[cfg(windows)]
#[test]
fn windows_interior_root_missing_leaf_names_the_stripped_component() -> Result<(), String> {
    let root = test_root("interior-missing")?;
    let _guard = Guard(root.clone());
    std::fs::create_dir_all(root.join("x")).map_err(|e| e.to_string())?;
    let typed = root.join("x.").join("child");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("cannot be addressed as typed"), "{error}");
    assert!(
        error.contains("Windows strips trailing dots and spaces"),
        "{error}"
    );
    assert!(error.contains("\"x.\" normalizes to \"x\""), "{error}");
    assert!(error.contains("pass a path without them"), "{error}");
    Ok(())
}

// #4958: when interior AND final components are stripped, the NotFound
// refusal names both rebinds in typed order.
#[cfg(windows)]
#[test]
fn windows_interior_and_final_stripped_names_both_components() -> Result<(), String> {
    let root = test_root("interior-and-final")?;
    let _guard = Guard(root.clone());
    let typed = root.join("x.").join("y.");
    let error = ensure_command_root(&typed, "check")
        .err()
        .unwrap_or_default();
    assert!(error.contains("cannot be addressed as typed"), "{error}");
    assert!(error.contains("\"x.\" normalizes to \"x\""), "{error}");
    assert!(error.contains("\"y.\" normalizes to \"y\""), "{error}");
    assert!(error.contains("pass a path without them"), "{error}");
    Ok(())
}

// Probe child for `stdout_publication_is_captured_in_test_builds`: it
// publishes a marker document through the shared stdout owner. Inside a
// captured harness run the bytes must land in libtest's capture buffer —
// dropped for a passing test — never in the piped stdout the parent reads.
#[test]
fn stdout_capture_probe_writes_a_document() -> Result<(), String> {
    write_stdout_chunked("{\"probe\":\"stdout-capture\",\"run_status\":\"captured\"}\n")
}

// The fail-closed windows-advisory summarizer parses `test NAME ... ok`
// rows out of the streamed cargo log (#9272). libtest intercepts only the
// macro publication route, so raw Write-handle stdout bytes from an
// in-process command run interleave with a concurrent row and the
// summarizer refuses the whole run as an unrecognized observation
// (nightly 41778491177, run 1: `test cli::commands::check::tests::
// enclosing_workspace_does_not_claim_a_nested_repository ... {`). The
// test-build owners route through the capture-aware macro path; this pin
// re-executes this test harness as a child whose stdout is a pipe (the
// established re-exec pattern: git.rs flood/hang, cli_smoke stdin_probe)
// and fails when document bytes escape into it. Renaming a pinned child
// test requires renaming its exact name here with it.
#[test]
fn stdout_publication_is_captured_in_test_builds() -> Result<(), String> {
    let harness = std::env::current_exe()
        .map_err(|err| format!("resolve the current test harness: {err}"))?;
    let children: [(&str, &[&str]); 2] = [
        (
            // Direct call into the shared publication owner.
            "cli::commands_context::tests::stdout_capture_probe_writes_a_document",
            &["\"probe\":\"stdout-capture\"", "run_status"],
        ),
        (
            // The real streamed repo-exposure publication site.
            "cli::commands::check::tests::check_repo_exposure_json_streams_output",
            &["\"content_sha256\"", "\"seam_kind\""],
        ),
    ];
    for (child_test, markers) in children {
        let output = std::process::Command::new(&harness)
            .args(["--exact", child_test, "--test-threads=1"])
            // The pin is about capture; an ambient nocapture switch would
            // print the marker through the macro route and false-fail it.
            .env_remove("RUST_TEST_NOCAPTURE")
            .output()
            .map_err(|err| format!("spawn capture child harness for {child_test}: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "capture child harness failed for {child_test} ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        // The exact success row, not the summary line: `test result: ok`
        // also follows an ignored child, which would false-pass the pin.
        let success_row = format!("test {child_test} ... ok");
        if !stdout.contains(&success_row) {
            return Err(format!(
                "the pinned child test did not pass in the child harness (rename it here with the source): {stdout}"
            ));
        }
        for marker in markers {
            if stdout.contains(marker) {
                return Err(format!(
                    "raw document bytes escaped libtest capture into the child harness stdout (marker {marker} present); \
                         the test-build stdout publication must keep the capture-aware macro route (see write_stdout_chunked): {stdout}"
                ));
            }
        }
    }
    Ok(())
}

/// #18989: the note fires only for a relative input that is absent as typed
/// and present under a root that is not the current directory.
#[test]
fn inputs_found_only_under_root_names_the_path_that_works() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-input-under-root-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(root.join("sub")).map_err(|err| err.to_string())?;
    let name = format!("only-under-root-{}.json", std::process::id());
    std::fs::write(root.join(&name), "{}").map_err(|err| err.to_string())?;
    // Present under the root and, as typed, in the test's own directory.
    std::fs::write(root.join("Cargo.toml"), "").map_err(|err| err.to_string())?;
    if !Path::new("Cargo.toml").exists() {
        return Err("control: the test directory holds a Cargo.toml".to_string());
    }
    // Present under the root, typed with a `..` step.
    let stepped = Path::new("sub").join("..").join(&name);
    let relative = Path::new(&name);
    let absolute = root.join(&name);

    let notes = inputs_found_only_under_root(
        &root,
        &[
            ("--baseline", Some(relative)),
            // Absent in both places, present as typed, typed with `..`,
            // absolute, a directory, and not supplied.
            ("--current", Some(Path::new("absent-everywhere.json"))),
            ("--from", Some(Path::new("Cargo.toml"))),
            ("--history", Some(stepped.as_path())),
            ("--gate", Some(absolute.as_path())),
            ("--delta", Some(Path::new("sub"))),
            ("--coverage", None),
        ],
    );
    let _ = std::fs::remove_dir_all(&root);
    let [note] = notes.as_slice() else {
        return Err(format!("expected one note, got {notes:?}"));
    };
    if !note.contains("--baseline")
        || !note.contains(&crate::output::path::human_path(&absolute))
        || !note.contains("current directory")
        || note.contains("Cargo.toml")
    {
        return Err(format!(
            "the note names the flag and the working path: {note}"
        ));
    }
    // The current directory as root: the typed path is the root path.
    if !inputs_found_only_under_root(Path::new("."), &[("--baseline", Some(relative))]).is_empty() {
        return Err("no note when the root is the current directory".to_string());
    }
    Ok(())
}
