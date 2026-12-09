#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::seam_cache"))]
use super::*;

fn scratch(label: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    let dir = super::tests::isolated_dir(label);
    super::ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    Ok(dir)
}

fn store_one(cache: &RepoFileFactCache) -> Result<(), String> {
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn cached() {}\n");
    cache
        .store_file_facts(&key, &FileFacts::default())
        .map_err(|error| error.message)
}

fn plant_dir(path: &Path, marker: &str) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|error| format!("plant dir {}: {error}", path.display()))?;
    std::fs::write(path.join(marker), b"stale")
        .map_err(|error| format!("plant marker {}: {error}", path.display()))
}

#[test]
fn successful_store_removes_stale_schema_sibling_and_keeps_current() -> Result<(), String> {
    let base = scratch("prune-stale-schema")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    plant_dir(&layer.join("1.31"), "old.json")?;
    store_one(&cache)?;

    let current = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
    if !current.is_dir() {
        return Err(format!("current schema dir missing: {}", current.display()));
    }
    let stale = layer.join("1.31");
    if stale.exists() {
        super::ignore_remove_dir_all(&base);
        return Err("stale 1.31 sibling must be removed after a successful store".to_string());
    }
    super::ignore_remove_dir_all(&base);
    Ok(())
}

#[test]
fn successful_store_keeps_non_version_sibling_dir_and_file() -> Result<(), String> {
    let base = scratch("prune-keep-non-version")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    plant_dir(&layer.join("notes"), "readme.txt")?;
    std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    std::fs::write(layer.join("stray.json"), b"{}").map_err(|error| error.to_string())?;
    store_one(&cache)?;

    if !layer.join("notes").join("readme.txt").is_file() {
        super::ignore_remove_dir_all(&base);
        return Err("non-version sibling directory must be kept".to_string());
    }
    if !layer.join("stray.json").is_file() {
        super::ignore_remove_dir_all(&base);
        return Err("non-version sibling file must be kept".to_string());
    }
    super::ignore_remove_dir_all(&base);
    Ok(())
}

#[cfg(unix)]
#[test]
fn successful_store_does_not_follow_or_remove_through_symlinked_version_sibling()
-> Result<(), String> {
    let base = scratch("prune-symlink-version")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    let target = base.join("outside-target");
    plant_dir(&target, "keep-me")?;
    std::os::unix::fs::symlink(&target, layer.join("1.31")).map_err(|error| error.to_string())?;
    store_one(&cache)?;

    let link_meta = std::fs::symlink_metadata(layer.join("1.31"))
        .map_err(|error| format!("symlink metadata: {error}"))?;
    if !link_meta.file_type().is_symlink() {
        super::ignore_remove_dir_all(&base);
        return Err("version-named symlink sibling must remain a symlink".to_string());
    }
    if !target.join("keep-me").is_file() {
        super::ignore_remove_dir_all(&base);
        return Err("symlink target must not be removed through".to_string());
    }
    super::ignore_remove_dir_all(&base);
    Ok(())
}

#[test]
fn failed_store_does_not_prune_stale_schema_sibling() -> Result<(), String> {
    let base = scratch("prune-failed-store")?;
    let cache = RepoFileFactCache::at_base(&base);
    let layer = base.join(CacheLayer::FileFacts.name());
    plant_dir(&layer.join("1.31"), "old.json")?;
    std::fs::write(
        layer.join(FILE_FACT_CACHE_SCHEMA_VERSION),
        b"not a directory",
    )
    .map_err(|error| error.to_string())?;
    match store_one(&cache) {
        Err(_) => {}
        Ok(()) => {
            super::ignore_remove_dir_all(&base);
            return Err("store through a file component must fail".to_string());
        }
    }
    if !layer.join("1.31").join("old.json").is_file() {
        super::ignore_remove_dir_all(&base);
        return Err("failed store must not prune the stale sibling".to_string());
    }
    super::ignore_remove_dir_all(&base);
    Ok(())
}

#[test]
fn successful_store_does_not_touch_paths_outside_the_cache_base() -> Result<(), String> {
    let parent = scratch("prune-outside-parent")?;
    let base = parent.join("cache-base");
    std::fs::create_dir_all(&base).map_err(|error| error.to_string())?;
    let cache = RepoFileFactCache::at_base(&base);
    plant_dir(&parent.join("1.31"), "outside.json")?;
    plant_dir(
        &base.join("unrelated").join("1.31"),
        "inside-unrelated.json",
    )?;
    store_one(&cache)?;

    if !parent.join("1.31").join("outside.json").is_file() {
        super::ignore_remove_dir_all(&parent);
        return Err("directory outside the cache base must be left untouched".to_string());
    }
    if !base
        .join("unrelated")
        .join("1.31")
        .join("inside-unrelated.json")
        .is_file()
    {
        super::ignore_remove_dir_all(&parent);
        return Err(
            "same-named directory outside repo-file-facts must be left untouched".to_string(),
        );
    }
    super::ignore_remove_dir_all(&parent);
    Ok(())
}

#[test]
fn successful_store_does_not_prune_tracked_stale_schema_sibling() -> Result<(), String> {
    // Production `CorruptIgnored` still parses and stores (#7780). Prune
    // must not delete a Git-tracked schema sibling in that untrusted base.
    let root = scratch("prune-tracked-schema")?;
    crate::git::run_git(&root, &["init", "-q"]).map_err(|error| format!("git init: {error}"))?;
    let cache = RepoFileFactCache::at_base(&root);
    let layer = root.join(CacheLayer::FileFacts.name());
    plant_dir(&layer.join("1.31"), "old.json")?;
    crate::git::run_git(&root, &["add", "-f", "--", "."])
        .map_err(|error| format!("git add: {error}"))?;
    match cache.load_file_facts(&RepoFileFactCacheKey::new(
        Path::new("src/lib.rs"),
        b"pub fn cached() {}\n",
    )) {
        CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => {}
        other => {
            super::ignore_remove_dir_all(&root);
            return Err(format!(
                "tracked cache base must be refused on load, got {other:?}"
            ));
        }
    }
    store_one(&cache)?;
    if !layer.join("1.31").join("old.json").is_file() {
        super::ignore_remove_dir_all(&root);
        return Err("tracked stale 1.31 sibling must remain after a successful store".to_string());
    }
    super::ignore_remove_dir_all(&root);
    Ok(())
}
