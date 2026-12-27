#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::*;

fn scratch(name: &str) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-build-retention-{name}-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(dir)
}

#[test]
fn analyzer_version_reads_plain_and_framed_envelopes_and_refuses_others() -> Result<(), String> {
    let dir = scratch("prefix")?;
    let plain = dir.join("plain.json");
    std::fs::write(
        &plain,
        br#"{"schema_version":"8","analyzer_version":"0.11.0 (abc)","file_path":"a.ts"}"#,
    )
    .map_err(|err| err.to_string())?;
    let framed = dir.join("framed.json");
    std::fs::write(
        &framed,
        b"deadbeef\n{\"python_file_fact_schema_version\":\"19\",\"analyzer_version\":\"0.10.0\",\"file_path\":\"a.py\"}",
    )
    .map_err(|err| err.to_string())?;
    let garbage = dir.join("garbage.json");
    std::fs::write(&garbage, b"not json at all").map_err(|err| err.to_string())?;
    let no_key = dir.join("no_key.json");
    std::fs::write(&no_key, br#"{"file_path":"analyzer_version"}"#)
        .map_err(|err| err.to_string())?;
    let results = (
        analyzer_version_from_entry_prefix(&plain),
        analyzer_version_from_entry_prefix(&framed),
        analyzer_version_from_entry_prefix(&garbage),
        analyzer_version_from_entry_prefix(&no_key),
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        results,
        (
            Some("0.11.0 (abc)".to_string()),
            Some("0.10.0".to_string()),
            None,
            None
        )
    );
    Ok(())
}

#[test]
fn integer_schema_ranks_exclude_markers_and_dotted_versions() {
    assert_eq!(integer_schema_rank("8"), Some((8, 0)));
    assert_eq!(integer_schema_rank("19"), Some((19, 0)));
    assert!(integer_schema_rank("19") > integer_schema_rank("8"));
    assert_eq!(integer_schema_rank(""), None);
    assert_eq!(integer_schema_rank(BUILD_USE_DIR), None);
    assert_eq!(integer_schema_rank("1.18"), None);
    assert_eq!(integer_schema_rank("8a"), None);
}

/// #13945: a read-only consumer's suppression guard stops both the
/// prune and the use marker, and does not spend the once-per-run latch.
#[test]
fn suppressed_cache_is_neither_pruned_nor_marked() -> Result<(), String> {
    let base = scratch("suppressed")?;
    let layer = base.join("typescript-file-facts");
    let older = layer.join("7");
    std::fs::create_dir_all(layer.join("8")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&older).map_err(|err| err.to_string())?;
    std::fs::write(older.join("old.json"), b"{}").map_err(|err| err.to_string())?;
    let read = |path: &Path| analyzer_version_from_entry_prefix(path);
    let retention = BuildRetention::new(&base, layer.clone(), "8", integer_schema_rank, &read);
    let guard = crate::atomic_file::CacheMutationSuppressed::under(&base);
    retention.prune_once();
    retention.note_use();
    let kept_while_suppressed = older.is_dir();
    let marked_while_suppressed = layer.join(BUILD_USE_DIR).exists();
    drop(guard);
    retention.prune_once();
    let pruned_after = !older.exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(kept_while_suppressed, "no prune under a suppression guard");
    assert!(
        !marked_while_suppressed,
        "no use marker under a suppression guard"
    );
    assert!(pruned_after, "the latch was not spent while suppressed");
    Ok(())
}

#[test]
fn reclaimable_counts_exactly_what_the_next_prune_removes() -> Result<(), String> {
    let base = scratch("reclaim")?;
    let layer = base.join("typescript-file-facts");
    let current = layer.join("8");
    let older = layer.join("7");
    let newer = layer.join("9");
    let markers = layer.join(BUILD_USE_DIR);
    for dir in [&current, &older, &newer, &markers] {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    let identity = crate::build_identity::cache_identity();
    let entry = |build: &str| format!(r#"{{"schema_version":"8","analyzer_version":"{build}"}}"#);
    let hour = std::time::Duration::from_hours(1);
    let age = |path: &Path, by: std::time::Duration| -> Result<(), String> {
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(SystemTime::now() - by))
            .map_err(|e| e.to_string())
    };
    let plant = |name: &str, build: &str, by: std::time::Duration| -> Result<u64, String> {
        let path = current.join(name);
        let body = entry(build);
        std::fs::write(&path, &body).map_err(|e| e.to_string())?;
        age(&path, by)?;
        Ok(body.len() as u64)
    };
    plant("mine.json", identity, hour * 9)?;
    plant("new.json", "build-new", hour)?;
    plant("mid.json", "build-mid", hour * 2)?;
    let old_len = plant("old.json", "build-old", hour * 3)?;
    // Ranked last (written 4h, hit 5h ago), but the hit is inside the
    // 7-day grace, so it is kept.
    plant("graced.json", "build-graced", hour * 4)?;
    let marker = markers.join(build_use_marker_name("build-graced"));
    std::fs::write(&marker, "build-graced").map_err(|e| e.to_string())?;
    age(&marker, hour * 5)?;
    std::fs::write(older.join("old.json"), b"12345").map_err(|e| e.to_string())?;
    std::fs::write(newer.join("new.json"), b"123").map_err(|e| e.to_string())?;
    let read = |path: &Path| analyzer_version_from_entry_prefix(path);
    let retention = BuildRetention::new(&base, layer.clone(), "8", integer_schema_rank, &read);
    let reclaimable = retention.reclaimable();
    let mine_kept = current.join("mine.json").is_file();
    retention.prune_stale_builds();
    retention.prune_stale_schema_siblings();
    let after = retention.reclaimable();
    let survivors: Vec<bool> = ["mine", "new", "mid", "old", "graced"]
        .iter()
        .map(|name| current.join(format!("{name}.json")).is_file())
        .collect();
    let newer_kept = newer.join("new.json").is_file();
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(
        reclaimable,
        Reclaimable {
            entry_count: 2,
            size_bytes: old_len + 5,
        },
        "the third-ranked build and the older schema; not this build, the two most \
             recent builds, the recently hit build or the newer schema"
    );
    assert_eq!(survivors, [true, true, true, false, true]);
    assert!(newer_kept, "a newer schema is never pruned");
    assert_eq!(after, Reclaimable::default(), "nothing is left to reclaim");
    assert!(mine_kept, "reclaimable is read-only");
    Ok(())
}

/// Use markers keep a build only while they are recent and honest, and the
/// prune removes the ones that no longer say anything.
#[test]
fn prune_removes_only_expired_markers_that_name_another_build() -> Result<(), String> {
    let base = scratch("markers")?;
    let layer = base.join("typescript-file-facts");
    let current = layer.join("8");
    let markers = layer.join(BUILD_USE_DIR);
    for dir in [&current, &markers] {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    let hour = Duration::from_hours(1);
    let expired = RECENT_BUILD_GRACE + hour;
    let plant = |path: PathBuf, body: &str, by: Duration| -> Result<PathBuf, String> {
        std::fs::write(&path, body).map_err(|err| err.to_string())?;
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now() - by))
            .map_err(|err| err.to_string())?;
        Ok(path)
    };
    let mark =
        |build: &str, by: Duration| plant(markers.join(build_use_marker_name(build)), build, by);
    let entry = |build: &str, by: Duration| {
        plant(
            current.join(format!("{build}.json")),
            &format!(r#"{{"schema_version":"8","analyzer_version":"{build}"}}"#),
            by,
        )
    };
    let identity = crate::build_identity::cache_identity();
    let oversized = "b".repeat(4097);
    let kept = [
        ("this build's marker", mark(identity, expired)?),
        (
            "a recent marker without entries",
            mark("fresh-build", hour)?,
        ),
        (
            "a marker whose name is not its build's",
            plant(markers.join("renamed"), "renamed-build", expired)?,
        ),
        (
            "a file too large to be a marker",
            mark(&oversized, expired)?,
        ),
        ("the newest other build", entry("build-a", hour)?),
        ("the second newest other build", entry("build-b", hour * 2)?),
    ];
    let removed = [
        (
            "an expired marker without entries",
            mark("gone-build", expired)?,
        ),
        ("an old build", entry("build-old", expired * 2)?),
        (
            "the old build's expired marker",
            mark("build-old", expired)?,
        ),
    ];
    let read = |path: &Path| analyzer_version_from_entry_prefix(path);
    BuildRetention::new(&base, layer.clone(), "8", integer_schema_rank, &read).prune_stale_builds();
    let present = |files: &[(&'static str, PathBuf)]| -> Vec<&'static str> {
        files
            .iter()
            .filter(|(_, path)| path.exists())
            .map(|(name, _)| *name)
            .collect()
    };
    let (still_there, not_removed) = (present(&kept), present(&removed));
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(still_there, kept.each_ref().map(|(name, _)| *name));
    assert!(not_removed.is_empty(), "not removed: {not_removed:?}");
    Ok(())
}

/// An older schema can hold generation directories, so what the next prune
/// frees counts nested files too, and never a file a symlink points at.
#[cfg(unix)]
#[test]
fn reclaimable_counts_nested_files_and_not_symlinks() -> Result<(), String> {
    let base = scratch("nested")?;
    let layer = base.join("typescript-file-facts");
    let nested = layer.join("7").join("generation");
    std::fs::create_dir_all(&nested).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(layer.join("8")).map_err(|err| err.to_string())?;
    std::fs::write(nested.join("shard.json"), b"12345").map_err(|err| err.to_string())?;
    let outside = base.join("outside.json");
    std::fs::write(&outside, b"1234567").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&outside, nested.join("link.json"))
        .map_err(|err| err.to_string())?;
    let read = |path: &Path| analyzer_version_from_entry_prefix(path);
    let reclaimable =
        BuildRetention::new(&base, layer, "8", integer_schema_rank, &read).reclaimable();
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(
        reclaimable,
        Reclaimable {
            entry_count: 1,
            size_bytes: 5,
        }
    );
    Ok(())
}
