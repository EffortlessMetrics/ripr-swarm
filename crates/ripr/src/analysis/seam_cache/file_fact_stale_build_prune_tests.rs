#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::seam_cache"))]
use super::build_retention::{BUILD_USE_DIR as FILE_FACT_BUILD_USE_DIR, build_use_marker_name};
use super::*;

fn scratch(label: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    let dir = super::tests::isolated_dir(label);
    super::ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    Ok(dir)
}

/// Bytes of a real current-build entry, from a throwaway cache.
fn current_entry_bytes(label: &str) -> Result<Vec<u8>, String> {
    let base = scratch(label)?;
    let cache = RepoFileFactCache::at_dir(base.clone());
    let key = RepoFileFactCacheKey::new(Path::new("src/template.rs"), b"pub fn t() {}\n");
    cache
        .store_file_facts(&key, &FileFacts::default())
        .map_err(|error| error.message)?;
    let bytes = std::fs::read(base.join(key.filename()))
        .map_err(|error| format!("read template entry: {error}"));
    super::ignore_remove_dir_all(&base);
    bytes
}

/// Plants an entry whose header names `analyzer` and whose mtime is
/// `age_days` days in the past.
fn plant_build_entry(
    dir: &Path,
    template: &[u8],
    name: &str,
    analyzer: &str,
    age_days: u64,
) -> Result<PathBuf, String> {
    let text = String::from_utf8(template.to_vec()).map_err(|error| error.to_string())?;
    let identity = crate::build_identity::cache_identity();
    let needle = format!("\"analyzer_version\":\"{identity}\"");
    let pretty_needle = format!("\"analyzer_version\": \"{identity}\"");
    let replaced = if text.contains(&needle) {
        text.replacen(&needle, &format!("\"analyzer_version\":\"{analyzer}\""), 1)
    } else if text.contains(&pretty_needle) {
        text.replacen(
            &pretty_needle,
            &format!("\"analyzer_version\": \"{analyzer}\""),
            1,
        )
    } else {
        return Err("template entry has no analyzer_version field".to_string());
    };
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = dir.join(name);
    std::fs::write(&path, replaced).map_err(|error| format!("plant {name}: {error}"))?;
    let when =
        std::time::SystemTime::now() - std::time::Duration::from_secs(age_days * 24 * 60 * 60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(when))
        .map_err(|error| format!("set mtime {name}: {error}"))?;
    let header = read_file_fact_header(&path).ok_or("planted header unreadable")?;
    if header.analyzer_version != analyzer {
        return Err(format!("planted header names {}", header.analyzer_version));
    }
    Ok(path)
}

fn store_one(cache: &RepoFileFactCache) -> Result<PathBuf, String> {
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn cached() {}\n");
    cache
        .store_file_facts(&key, &FileFacts::default())
        .map_err(|error| error.message)?;
    Ok(cache.entry_path(&key))
}

#[test]
fn store_keeps_current_and_two_newest_other_builds_and_removes_older() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template")?;
    let base = scratch("build-prune-retention")?;
    let cache = RepoFileFactCache::at_base(&base);
    let dir = base
        .join(CacheLayer::FileFacts.name())
        .join(FILE_FACT_CACHE_SCHEMA_VERSION);
    let oldest_a = plant_build_entry(&dir, &template, "a1.json", "0.9.0+old", 40)?;
    let oldest_b = plant_build_entry(&dir, &template, "a2.json", "0.9.0+old", 39)?;
    let middle = plant_build_entry(&dir, &template, "b.json", "0.10.0+mid", 20)?;
    let newest = plant_build_entry(&dir, &template, "c.json", "0.10.1+new", 10)?;
    let current = store_one(&cache)?;

    let state = |path: &Path| path.exists();
    let observed = (
        state(&oldest_a),
        state(&oldest_b),
        state(&middle),
        state(&newest),
        state(&current),
    );
    super::ignore_remove_dir_all(&base);
    if observed != (false, false, true, true, true) {
        return Err(format!(
            "expected (oldest gone x2, middle, newest, current kept), got {observed:?}"
        ));
    }
    Ok(())
}

#[test]
fn store_leaves_unreadable_temp_and_non_json_files() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template-2")?;
    let base = scratch("build-prune-unreadable")?;
    let cache = RepoFileFactCache::at_base(&base);
    let dir = base
        .join(CacheLayer::FileFacts.name())
        .join(FILE_FACT_CACHE_SCHEMA_VERSION);
    for (index, age) in [40_u64, 30, 20].iter().enumerate() {
        plant_build_entry(
            &dir,
            &template,
            &format!("old{index}.json"),
            &format!("0.8.{index}+x"),
            *age,
        )?;
    }
    let garbage = dir.join("garbage.json");
    std::fs::write(&garbage, b"not json").map_err(|error| error.to_string())?;
    let temp = dir.join(".ripr-atomic-1-2-3.tmp");
    std::fs::write(&temp, b"partial").map_err(|error| error.to_string())?;
    let note = dir.join("README");
    std::fs::write(&note, b"keep").map_err(|error| error.to_string())?;
    store_one(&cache)?;

    let observed = (
        dir.join("old0.json").exists(),
        garbage.exists(),
        temp.exists(),
        note.exists(),
    );
    super::ignore_remove_dir_all(&base);
    if observed != (false, true, true, true) {
        return Err(format!(
            "expected (oldest build gone, garbage/temp/note kept), got {observed:?}"
        ));
    }
    Ok(())
}

#[test]
fn at_dir_test_roots_never_prune_other_builds() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template-3")?;
    let dir = scratch("build-prune-at-dir")?;
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let mut planted = Vec::new();
    for (index, age) in [40_u64, 30, 20].iter().enumerate() {
        planted.push(plant_build_entry(
            &dir,
            &template,
            &format!("old{index}.json"),
            &format!("0.7.{index}+x"),
            *age,
        )?);
    }
    store_one(&cache)?;
    let all_kept = planted.iter().all(|path| path.exists());
    super::ignore_remove_dir_all(&dir);
    if !all_kept {
        return Err("a non-production cache root must not prune".to_string());
    }
    Ok(())
}

fn plant_use_marker(layer: &Path, build: &str, age_days: u64) -> Result<(), String> {
    let dir = layer.join(FILE_FACT_BUILD_USE_DIR);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join(build_use_marker_name(build));
    std::fs::write(&path, build).map_err(|error| error.to_string())?;
    let when =
        std::time::SystemTime::now() - std::time::Duration::from_secs(age_days * 24 * 60 * 60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(when))
        .map_err(|error| format!("set marker mtime: {error}"))
}

#[test]
fn hit_only_build_with_a_fresh_use_marker_is_kept_over_newer_writers() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template-4")?;
    let base = scratch("build-prune-use-marker")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    let dir = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
    // The editor build wrote its entries long ago but still serves hits.
    let editor = plant_build_entry(&dir, &template, "editor.json", "0.11.0+editor", 60)?;
    plant_use_marker(&layer, "0.11.0+editor", 0)?;
    let dev_old = plant_build_entry(&dir, &template, "dev1.json", "0.11.0+dev1", 30)?;
    let dev_mid = plant_build_entry(&dir, &template, "dev2.json", "0.11.0+dev2", 20)?;
    let dev_new = plant_build_entry(&dir, &template, "dev3.json", "0.11.0+dev3", 10)?;
    store_one(&cache)?;
    let observed = (
        editor.exists(),
        dev_old.exists(),
        dev_mid.exists(),
        dev_new.exists(),
    );
    super::ignore_remove_dir_all(&base);
    if observed != (true, false, false, true) {
        return Err(format!(
            "expected (editor kept, dev1 gone, dev2 gone, dev3 kept), got {observed:?}"
        ));
    }
    Ok(())
}

#[test]
fn grace_needs_a_hit_marker_and_write_only_builds_get_none() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template-5")?;
    let base = scratch("build-prune-grace")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    let dir = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
    // Four write-only dirty rebuilds from the last few days, plus one
    // build that only hits, last seen 5 days ago (inside the grace).
    let hitter = plant_build_entry(&dir, &template, "hitter.json", "0.6.9+hits", 50)?;
    plant_use_marker(&layer, "0.6.9+hits", 5)?;
    let mut writers = Vec::new();
    for (index, age) in [4_u64, 3, 2, 1].iter().enumerate() {
        writers.push(plant_build_entry(
            &dir,
            &template,
            &format!("dirty{index}.json"),
            &format!("0.6.{index}+dirty"),
            *age,
        )?);
    }
    // A spoofed marker (name is not the hash of its content) is ignored.
    let spoof_dir = layer.join(FILE_FACT_BUILD_USE_DIR);
    std::fs::write(spoof_dir.join("0000000000000000"), "0.6.0+dirty")
        .map_err(|error| error.to_string())?;
    store_one(&cache)?;
    let observed = (
        hitter.exists(),
        writers.iter().map(|path| path.exists()).collect::<Vec<_>>(),
    );
    super::ignore_remove_dir_all(&base);
    if observed != (true, vec![false, false, true, true]) {
        return Err(format!(
            "expected hitter kept, two oldest dirty builds gone, two newest kept; got {observed:?}"
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn use_marker_is_never_written_through_a_symlinked_marker_dir() -> Result<(), String> {
    let base = scratch("build-prune-marker-symlink")?;
    let outside = scratch("build-prune-marker-outside")?;
    let layer = base.join(CacheLayer::FileFacts.name());
    std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(&outside, layer.join(FILE_FACT_BUILD_USE_DIR))
        .map_err(|error| format!("symlink: {error}"))?;
    let cache = RepoFileFactCache::at_base(&base);
    let key = RepoFileFactCacheKey::new(Path::new("src/sym.rs"), b"pub fn s() {}\n");
    cache
        .store_file_facts(&key, &FileFacts::default())
        .map_err(|error| error.message)?;
    let hit = matches!(cache.load_file_facts(&key), CacheLoad::Hit(_));
    cache.note_build_use();
    let outside_written = std::fs::read_dir(&outside)
        .map(|entries| entries.count())
        .unwrap_or(0);
    super::ignore_remove_dir_all(&base);
    super::ignore_remove_dir_all(&outside);
    if !hit || outside_written != 0 {
        return Err(format!("hit={hit} files written outside={outside_written}"));
    }
    Ok(())
}

#[test]
fn noting_a_hit_records_the_use_marker_and_a_plain_read_does_not() -> Result<(), String> {
    let base = scratch("build-prune-hit-marker")?;
    let cache = RepoFileFactCache::at_base(&base);
    let key = RepoFileFactCacheKey::new(Path::new("src/hit.rs"), b"pub fn hit() {}\n");
    cache
        .store_file_facts(&key, &FileFacts::default())
        .map_err(|error| error.message)?;
    let identity = crate::build_identity::cache_identity();
    let marker = base
        .join(CacheLayer::FileFacts.name())
        .join(FILE_FACT_BUILD_USE_DIR)
        .join(build_use_marker_name(identity));
    let before_hit = marker.exists();
    let plain_read_wrote = {
        let _ = cache.load_file_facts(&key);
        marker.exists()
    };
    let hit = matches!(cache.load_file_facts(&key), CacheLoad::Hit(_));
    cache.note_build_use();
    let content = std::fs::read_to_string(&marker).unwrap_or_default();
    super::ignore_remove_dir_all(&base);
    if before_hit || plain_read_wrote || !hit || content != identity {
        return Err(format!(
            "before_hit={before_hit} plain_read_wrote={plain_read_wrote} hit={hit} marker_content_matches={}",
            content == identity
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn prune_never_deletes_through_a_symlinked_layer_dir() -> Result<(), String> {
    let template = current_entry_bytes("build-prune-template-6")?;
    let base = scratch("build-prune-layer-symlink")?;
    let outside = scratch("build-prune-layer-outside")?;
    let outside_schema = outside.join(FILE_FACT_CACHE_SCHEMA_VERSION);
    let mut planted = Vec::new();
    for (index, age) in [40_u64, 30, 20].iter().enumerate() {
        planted.push(plant_build_entry(
            &outside_schema,
            &template,
            &format!("victim{index}.json"),
            &format!("0.5.{index}+x"),
            *age,
        )?);
    }
    std::os::unix::fs::symlink(&outside, base.join(CacheLayer::FileFacts.name()))
        .map_err(|error| format!("symlink: {error}"))?;
    let cache = RepoFileFactCache::at_base(&base);
    let _ = store_one(&cache);
    let all_kept = planted.iter().all(|path| path.exists());
    super::ignore_remove_dir_all(&base);
    super::ignore_remove_dir_all(&outside);
    if !all_kept {
        return Err("prune deleted files through a symlinked layer dir".to_string());
    }
    Ok(())
}
