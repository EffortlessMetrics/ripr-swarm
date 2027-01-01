#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

// Regression guard for #2449: the agent-brief `--files` and `--brief-diff`
// confinement helpers must reject paths that escape the workspace root.
// The helpers are private, so the tests live in this module.

/// Create a unique temp dir for one test and return its path. Mirrors the
/// pattern in `analysis/path.rs` tests.
struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    fn new(label: &str) -> Self {
        let suffix = crate::testing::unique_temp_suffix();
        let path = std::env::temp_dir().join(format!("ripr-agent-brief-{label}-{suffix}"));
        let _ = std::fs::create_dir_all(&path);
        Self { path }
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn confine_agent_brief_file_path_accepts_in_root_relative() -> Result<(), String> {
    let dir = ScratchDir::new("in-root");
    let confined = confine_agent_brief_file_path(&dir.path, Path::new("src/lib.rs"))?;
    assert_eq!(confined, PathBuf::from("src/lib.rs"));
    Ok(())
}

#[test]
fn confine_agent_brief_file_path_strips_root_prefix() -> Result<(), String> {
    let dir = ScratchDir::new("prefix");
    // An absolute path under root should be stripped to its relative tail.
    let absolute = dir.path.join("src/lib.rs");
    let confined = confine_agent_brief_file_path(&dir.path, &absolute)?;
    assert_eq!(confined, PathBuf::from("src/lib.rs"));
    Ok(())
}

#[test]
fn confine_agent_brief_file_path_rejects_parent_traversal() -> Result<(), String> {
    let dir = ScratchDir::new("traversal");
    let Err(err) = confine_agent_brief_file_path(&dir.path, Path::new("../outside.rs")) else {
        return Err("parent traversal should be rejected".to_string());
    };
    assert!(
        err.contains("must stay under root"),
        "unexpected error: {err}"
    );
    Ok(())
}

#[test]
fn confine_agent_brief_file_path_rejects_empty_after_normalization() -> Result<(), String> {
    let dir = ScratchDir::new("empty");
    let Err(err) = confine_agent_brief_file_path(&dir.path, Path::new(".")) else {
        return Err("a path that normalizes to empty should be rejected".to_string());
    };
    assert!(
        err.contains("empty after normalization"),
        "unexpected error: {err}"
    );
    Ok(())
}

#[test]
fn confine_agent_brief_file_path_root_path_normalizes_to_safe_relative() -> Result<(), String> {
    let dir = ScratchDir::new("root-normalize");
    // Passing the root directory itself: the root prefix is stripped,
    // leaving a safe non-traversal relative (or rejected as empty).
    // The contract under test is: no escape path reaches downstream.
    let result = confine_agent_brief_file_path(&dir.path, &dir.path);
    match result {
        Ok(confined) => {
            let path = confined.to_string_lossy();
            assert!(
                !path.contains(".."),
                "root path should not produce an escape: {path}"
            );
            assert!(
                !path.is_empty(),
                "root path should not normalize to empty without an error"
            );
        }
        Err(err) => assert!(
            err.contains("empty after normalization") || err.contains("must stay under root"),
            "unexpected error: {err}"
        ),
    }
    Ok(())
}

#[test]
fn validate_agent_brief_diff_path_accepts_in_root_file() -> Result<(), String> {
    let dir = ScratchDir::new("diff-in-root");
    let diff_file = dir.path.join("change.diff");
    std::fs::write(&diff_file, "diff content").map_err(|err| err.to_string())?;
    // The Ok contract is what we test: an in-root diff file must be
    // accepted. We do not assert on the canonicalized path's prefix
    // because canonicalize may rewrite the temp-dir prefix on Windows.
    let confined = validate_agent_brief_diff_path(&dir.path, Path::new("change.diff"))?;
    assert!(
        !confined.to_string_lossy().contains(".."),
        "accepted path should not contain traversal: {confined:?}"
    );
    Ok(())
}

#[test]
fn validate_agent_brief_diff_path_rejects_outside_root() -> Result<(), String> {
    let inside = ScratchDir::new("diff-inside");
    let outside = ScratchDir::new("diff-outside");
    let foreign = outside.path.join("secret.diff");
    std::fs::write(&foreign, "secret").map_err(|err| err.to_string())?;
    let Err(err) = validate_agent_brief_diff_path(&inside.path, &foreign) else {
        return Err("a diff file outside root should be rejected".to_string());
    };
    assert!(
        err.contains("must stay under root"),
        "unexpected error: {err}"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn validate_agent_brief_diff_path_rejects_symlink_escape() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let inside = ScratchDir::new("symlink-inside");
    let outside = ScratchDir::new("symlink-outside");
    let target = outside.path.join("secret.diff");
    std::fs::write(&target, "secret").map_err(|err| err.to_string())?;
    let link = inside.path.join("linked.diff");
    symlink(&target, &link).map_err(|err| err.to_string())?;
    let Err(err) = validate_agent_brief_diff_path(&inside.path, Path::new("linked.diff")) else {
        return Err("a symlink escaping root should be rejected".to_string());
    };
    assert!(
        err.contains("must stay under root"),
        "unexpected error: {err}"
    );
    Ok(())
}

/// #4307: a receipt whose verify artifact is missing must name its
/// producer, and the named producer's redirect must land exactly where
/// this receipt looked, so following the hint writes the looked-for file.
#[test]
fn missing_receipt_verify_error_names_the_producing_command() -> Result<(), String> {
    let dir = ScratchDir::new("receipt-verify-missing");
    let verify_input = crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT;
    let Err(err) = validate_agent_receipt_verify_path(&dir.path, Path::new(verify_input)) else {
        return Err("a missing verify artifact must fail the receipt".to_string());
    };
    assert!(
        err.contains(&format!(
            "agent receipt --verify-json {verify_input} does not exist"
        )),
        "error must name the missing receipt input: {err}"
    );
    let Some(producer) = err.split("produce it with: ").nth(1) else {
        return Err("error must name the producing command".to_string());
    };
    assert!(
        producer.contains("--before target/ripr/workflow/before.repo-exposure.json")
            && producer.contains("--after target/ripr/workflow/after.repo-exposure.json"),
        "producer must verify the workflow loop snapshots: {producer}"
    );
    let Some((route, redirect)) = producer.split_once(" > ") else {
        return Err("producer must persist its output".to_string());
    };
    let redirect = redirect
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .replace('\\', "/");
    assert!(
        route.starts_with("ripr agent verify ") && redirect.ends_with(verify_input),
        "producer redirect {redirect} must land on the receipt input {verify_input}"
    );
    Ok(())
}

/// #4307 boundary: the producer hint is only real for the workflow
/// artifact the dispatch loop owns. A custom verify path's producing
/// snapshot pair is unknowable at the receipt, and naming the workflow
/// pair for it would steer the caller at a comparison they never asked
/// for (review thread on this PR).
#[test]
fn missing_custom_receipt_verify_error_names_no_unrelated_producer() -> Result<(), String> {
    let dir = ScratchDir::new("receipt-verify-custom-missing");
    let Err(err) =
        validate_agent_receipt_verify_path(&dir.path, Path::new("comparisons/verify.json"))
    else {
        return Err("a missing custom verify artifact must fail the receipt".to_string());
    };
    assert!(
        err.contains("agent receipt --verify-json comparisons/verify.json does not exist"),
        "error must name the missing receipt input: {err}"
    );
    assert!(
        !err.contains("produce it with:")
            && !err.contains("target/ripr/workflow/before.repo-exposure.json"),
        "a custom path must not inherit the workflow producer hint: {err}"
    );
    Ok(())
}

/// #4480: a character device reports length 0, so the old metadata
/// pre-check let the unbounded read run forever on `/dev/zero`. The device is
/// now refused as a non-regular file before it is opened, so no byte of it is
/// read.
#[cfg(unix)]
#[test]
fn read_agent_verify_snapshot_refuses_endless_device() -> Result<(), String> {
    let Err(error) = read_agent_verify_snapshot(Path::new("/dev/zero"), "before") else {
        return Err("an endless device snapshot must be refused".to_string());
    };
    assert!(
        error.contains("read agent verify before snapshot /dev/zero failed")
            && error.contains("not a regular file"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[test]
fn read_agent_verify_snapshot_rejects_oversized_input() -> Result<(), String> {
    let dir = ScratchDir::new("verify-oversize");
    let oversized = dir.path.join("oversized.repo-exposure.json");
    let file = std::fs::File::create(&oversized)
        .map_err(|err| format!("create oversize fixture: {err}"))?;
    // A sparse extension past the limit: cheap to create, and the
    // metadata check must reject before any bytes are read.
    file.set_len(crate::bounded_input::MAX_CLI_INPUT_BYTES + 1)
        .map_err(|err| format!("size oversize fixture: {err}"))?;
    let Err(error) = read_agent_verify_snapshot(&oversized, "before") else {
        return Err("an oversized snapshot must be rejected".to_string());
    };
    assert!(
        error.contains("exceeds") && error.contains("byte input limit"),
        "unexpected error: {error}"
    );
    let small = dir.path.join("small.repo-exposure.json");
    std::fs::write(&small, "{}").map_err(|err| format!("write small fixture: {err}"))?;
    let contents = read_agent_verify_snapshot(&small, "before")?;
    assert_eq!(contents, "{}");
    Ok(())
}

#[test]
fn agent_brief_lines_from_diff_does_not_embed_traversal_paths() -> Result<(), String> {
    // A crafted diff with a `+++ b/../escape.rs` marker. The diff parser's
    // confinement (parse_new_path_marker → confine_to_relative_path)
    // strips the `..` component, so the file survives as `escape.rs`.
    // The lines-from-diff helper then normalizes that safe path. This test
    // pins that no `..` traversal component reaches the brief lines,
    // regardless of whether the parser keeps or drops the file.
    let dir = ScratchDir::new("diff-traversal");
    let diff_text = "diff --git a/src/lib.rs b/../escape.rs\n--- a/src/lib.rs\n+++ b/../escape.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let lines = agent_brief_lines_from_diff(&dir.path, diff_text);
    for line in &lines {
        let path_str = line.file.to_string_lossy();
        assert!(
            !path_str.contains(".."),
            "escape path leaked into brief lines: {path_str}"
        );
    }
    Ok(())
}

/// A dangling `ripr.toml` is present but unreadable: the receipt fingerprint
/// must fail closed rather than record the same `None` as a missing file.
#[cfg(unix)]
#[test]
fn dangling_ripr_toml_symlink_is_present_not_built_in_defaults() -> Result<(), String> {
    let dir = ScratchDir::new("dangling-config");
    match agent_receipt_config_fingerprint(&dir.path)? {
        None => {}
        Some(fingerprint) => {
            return Err(format!(
                "an absent ripr.toml must record no fingerprint, not {fingerprint}"
            ));
        }
    }

    std::os::unix::fs::symlink("no-such-target.toml", dir.path.join("ripr.toml"))
        .map_err(|error| error.to_string())?;
    let load_error = match crate::config::load_for_root(&dir.path) {
        Ok(_) => {
            return Err("load_for_root must refuse a dangling ripr.toml".to_string());
        }
        Err(error) => error,
    };
    if !load_error.contains("ripr.toml") {
        return Err(format!(
            "load_for_root must name ripr.toml for a dangling link: {load_error}"
        ));
    }
    match agent_receipt_config_fingerprint(&dir.path) {
        Ok(None) => {
            Err("a dangling ripr.toml must not fingerprint as absent built-in defaults".to_string())
        }
        Ok(Some(fingerprint)) => Err(format!(
            "a dangling ripr.toml must not fingerprint as readable: {fingerprint}"
        )),
        Err(error) if error.contains("ripr.toml") => Ok(()),
        Err(error) => Err(format!(
            "a dangling ripr.toml must name ripr.toml when unread: {error}"
        )),
    }
}

/// A `PermissionDenied` lookup is not absence. Presence-first mapping of
/// `config_present_at_root == false` to `Ok(None)` would record built-in
/// defaults when `symlink_metadata` cannot even name the entry.
#[cfg(unix)]
#[test]
fn unreadable_ripr_toml_lookup_is_not_built_in_defaults() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = ScratchDir::new("unreadable-config-lookup");
    std::fs::write(dir.path.join("ripr.toml"), "mode = \"advisory\"\n")
        .map_err(|error| error.to_string())?;
    match agent_receipt_config_fingerprint(&dir.path)? {
        Some(_) => {}
        None => {
            return Err(
                "a readable ripr.toml must fingerprint instead of recording absence".to_string(),
            );
        }
    }

    struct RestoreMode(std::path::PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }
    let _restore = RestoreMode(dir.path.clone());
    std::fs::set_permissions(&dir.path, std::fs::Permissions::from_mode(0o000))
        .map_err(|error| format!("chmod root 000: {error}"))?;
    // Probe the OS independently of the code under test, so a wrong
    // implementation cannot declare the denial ineffective for itself.
    // A privileged process can still traverse mode 000; skip visibly
    // rather than fail production behavior that stays correct for
    // unprivileged users.
    let denied = crate::testing::access_denial::denied_by_permission(std::fs::symlink_metadata(
        dir.path.join("ripr.toml"),
    ))?;
    if crate::testing::access_denial::skip_unless_denied(
        "unreadable_ripr_toml_lookup_is_not_built_in_defaults",
        denied,
    ) {
        return Ok(());
    }
    match agent_receipt_config_fingerprint(&dir.path) {
        Ok(None) => Err(
            "an unreadable ripr.toml lookup must not fingerprint as absent built-in defaults"
                .to_string(),
        ),
        Ok(Some(_)) => Err(
            "an unreadable ripr.toml lookup must not fingerprint as if it were readable"
                .to_string(),
        ),
        Err(error) if error.contains("ripr.toml") => Ok(()),
        Err(error) => Err(format!(
            "an unreadable ripr.toml lookup must name ripr.toml: {error}"
        )),
    }
}

#[test]
fn agent_root_identity_never_empty_for_current_dir_spellings() {
    // #18301: `--root ./` used to strip to an empty provenance repo_root.
    assert_eq!(agent_root_identity_for_host("./", false), ".");
    assert_eq!(agent_root_identity_for_host(".", false), ".");
    assert_eq!(agent_root_identity_for_host("", false), ".");
    assert_eq!(agent_root_identity_for_host(".\\", true), ".");
    assert_eq!(agent_root_identity_for_host("./", true), ".");
    // Non-empty roots keep the existing single leading `./` omission, and
    // Unix filename backslashes are not rewritten.
    assert_eq!(agent_root_identity_for_host("./sub", false), "sub");
    assert_eq!(
        agent_root_identity_for_host("/abs/root", false),
        "/abs/root"
    );
    assert_eq!(agent_root_identity_for_host("a\\b", false), "a\\b");
    assert_eq!(agent_root_identity_path(Path::new("./")), ".");
}

/// #16230: Git may match an edited function's old end with the end of the code
/// appended after it. `ripr check` reads that end as unchanged (#21997), so
/// pilot and the agent brief must not count its lines (7 and 8) as changed.
/// The appended function's own end (12 and 13) takes their place.
#[test]
fn an_edited_functions_unchanged_end_is_no_changed_line() -> Result<(), String> {
    let source = "pub struct S(pub Vec<u32>);\n\n\n\npub fn add(s: &mut S, n: u32) -> Result<(), String> {\n    s.0.push(n + 1);\n    Ok(())\n}\n\nfn cut(s: &mut S, n: usize) -> Result<(), String> {\n    s.0.truncate(n);\n    Ok(())\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,6 +3,11 @@ pub struct S(pub Vec<u32>);\n \n \n pub fn add(s: &mut S, n: u32) -> Result<(), String> {\n-    s.0.push(n);\n+    s.0.push(n + 1);\n+    Ok(())\n+}\n+\n+fn cut(s: &mut S, n: usize) -> Result<(), String> {\n+    s.0.truncate(n);\n     Ok(())\n }\n";
    let dir = ScratchDir::new("function-end");
    let changed = |label: &str| -> Result<(Vec<usize>, Vec<usize>), String> {
        let (lines, _) = agent_brief_checked_lines_from_diff(&dir.path, diff)
            .map_err(|error| format!("{label}: {error}"))?;
        let brief = lines.iter().map(|line| line.line).collect();
        let pilot =
            match crate::output::pilot::PilotCurrentChange::from_diff_text(&dir.path, None, diff) {
                crate::output::pilot::PilotCurrentChange::Changed { lines, .. } => {
                    lines.into_values().flatten().collect()
                }
                other => return Err(format!("{label}: expected a change, got {other:?}")),
            };
        Ok((brief, pilot))
    };
    // Without the file the diff is all there is, and it is read as Git wrote it.
    let raw = vec![6, 7, 8, 9, 10, 11];
    assert_eq!(changed("no file")?, (raw.clone(), raw.clone()));

    std::fs::create_dir_all(dir.path.join("src")).map_err(|error| error.to_string())?;
    let file = dir.path.join("src/lib.rs");
    std::fs::write(&file, source).map_err(|error| error.to_string())?;
    let read = vec![6, 9, 10, 11, 12, 13];
    assert_eq!(changed("file")?, (read.clone(), read));

    // A file that is not the diff's new side decides nothing.
    std::fs::write(&file, source.replace("n + 1", "n + 2")).map_err(|error| error.to_string())?;
    assert_eq!(changed("other file")?, (raw.clone(), raw));
    Ok(())
}
