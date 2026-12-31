#![cfg(not(ripr_lib_test_skip = "atomic_file"))]
use super::{
    CreateNewError, STALE_TEMP_GRACE, TEMP_FILE_SEQUENCE, create_new, is_stranded_temp_name,
    sweep_stale_temp_files, write, write_cache,
};
use super::{ErrorPathPolicy, ReplaceFailure, Stage, map_replace_failure};
// `ensure_default_output_contained_with` is called by tests on every
// platform, so its import is unconditional: gating it to unix left the
// Windows test build without the function (#9339).
use super::ensure_default_output_contained_with;
// Only the unix symlink-escape test calls this one; unconditional, it is an
// unused import (`-D warnings`) in the Windows test build.
#[cfg(unix)]
use super::ensure_relative_output_contained_in;
use std::path::{Path, PathBuf};

fn isolated_dir(label: &str) -> PathBuf {
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-atomic-file-{label}-{}-{sequence}",
        std::process::id()
    ))
}

fn directory_failure(root: &Path) -> Result<String, String> {
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root)
        .map_err(|err| format!("fixture directory setup failed: {err}"))?;
    let blocker = root.join("blocker");
    std::fs::write(&blocker, b"not a directory")
        .map_err(|err| format!("fixture blocker setup failed: {err}"))?;
    let destination = blocker.join("entry.json");
    let Err(error) = write_cache(&destination, b"cache", "test cache") else {
        return Err("a cache path below a regular file unexpectedly succeeded".to_string());
    };
    let _ = std::fs::remove_dir_all(root);
    Ok(error)
}

#[test]
fn cache_directory_error_omits_host_paths() -> Result<(), String> {
    let root = isolated_dir("cache-directory-path-sentinel");
    let error = directory_failure(&root)?;
    assert!(
        error.starts_with("failed to create test cache directory:"),
        "unexpected error: {error}"
    );
    assert!(
        !error.contains(root.to_string_lossy().as_ref()),
        "cache error leaked root {}: {error}",
        root.display()
    );
    assert!(
        !error.contains("blocker"),
        "cache error leaked path: {error}"
    );
    assert!(
        !error.contains("entry.json"),
        "cache error leaked path: {error}"
    );
    Ok(())
}

#[test]
fn cache_finalize_error_omits_host_paths() -> Result<(), String> {
    let root = isolated_dir("cache-finalize-path-sentinel");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("fixture directory setup failed: {err}"))?;
    let destination = root.join("existing-directory");
    std::fs::create_dir(&destination)
        .map_err(|err| format!("fixture destination setup failed: {err}"))?;
    let Err(error) = write_cache(&destination, b"cache", "test cache") else {
        return Err("publishing a cache file over a directory unexpectedly succeeded".to_string());
    };
    assert!(
        error.starts_with("failed to finalize test cache:"),
        "unexpected error: {error}"
    );
    assert!(
        !error.contains(root.to_string_lossy().as_ref()),
        "cache error leaked root {}: {error}",
        root.display()
    );
    assert!(
        !error.contains("existing-directory"),
        "cache error leaked destination: {error}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn durable_write_finalize_error_retains_path_context() -> Result<(), String> {
    let root = isolated_dir("durable-finalize-path-sentinel");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("fixture directory setup failed: {err}"))?;
    let destination = root.join("existing-directory");
    std::fs::create_dir(&destination)
        .map_err(|err| format!("fixture destination setup failed: {err}"))?;
    let Err(error) = write(&destination, b"artifact", "test artifact") else {
        return Err(
            "publishing an artifact file over a directory unexpectedly succeeded".to_string(),
        );
    };
    assert!(
        error.starts_with("failed to finalize test artifact "),
        "unexpected error: {error}"
    );
    assert!(
        error.ends_with(
            ": the destination is a directory, not a file; pass a file path, such as one \
                 inside that directory"
        ),
        "a directory destination must be named without the host errno: {error}"
    );
    assert!(
        error.contains(destination.to_string_lossy().as_ref()),
        "durable-write error lost destination {}: {error}",
        destination.display()
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn equivalent_roots_produce_equivalent_cache_directory_errors() -> Result<(), String> {
    let first = isolated_dir("equivalent-root-a");
    let second = isolated_dir("equivalent-root-b");
    let first_error = directory_failure(&first)?;
    let second_error = directory_failure(&second)?;
    assert_eq!(first_error, second_error);
    Ok(())
}

fn temp_leftovers(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| format!("read_dir: {err}"))? {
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
fn occupied_staging_name_is_not_removed() -> Result<(), String> {
    let dir = isolated_dir("occupied-staging");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let path = dir.join("report.json");
    let staging = dir.join("occupied.tmp");
    std::fs::write(&path, b"previous").map_err(|err| err.to_string())?;
    std::fs::write(&staging, b"another writer").map_err(|err| err.to_string())?;
    let outcome = super::publish_staged(&path, &staging, true, super::Publish::Replace, |_| {
        Err(std::io::Error::other("fill must not run"))
    });
    let staging_contents = std::fs::read(&staging);
    let destination_contents = std::fs::read(&path);
    let _ = std::fs::remove_dir_all(&dir);
    let Err(failure) = outcome else {
        return Err("occupied staging name was accepted".to_string());
    };
    assert!(matches!(failure.stage, super::Stage::CreateTemp));
    assert_eq!(failure.error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(
        staging_contents.map_err(|err| err.to_string())?,
        b"another writer"
    );
    assert_eq!(
        destination_contents.map_err(|err| err.to_string())?,
        b"previous"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn occupied_staging_symlink_is_not_removed_or_followed() -> Result<(), String> {
    let dir = isolated_dir("occupied-staging-link");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let target = dir.join("keep");
    let staging = dir.join("occupied.tmp");
    let destination = dir.join("report.json");
    std::fs::write(&target, b"keep").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&target, &staging).map_err(|err| err.to_string())?;
    let outcome = super::publish_staged(
        &destination,
        &staging,
        true,
        super::Publish::NoReplace,
        |_| Err(std::io::Error::other("fill must not run")),
    );
    let link_kept = staging
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_symlink());
    let target_contents = std::fs::read(&target);
    let destination_created = destination.exists();
    let _ = std::fs::remove_dir_all(&dir);
    let Err(failure) = outcome else {
        return Err("occupied staging symlink was accepted".to_string());
    };
    assert!(matches!(failure.stage, super::Stage::CreateTemp));
    assert_eq!(failure.error.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(link_kept, "another writer's staging symlink was removed");
    assert_eq!(target_contents.map_err(|err| err.to_string())?, b"keep");
    assert!(!destination_created);
    Ok(())
}

#[test]
fn failed_stream_leaves_previous_or_absent_destination_and_no_partial() -> Result<(), String> {
    use std::io::Write as _;
    let dir = isolated_dir("failed-stream");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    for existing in [false, true] {
        let path = dir.join("report.json");
        if existing {
            std::fs::write(&path, b"previous").map_err(|err| err.to_string())?;
        }
        let outcome = super::replace_streamed(&path, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("injected write failure"))
        });
        let Err(error) = outcome else {
            return Err("failed stream was published".to_string());
        };
        assert_eq!(error.to_string(), "injected write failure");
        if existing {
            assert_eq!(
                std::fs::read(&path).map_err(|err| err.to_string())?,
                b"previous"
            );
        } else {
            assert!(!path.exists(), "failed stream created a destination");
        }
        assert!(temp_leftovers(&dir)?.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn create_new_publishes_once_and_never_replaces() -> Result<(), String> {
    let dir = isolated_dir("create-new");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("setup: {err}"))?;
    let path = dir.join("ripr.toml");
    create_new(&path, b"first\n").map_err(|err| format!("first create: {err:?}"))?;
    let second = create_new(&path, b"second\n");
    let contents = std::fs::read(&path).map_err(|err| format!("read: {err}"));
    let leftovers = temp_leftovers(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    match second {
        Err(CreateNewError::Link(err)) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        other => return Err(format!("an existing file must refuse the link: {other:?}")),
    }
    assert_eq!(contents?, b"first\n");
    assert_eq!(leftovers?, Vec::<String>::new());
    Ok(())
}

#[cfg(unix)]
#[test]
fn create_new_refuses_a_dangling_symlink() -> Result<(), String> {
    let dir = isolated_dir("create-new-dangling");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("setup: {err}"))?;
    let target = dir.join("missing-target");
    let link = dir.join("ripr.toml");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| format!("symlink: {err}"))?;
    let outcome = create_new(&link, b"body\n");
    let target_created = target.exists();
    let _ = std::fs::remove_dir_all(&dir);
    match outcome {
        Err(CreateNewError::Link(err)) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        other => {
            return Err(format!(
                "a dangling symlink must refuse the link: {other:?}"
            ));
        }
    }
    assert!(
        !target_created,
        "create_new wrote through a dangling symlink"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn replacing_a_symlink_does_not_copy_its_target_permissions() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = isolated_dir("replace-symlink-mode");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("setup: {err}"))?;
    let target = dir.join("target");
    std::fs::write(&target, b"keep").map_err(|err| format!("seed: {err}"))?;
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))
        .map_err(|err| format!("chmod: {err}"))?;
    let link = dir.join("report.json");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| format!("symlink: {err}"))?;
    let probe = dir.join("probe");
    std::fs::write(&probe, b"").map_err(|err| format!("probe: {err}"))?;
    let default_mode = std::fs::metadata(&probe)
        .map_err(|err| format!("stat probe: {err}"))?
        .permissions()
        .mode()
        & 0o777;
    let outcome = write(&link, b"new", "test");
    let mode = std::fs::symlink_metadata(&link)
        .map(|metadata| (metadata.is_file(), metadata.permissions().mode() & 0o777));
    let kept = std::fs::read(&target);
    let _ = std::fs::remove_dir_all(&dir);
    outcome?;
    let (is_file, mode) = mode.map_err(|err| format!("stat: {err}"))?;
    assert!(is_file, "the link must be replaced by a regular file");
    assert_eq!(
        mode, default_mode,
        "the replacement took the link target's mode"
    );
    assert_eq!(kept.map_err(|err| format!("read target: {err}"))?, b"keep");
    Ok(())
}

#[test]
fn cache_mutation_suppression_is_scoped_to_its_directory_and_guard() -> Result<(), String> {
    let root = isolated_dir("suppressed-cache");
    let guarded = root.join("guarded");
    let sibling = root.join("sibling");
    {
        let _suppressed = super::CacheMutationSuppressed::under(&guarded);
        super::write_cache(&guarded.join("entry.json"), b"{}", "test")?;
        super::write_cache_streamed(&guarded.join("streamed.json"), "test", |file| {
            std::io::Write::write_all(file, b"{}")
        })?;
        assert!(
            !guarded.exists(),
            "a suppressed cache directory must not be created or written"
        );
        super::write_cache(&sibling.join("entry.json"), b"{}", "test")?;
        assert!(
            sibling.join("entry.json").is_file(),
            "another directory stays writable"
        );
    }
    super::write_cache(&guarded.join("entry.json"), b"{}", "test")?;
    assert!(
        guarded.join("entry.json").is_file(),
        "dropping the guard restores writes"
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

#[test]
fn stranded_temp_names_match_only_what_this_module_creates() {
    assert!(is_stranded_temp_name(
        ".ripr-atomic-4005-1791089158714468105-0.tmp"
    ));
    for other in [
        "entry.json",
        ".ripr-atomic-.tmp",
        ".ripr-atomic-1-2.tmp",
        ".ripr-atomic-1-2-3-4.tmp",
        ".ripr-atomic-a-2-3.tmp",
        ".ripr-atomic-1-2-3.tmp.bak",
        "ripr-atomic-1-2-3.tmp",
        ".ripr-atomic-1--3.tmp",
    ] {
        assert!(!is_stranded_temp_name(other), "{other}");
    }
}

#[test]
fn sweep_removes_only_old_matching_regular_files() -> Result<(), String> {
    let root = isolated_dir("sweep");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let stale = root.join(".ripr-atomic-1-2-3.tmp");
    let entry = root.join("entry.json");
    let lookalike_dir = root.join(".ripr-atomic-4-5-6.tmp");
    let foreign = root.join(".ripr-atomic-notes.tmp");
    std::fs::write(&stale, b"x").map_err(|err| err.to_string())?;
    std::fs::write(&entry, b"{}").map_err(|err| err.to_string())?;
    std::fs::write(&foreign, b"mine").map_err(|err| err.to_string())?;
    std::fs::create_dir(&lookalike_dir).map_err(|err| err.to_string())?;

    let now = std::time::SystemTime::now();
    // Within the grace period nothing is removed: the file may belong
    // to a live writer in another process.
    assert_eq!(sweep_stale_temp_files(&root, now, STALE_TEMP_GRACE), 0);
    assert!(stale.exists());

    let later = now + STALE_TEMP_GRACE + std::time::Duration::from_mins(1);
    assert_eq!(sweep_stale_temp_files(&root, later, STALE_TEMP_GRACE), 1);
    assert!(!stale.exists(), "old stranded temp file must be removed");
    assert!(entry.exists(), "entries are never swept");
    assert!(foreign.exists(), "non-matching names are not ours");
    assert!(lookalike_dir.is_dir(), "directories are never swept");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn sweep_does_not_follow_or_remove_a_planted_symlink() -> Result<(), String> {
    let root = isolated_dir("sweep-link");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let target = root.join("precious.txt");
    std::fs::write(&target, b"keep").map_err(|err| err.to_string())?;
    let link = root.join(".ripr-atomic-1-2-3.tmp");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| err.to_string())?;

    let later = std::time::SystemTime::now() + STALE_TEMP_GRACE * 2;
    assert_eq!(sweep_stale_temp_files(&root, later, STALE_TEMP_GRACE), 0);
    assert!(target.exists() && link.symlink_metadata().is_ok());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn write_cache_sweeps_an_aged_stranded_temp_file_once_per_directory() -> Result<(), String> {
    let root = isolated_dir("write-cache-sweep");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let aged = |name: &str| -> Result<PathBuf, String> {
        let path = root.join(name);
        let file = std::fs::File::create(&path).map_err(|err| err.to_string())?;
        let old = std::time::SystemTime::now() - STALE_TEMP_GRACE * 3;
        file.set_modified(old).map_err(|err| err.to_string())?;
        Ok(path)
    };
    let first = aged(".ripr-atomic-1-2-3.tmp")?;
    write_cache(&root.join("a.json"), b"{}", "test cache")?;
    assert!(!first.exists(), "first cache write sweeps the directory");

    // Later writes in the same process do not list the directory again.
    let second = aged(".ripr-atomic-4-5-6.tmp")?;
    write_cache(&root.join("b.json"), b"{}", "test cache")?;
    assert!(second.exists(), "the directory is swept once per process");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn write_cache_streamed_sweeps_an_aged_stranded_temp_file() -> Result<(), String> {
    use std::io::Write;
    let root = isolated_dir("write-cache-streamed-sweep");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let stranded = root.join(".ripr-atomic-7-8-9.tmp");
    let file = std::fs::File::create(&stranded).map_err(|err| err.to_string())?;
    file.set_modified(std::time::SystemTime::now() - STALE_TEMP_GRACE * 3)
        .map_err(|err| err.to_string())?;
    super::write_cache_streamed(&root.join("a.json"), "test cache", |file| {
        file.write_all(b"{}")
    })?;
    let swept = !stranded.exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(swept, "a streamed cache write sweeps the directory too");
    Ok(())
}

/// Re-entered only by the parent test below. Exit from the actual fill
/// callback skips publication and cleanup, as process termination does.
#[test]
fn interrupted_cache_fill_child() -> Result<(), String> {
    let Some(path) = std::env::var_os("RIPR_TEST_INTERRUPTED_CACHE_PATH") else {
        return Ok(());
    };
    super::write_cache_streamed(Path::new(&path), "interrupted cache", |file| {
        use std::io::Write as _;
        file.write_all(b"partial replacement")?;
        file.flush()?;
        std::process::exit(86);
    })
}

#[test]
fn terminated_cache_fill_recovers_without_publishing_partial_bytes() -> Result<(), String> {
    let root = isolated_dir("terminated-fill");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let destination = root.join("previous.json");
    std::fs::write(&destination, b"previous complete entry").map_err(|error| error.to_string())?;
    let child =
        std::process::Command::new(std::env::current_exe().map_err(|error| error.to_string())?)
            .args([
                "--exact",
                "atomic_file::tests::interrupted_cache_fill_child",
                "--nocapture",
            ])
            .env("RIPR_TEST_INTERRUPTED_CACHE_PATH", &destination)
            .output()
            .map_err(|error| format!("run interrupted writer: {error}"))?;
    assert_eq!(child.status.code(), Some(86), "child output: {child:?}");
    let mut stranded = Vec::new();
    for entry in std::fs::read_dir(&root).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(is_stranded_temp_name)
        {
            stranded.push(entry.path());
        }
    }
    assert_eq!(stranded.len(), 1, "the child must exit inside publication");
    assert_eq!(
        std::fs::read(&stranded[0]).map_err(|error| error.to_string())?,
        b"partial replacement"
    );
    assert_eq!(
        std::fs::read(&destination).map_err(|error| error.to_string())?,
        b"previous complete entry"
    );
    // A subsequent analysis may sweep only after the existing grace period.
    let cache = crate::analysis::seam_cache::RepoFileFactCache::at_dir(root.clone());
    cache.sweep_stale_temp_files();
    assert!(
        stranded[0].exists(),
        "fresh interruption residue must be kept"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stranded[0])
        .and_then(|file| file.set_modified(std::time::SystemTime::now() - STALE_TEMP_GRACE * 3))
        .map_err(|error| error.to_string())?;
    // The once-per-process admission was consumed above. Exercise the
    // retained sweep directly at a later time, as a later process does.
    assert_eq!(
        sweep_stale_temp_files(&root, std::time::SystemTime::now(), STALE_TEMP_GRACE),
        1
    );
    assert!(!stranded[0].exists());
    assert_eq!(
        std::fs::read(&destination).map_err(|error| error.to_string())?,
        b"previous complete entry"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn default_output_guard_refuses_target_symlink_escaping_workspace() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    // Control: no target at all, and a real target directory, pass.
    ensure_default_output_contained_with(&ws, None)?;
    std::fs::create_dir_all(ws.join("target/ripr")).map_err(|e| e.to_string())?;
    ensure_default_output_contained_with(&ws, None)?;
    // In-workspace alias passes.
    std::fs::remove_dir_all(ws.join("target")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(ws.join("real-target")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(ws.join("real-target"), ws.join("target"))
        .map_err(|e| e.to_string())?;
    ensure_default_output_contained_with(&ws, None)?;
    // Escaping `target` and escaping `target/ripr` both refuse.
    std::fs::remove_file(ws.join("target")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target")).map_err(|e| e.to_string())?;
    let escaped = ensure_default_output_contained_with(&ws, None);
    std::fs::remove_file(ws.join("target")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(ws.join("target")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target/ripr")).map_err(|e| e.to_string())?;
    let escaped_ripr = ensure_default_output_contained_with(&ws, None);
    std::fs::remove_file(ws.join("target/ripr")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(ws.join("target/ripr")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target/ripr/cache"))
        .map_err(|e| e.to_string())?;
    let escaped_cache = ensure_default_output_contained_with(&ws, None);
    std::fs::remove_file(ws.join("target/ripr/cache")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target/ripr/reports"))
        .map_err(|e| e.to_string())?;
    let escaped_reports = ensure_default_output_contained_with(&ws, None);
    let _ = std::fs::remove_dir_all(&base);
    assert!(escaped_cache.is_err(), "target/ripr/cache link must refuse");
    assert!(
        escaped_reports.is_err(),
        "target/ripr/reports link must refuse"
    );
    // An explicit RIPR_CACHE_DIR is the opt-in and passes the guard.
    ensure_default_output_contained_with(&ws, Some("/var/cache/ripr"))?;
    assert!(
        escaped
            .is_err_and(|e| { e.contains("RIPR_CACHE_DIR=/var/cache/ripr") && !e.contains('\\') })
    );
    assert!(escaped_ripr.is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn path_within_root_refuses_linked_ancestor_and_passes_real_ones() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-within-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("real")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    // Positive controls: a real directory, a not-yet-created child, and an
    // in-workspace alias all pass.
    super::ensure_path_within_root(&ws, &ws.join("real/new/leaf"), "x")?;
    std::os::unix::fs::symlink(ws.join("real"), ws.join("alias")).map_err(|e| e.to_string())?;
    super::ensure_path_within_root(&ws, &ws.join("alias/new"), "x")?;
    // Escaping link, a child below it, and a dangling link all refuse.
    std::os::unix::fs::symlink(&outside, ws.join("out")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(base.join("missing"), ws.join("dangling"))
        .map_err(|e| e.to_string())?;
    let traversal = super::ensure_path_within_root(&ws, &ws.join("new/../../outside/leaf"), "x");
    let direct = super::ensure_path_within_root(&ws, &ws.join("out"), "x");
    let below = super::ensure_path_within_root(&ws, &ws.join("out/not/yet"), "x");
    let dangling = super::ensure_path_within_root(&ws, &ws.join("dangling/leaf"), "x");
    let _ = std::fs::remove_dir_all(&base);
    assert!(traversal.is_err_and(|e| e.contains("`..` component")));
    assert!(direct.is_err_and(|e| e.contains("resolves outside")));
    assert!(below.is_err());
    assert!(dangling.is_err_and(|e| e.contains("cannot be resolved")));
    Ok(())
}

/// A regular file where a directory should be is not a link: the check judges
/// the file's own location and leaves the obstacle to the caller's create
/// error, while a link to a file outside still refuses (#17822).
#[cfg(unix)]
#[test]
fn path_within_root_judges_a_file_obstacle_where_it_is() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-file-obstacle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    std::fs::create_dir_all(ws.join("cache")).map_err(|e| e.to_string())?;
    std::fs::write(ws.join("cache/layer"), "not a directory").map_err(|e| e.to_string())?;
    std::fs::write(base.join("outside-file"), "x").map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(base.join("outside-file"), ws.join("cache/linked"))
        .map_err(|e| e.to_string())?;
    let obstacle = super::ensure_path_within_root(&ws, &ws.join("cache/layer/0.4"), "x");
    let linked = super::ensure_path_within_root(&ws, &ws.join("cache/linked/0.4"), "x");
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(obstacle, Ok(()));
    assert!(linked.is_err_and(|e| e.contains("resolves outside")));
    Ok(())
}

/// Containment is judged by where the path resolves, not how it is spelled:
/// a lexically foreign spelling whose existing ancestor resolves inside the
/// workspace is accepted, while an absent leaf under an outside ancestor
/// is refused.
#[cfg(unix)]
#[test]
fn path_within_root_judges_resolved_location_not_spelling() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-spelling-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("real")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    // `alias` lives outside the workspace but resolves into it.
    std::os::unix::fs::symlink(ws.join("real"), outside.join("alias"))
        .map_err(|e| e.to_string())?;
    let inside = super::ensure_path_within_root(&ws, &outside.join("alias/absent/leaf"), "x");
    let foreign = super::ensure_path_within_root(&ws, &outside.join("absent/leaf"), "x");
    let _ = std::fs::remove_dir_all(&base);
    inside?;
    assert!(foreign.is_err_and(|e| e.contains("resolves outside")));
    Ok(())
}

#[cfg(unix)]
#[test]
fn default_output_guard_refuses_any_target_ripr_child_link() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-guard-child-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("target/ripr/review")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    // Positive control: a real review directory passes.
    ensure_default_output_contained_with(&ws, None)?;
    std::fs::remove_dir(ws.join("target/ripr/review")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target/ripr/review"))
        .map_err(|e| e.to_string())?;
    let refused = ensure_default_output_contained_with(&ws, None);
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        refused
            .is_err_and(|e| e.contains("target/ripr/review") || e.contains("target\\ripr\\review")),
        "target/ripr/review link must refuse"
    );
    Ok(())
}

#[test]
fn default_output_guard_fails_closed_when_target_ripr_cannot_be_enumerated() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-guard-enum-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    std::fs::create_dir_all(ws.join("target")).map_err(|e| e.to_string())?;
    // Control: a missing target/ripr is nothing to enumerate.
    ensure_default_output_contained_with(&ws, None)?;
    // A regular file at target/ripr cannot be listed and is not "missing".
    std::fs::write(ws.join("target/ripr"), "x").map_err(|e| e.to_string())?;
    let refused = ensure_default_output_contained_with(&ws, None);
    let _ = std::fs::remove_dir_all(&base);
    assert!(refused.is_err_and(|e| e.contains("cannot enumerate")));
    Ok(())
}

#[cfg(unix)]
#[test]
fn default_output_guard_refuses_a_target_ci_link() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-guard-ci-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("target")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target/ci")).map_err(|e| e.to_string())?;
    let refused = ensure_default_output_contained_with(&ws, None);
    let _ = std::fs::remove_dir_all(&base);
    assert!(refused.is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn check_refuses_hostile_target_symlink_without_writing_outside() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-hostile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let ws = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target")).map_err(|e| e.to_string())?;
    if std::env::var("RIPR_CACHE_DIR").is_ok_and(|value| !value.trim().is_empty()) {
        // The explicit opt-in disables the guard; nothing to prove here.
        let _ = std::fs::remove_dir_all(&base);
        return Ok(());
    }
    let input = crate::app::CheckInput {
        root: ws.clone(),
        ..crate::app::CheckInput::default()
    };
    let result = crate::app::check_workspace(input);
    let outside_empty = std::fs::read_dir(&outside)
        .map_err(|e| e.to_string())?
        .next()
        .is_none();
    let _ = std::fs::remove_dir_all(&base);
    assert!(result.is_err_and(|e| e.contains("refusing to write ripr output")));
    assert!(outside_empty, "check wrote through the hostile symlink");
    Ok(())
}

#[cfg(unix)]
#[test]
fn relative_report_output_refuses_target_link_outside_cwd() -> Result<(), String> {
    let root = isolated_dir("relative-report-target-link");
    let outside = isolated_dir("relative-report-outside");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&root).map_err(|err| format!("root setup: {err}"))?;
    std::fs::create_dir_all(&outside).map_err(|err| format!("outside setup: {err}"))?;
    std::os::unix::fs::symlink(&outside, root.join("target"))
        .map_err(|err| format!("symlink: {err}"))?;
    let relative = Path::new("target/ripr/reports/evidence-health.json");
    let refused = ensure_relative_output_contained_in(&root, relative);
    let absolute_ok = ensure_relative_output_contained_in(&root, &outside.join("x.json"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    if refused.is_ok() {
        return Err("a relative path under an escaping target link was allowed".to_string());
    }
    absolute_ok
}

#[cfg(unix)]
#[test]
fn relative_output_refuses_a_ripr_dir_link_but_keeps_other_relative_links() -> Result<(), String> {
    // #17514: `baseline create` writes `.ripr/gate-baseline.json` by default.
    let root = isolated_dir("relative-dot-ripr-link");
    let outside = isolated_dir("relative-dot-ripr-outside");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&root).map_err(|err| format!("root setup: {err}"))?;
    std::fs::create_dir_all(&outside).map_err(|err| format!("outside setup: {err}"))?;
    std::os::unix::fs::symlink(&outside, root.join(".ripr"))
        .map_err(|err| format!("symlink .ripr: {err}"))?;
    std::os::unix::fs::symlink(&outside, root.join("share"))
        .map_err(|err| format!("symlink share: {err}"))?;
    std::fs::create_dir_all(root.join("target/ripr/reports/deep"))
        .map_err(|err| format!("deep setup: {err}"))?;
    std::os::unix::fs::symlink(&outside, root.join("target/ripr/reports/deep/link"))
        .map_err(|err| format!("symlink deep: {err}"))?;
    let dot_ripr =
        ensure_relative_output_contained_in(&root, Path::new(".ripr/gate-baseline.json"));
    let deep = ensure_relative_output_contained_in(
        &root,
        Path::new("target/ripr/reports/deep/link/x.json"),
    );
    let chosen = ensure_relative_output_contained_in(&root, Path::new("share/x.json"));
    let real =
        ensure_relative_output_contained_in(&root, Path::new("target/ripr/reports/deep/x.json"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    assert!(
        dot_ripr
            .as_ref()
            .is_err_and(|e| e.contains("resolves outside the workspace")),
        "a committed .ripr link must be refused: {dot_ripr:?}"
    );
    assert!(
        deep.is_err(),
        "a link below target/ripr/<child> must be refused: {deep:?}"
    );
    assert_eq!(chosen, Ok(()), "a user's own relative link stays allowed");
    assert_eq!(real, Ok(()), "a real directory stays allowed");
    Ok(())
}

/// A Unix-domain socket stands in for every non-regular node: std can
/// create one without `mkfifo`/`mknod`, and the refusal keys on "neither a
/// regular file nor a directory", not on the specific node kind.
#[cfg(unix)]
fn socket_fixture(label: &str) -> Result<(PathBuf, PathBuf), String> {
    // A socket path must stay under the ~104 byte address limit, and the
    // checkout forces `TMPDIR` into its own `target` directory, so the
    // fixture lives under a short absolute path that does not depend on
    // checkout depth. `create_dir` is exclusive: it never reuses a stale
    // directory.
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(format!(
        "/tmp/ripr-sock-{}-{sequence}-{}",
        std::process::id(),
        label.len()
    ));
    std::fs::create_dir(&root).map_err(|err| format!("root setup: {err}"))?;
    let node = root.join("node");
    std::os::unix::net::UnixListener::bind(&node).map_err(|err| format!("socket setup: {err}"))?;
    Ok((root, node))
}

#[cfg(unix)]
fn entry_names(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| format!("list: {err}"))? {
        let entry = entry.map_err(|err| format!("list entry: {err}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

#[cfg(unix)]
#[test]
fn write_refuses_to_replace_a_special_node_and_leaves_it_in_place() -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt;
    let (root, node) = socket_fixture("special-destination")?;
    let result = write(&node, b"report", "test report");
    let still_socket = std::fs::symlink_metadata(&node)
        .map(|metadata| metadata.file_type().is_socket())
        .map_err(|err| format!("stat node: {err}"));
    let names = entry_names(&root);
    let _ = std::fs::remove_dir_all(&root);
    let Err(error) = result else {
        return Err("writing over a socket unexpectedly succeeded".to_string());
    };
    assert_eq!(
        error,
        format!(
            "refusing to replace test report {}: the destination is a device, FIFO or \
                 socket, not a regular file; ripr publishes a finished file by renaming it into \
                 place, which would replace that node instead of writing to it. Pass a regular \
                 file path",
            node.display()
        )
    );
    assert!(still_socket?, "the socket was replaced");
    assert_eq!(names?, vec!["node".to_string()], "a staging file was left");
    Ok(())
}

#[cfg(unix)]
#[test]
fn write_refuses_a_symlink_to_a_special_node_and_keeps_the_link() -> Result<(), String> {
    let (root, node) = socket_fixture("special-destination-link")?;
    let link = root.join("out.json");
    std::os::unix::fs::symlink(&node, &link).map_err(|err| format!("symlink: {err}"))?;
    let result = write(&link, b"report", "test report");
    let still_link = std::fs::symlink_metadata(&link)
        .map(|metadata| metadata.file_type().is_symlink())
        .map_err(|err| format!("stat link: {err}"));
    let names = entry_names(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        result.is_err_and(|error| error.starts_with("refusing to replace test report ")),
        "a link to a socket was replaced"
    );
    assert!(still_link?, "the link was replaced");
    assert_eq!(names?, vec!["node".to_string(), "out.json".to_string()]);
    Ok(())
}

/// The discriminating alternates: links that do not land on a special node
/// are still replaced by the regular file, never followed.
#[cfg(unix)]
#[test]
fn write_still_replaces_a_dangling_link_and_a_link_to_a_regular_file() -> Result<(), String> {
    let root = isolated_dir("ordinary-links-still-replaced");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("root setup: {err}"))?;
    let target = root.join("target.txt");
    std::fs::write(&target, b"old").map_err(|err| format!("target setup: {err}"))?;
    let to_file = root.join("to-file.json");
    let dangling = root.join("dangling.json");
    std::os::unix::fs::symlink(&target, &to_file).map_err(|err| format!("symlink: {err}"))?;
    std::os::unix::fs::symlink(root.join("missing"), &dangling)
        .map_err(|err| format!("symlink: {err}"))?;
    let outcome = (|| {
        for link in [&to_file, &dangling] {
            write(link, b"new", "test report")?;
            let metadata = std::fs::symlink_metadata(link).map_err(|err| format!("stat: {err}"))?;
            if !metadata.is_file() {
                return Err(format!("{} is not a regular file", link.display()));
            }
            let written = std::fs::read(link).map_err(|err| format!("read: {err}"))?;
            if written != b"new" {
                return Err(format!("{} holds the wrong bytes", link.display()));
            }
        }
        std::fs::read(&target).map_err(|err| format!("read target: {err}"))
    })();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(outcome?, b"old", "the write went through the link");
    Ok(())
}

#[cfg(unix)]
#[test]
fn cache_write_refusal_for_a_special_node_omits_host_paths() -> Result<(), String> {
    let (root, node) = socket_fixture("special-destination-cache")?;
    let result = write_cache(&node, b"cache", "test cache");
    let _ = std::fs::remove_dir_all(&root);
    let Err(error) = result else {
        return Err("a cache write over a socket unexpectedly succeeded".to_string());
    };
    assert!(
        error.starts_with("refusing to replace test cache: the destination is a device"),
        "unexpected error: {error}"
    );
    assert!(
        !error.contains(root.to_string_lossy().as_ref()),
        "cache error leaked root: {error}"
    );
    Ok(())
}

#[test]
fn a_failed_temp_write_on_a_full_disk_names_the_next_step() {
    let message = map_replace_failure(
        ReplaceFailure {
            stage: Stage::Fill,
            subject: PathBuf::from("out/.ripr-atomic-1.tmp"),
            error: std::io::Error::from(std::io::ErrorKind::StorageFull),
        },
        "check artifact",
        ErrorPathPolicy::Include,
    );
    assert!(
        message.starts_with("failed to write check artifact temp file"),
        "{message}"
    );
    assert!(
        message.ends_with(
            "; the disk is full: free space there or write to another location, then rerun"
        ),
        "{message}"
    );
    // A refused special destination keeps its own explanation.
    let message = map_replace_failure(
        ReplaceFailure {
            stage: Stage::SpecialDestination,
            subject: PathBuf::from("out/report.json"),
            error: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        },
        "check artifact",
        ErrorPathPolicy::Include,
    );
    assert!(!message.contains("then rerun"), "{message}");
}

#[test]
fn a_held_file_refusal_keeps_only_the_holder_hint() {
    let held = std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!(
            "Access is denied. (os error 5); {}",
            super::replace_retry::HOLDER_HINT
        ),
    );
    assert_eq!(super::write_destination_next_step(&held), None);
    let plain = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert!(super::write_destination_next_step(&plain).is_some());
}

/// Path removed by [`super::set_containment_canonicalize_test_hook`] between
/// `symlink_metadata` and `canonicalize` (#22436).
static VANISH_AFTER_METADATA: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

fn vanish_containment_target_during_judge(path: &Path) {
    let target = match VANISH_AFTER_METADATA.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    if target.as_deref() == Some(path) {
        let _ = std::fs::remove_file(path);
    }
}

fn with_vanish_hook<T>(
    path: PathBuf,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    {
        let mut guard = match VANISH_AFTER_METADATA.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(path);
    }
    super::set_containment_canonicalize_test_hook(Some(vanish_containment_target_during_judge));
    let outcome = run();
    super::set_containment_canonicalize_test_hook(None);
    if let Ok(mut guard) = VANISH_AFTER_METADATA.lock() {
        *guard = None;
    }
    outcome
}

#[test]
fn default_output_guard_skips_entry_vanishing_before_canonicalize() -> Result<(), String> {
    let base = isolated_dir("vanish-before-canonicalize");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("target/ripr")).map_err(|e| e.to_string())?;
    let staging = base.join("target/ripr/.ripr-atomic-peer-1-0.tmp");
    std::fs::write(&staging, b"x").map_err(|e| e.to_string())?;
    let result = with_vanish_hook(staging.clone(), || {
        ensure_default_output_contained_with(&base, None)
    });
    let _ = std::fs::remove_dir_all(&base);
    result
}

#[test]
fn path_within_root_skips_ancestor_vanishing_before_canonicalize() -> Result<(), String> {
    let base = isolated_dir("vanish-within-root");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("target/ripr")).map_err(|e| e.to_string())?;
    let staging = base.join("target/ripr/.ripr-atomic-peer-2-0.tmp");
    std::fs::write(&staging, b"x").map_err(|e| e.to_string())?;
    let judged = base.join("target/ripr/.ripr-atomic-peer-2-0.tmp/nested");
    let result = with_vanish_hook(staging, || {
        super::ensure_path_within_root(&base, &judged, "x")
    });
    let _ = std::fs::remove_dir_all(&base);
    result
}

#[cfg(unix)]
#[test]
fn output_containment_still_refuses_dangling_loop_and_escape_links() -> Result<(), String> {
    let base = isolated_dir("containment-real-links");
    let _ = std::fs::remove_dir_all(&base);
    let outside = isolated_dir("containment-outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(base.join("target/ripr")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;

    std::os::unix::fs::symlink(base.join("missing"), base.join("target/ripr/dangling"))
        .map_err(|e| e.to_string())?;
    let default_dangling = ensure_default_output_contained_with(&base, None);
    let within_dangling =
        super::ensure_path_within_root(&base, &base.join("target/ripr/dangling/leaf"), "x");
    let _ = std::fs::remove_file(base.join("target/ripr/dangling"));

    std::os::unix::fs::symlink("loop-b", base.join("target/ripr/loop-a"))
        .map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("loop-a", base.join("target/ripr/loop-b"))
        .map_err(|e| e.to_string())?;
    let default_loop = ensure_default_output_contained_with(&base, None);
    let within_loop =
        super::ensure_path_within_root(&base, &base.join("target/ripr/loop-a/x"), "x");
    let _ = std::fs::remove_file(base.join("target/ripr/loop-a"));
    let _ = std::fs::remove_file(base.join("target/ripr/loop-b"));

    std::os::unix::fs::symlink(&outside, base.join("target/ripr/escape"))
        .map_err(|e| e.to_string())?;
    let default_escape = ensure_default_output_contained_with(&base, None);
    let within_escape =
        super::ensure_path_within_root(&base, &base.join("target/ripr/escape/x"), "x");

    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&outside);
    assert!(
        default_dangling
            .as_ref()
            .is_err_and(|e| e.contains("cannot be resolved")),
        "dangling child under target/ripr must refuse: {default_dangling:?}"
    );
    assert!(
        default_loop
            .as_ref()
            .is_err_and(|e| e.contains("cannot be resolved")),
        "looping children under target/ripr must refuse: {default_loop:?}"
    );
    assert!(
        default_escape
            .as_ref()
            .is_err_and(|e| e.contains("resolves outside")),
        "escaping child under target/ripr must refuse: {default_escape:?}"
    );
    assert!(
        within_dangling
            .as_ref()
            .is_err_and(|e| e.contains("cannot be resolved")),
        "dangling target path must refuse: {within_dangling:?}"
    );
    assert!(
        within_loop
            .as_ref()
            .is_err_and(|e| e.contains("cannot be resolved")),
        "looping target path must refuse: {within_loop:?}"
    );
    assert!(
        within_escape
            .as_ref()
            .is_err_and(|e| e.contains("resolves outside")),
        "escaping target path must refuse: {within_escape:?}"
    );
    Ok(())
}
