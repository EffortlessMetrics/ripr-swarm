#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::super::CARGO_INPUT_IDENTITY_UNAVAILABLE;
use super::*;

fn key() -> RepoSeamCacheKey {
    RepoSeamCacheKey {
        schema_version: "s".to_owned(),
        analyzer_version: "a".to_owned(),
        workspace_root_hash: "r".to_owned(),
        files_content_hash: "f".to_owned(),
        cfg_features_hash: "c".to_owned(),
        config_hash: "g".to_owned(),
        test_intent_hash: "t".to_owned(),
        suppressions_hash: "p".to_owned(),
        workspace_manifests_hash: "m".to_owned(),
        lockfile_hash: "l".to_owned(),
        toolchain_hash: "z".to_owned(),
        seam_limit_key: "limit_1".to_owned(),
    }
}

fn inventory() -> PersistedScopedInventory {
    PersistedScopedInventory {
        classified: Vec::new(),
        classified_seams_considered: 3,
        total_rust_files: 9,
        total_production_files: 4,
        scoped_production_files: vec![PathBuf::from("src/a.rs")],
        changed_production_files: vec![PathBuf::from("src/a.rs")],
        parser_declined_files: Vec::new(),
        immediate_caller_files: Vec::new(),
        unevaluated_seams: 2,
        repo_seam_limit: PersistedSeamLimit::Computed(None),
    }
}

fn scratch(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-scoped-cache-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    Ok(dir)
}

#[test]
fn exact_key_and_identity_round_trip() -> Result<(), String> {
    let dir = scratch("round-trip")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    cache.store(&key(), b"identity", inventory())?;
    let loaded = cache.load(&key(), b"identity");
    let _ = std::fs::remove_dir_all(&dir);
    match loaded {
        CacheLoad::Hit(loaded) => {
            assert_eq!(loaded.classified_seams_considered, 3);
            assert_eq!(loaded.unevaluated_seams, 2);
            assert_eq!(
                loaded.scoped_production_files,
                vec![PathBuf::from("src/a.rs")]
            );
            Ok(())
        }
        other => Err(format!("expected a hit, got {other:?}")),
    }
}

/// Each key field and the identity independently gate admission, even
/// when a valid entry is planted at the file name the request would read.
#[test]
fn any_differing_key_field_or_identity_misses_even_at_the_requested_name() -> Result<(), String> {
    let dir = scratch("field-miss")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    cache.store(&key(), b"identity", inventory())?;
    let stored = std::fs::read(cache.entry_path(&key(), b"identity"))
        .map_err(|error| format!("read stored: {error}"))?;
    let x = || "x".to_owned();
    let variants: Vec<(&str, RepoSeamCacheKey)> = vec![
        (
            "schema",
            RepoSeamCacheKey {
                schema_version: x(),
                ..key()
            },
        ),
        (
            "analyzer",
            RepoSeamCacheKey {
                analyzer_version: x(),
                ..key()
            },
        ),
        (
            "root",
            RepoSeamCacheKey {
                workspace_root_hash: x(),
                ..key()
            },
        ),
        (
            "files",
            RepoSeamCacheKey {
                files_content_hash: x(),
                ..key()
            },
        ),
        (
            "cfg",
            RepoSeamCacheKey {
                cfg_features_hash: x(),
                ..key()
            },
        ),
        (
            "config",
            RepoSeamCacheKey {
                config_hash: x(),
                ..key()
            },
        ),
        (
            "intent",
            RepoSeamCacheKey {
                test_intent_hash: x(),
                ..key()
            },
        ),
        (
            "suppressions",
            RepoSeamCacheKey {
                suppressions_hash: x(),
                ..key()
            },
        ),
        (
            "manifests",
            RepoSeamCacheKey {
                workspace_manifests_hash: x(),
                ..key()
            },
        ),
        (
            "lockfile",
            RepoSeamCacheKey {
                lockfile_hash: x(),
                ..key()
            },
        ),
        (
            "toolchain",
            RepoSeamCacheKey {
                toolchain_hash: x(),
                ..key()
            },
        ),
        (
            "limit",
            RepoSeamCacheKey {
                seam_limit_key: "limit_2".to_owned(),
                ..key()
            },
        ),
    ];
    let mut outcomes = Vec::new();
    for (name, other) in &variants {
        // Plant the valid entry at the name the other key would read.
        std::fs::write(cache.entry_path(other, b"identity"), &stored)
            .map_err(|error| format!("plant: {error}"))?;
        outcomes.push((
            *name,
            matches!(cache.load(other, b"identity"), CacheLoad::Miss),
        ));
    }
    std::fs::write(cache.entry_path(&key(), b"other-identity"), &stored)
        .map_err(|error| format!("plant: {error}"))?;
    outcomes.push((
        "identity",
        matches!(cache.load(&key(), b"other-identity"), CacheLoad::Miss),
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let admitted: Vec<&str> = outcomes
        .iter()
        .filter(|(_, missed)| !missed)
        .map(|(name, _)| *name)
        .collect();
    assert!(
        admitted.is_empty(),
        "admitted despite a differing {admitted:?}"
    );
    assert_eq!(outcomes.len(), variants.len() + 1, "every field was probed");
    Ok(())
}

#[test]
fn unknown_cargo_configuration_is_never_stored_or_served() -> Result<(), String> {
    let dir = scratch("unreusable")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    let unreusable = RepoSeamCacheKey {
        workspace_manifests_hash: format!("x{CARGO_INPUT_IDENTITY_UNAVAILABLE}"),
        ..key()
    };
    let stored = cache.store(&unreusable, b"identity", inventory());
    let loaded = cache.load(&unreusable, b"identity");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(stored.is_err(), "an unreusable key must not publish");
    assert!(matches!(loaded, CacheLoad::Miss));
    Ok(())
}

#[test]
fn only_the_newest_entries_are_retained() -> Result<(), String> {
    let dir = scratch("prune")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    let total = RETAINED_ENTRIES + 4;
    for index in 0..total {
        let state = RepoSeamCacheKey {
            files_content_hash: format!("state-{index}"),
            ..key()
        };
        cache.store(&state, b"identity", inventory())?;
        // Distinct modification times so "newest" is well defined.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let kept = std::fs::read_dir(&dir)
        .map_err(|error| format!("read dir: {error}"))?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .count();
    let last = RepoSeamCacheKey {
        files_content_hash: format!("state-{}", total - 1),
        ..key()
    };
    let newest_kept = matches!(cache.load(&last, b"identity"), CacheLoad::Hit(_));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(kept, RETAINED_ENTRIES);
    assert!(newest_kept, "the newest entry must survive pruning");
    Ok(())
}

#[test]
fn entries_over_the_ceiling_are_neither_written_nor_read() -> Result<(), String> {
    let dir = scratch("ceiling")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    cache.store(&key(), b"identity", inventory())?;
    let size = std::fs::metadata(cache.entry_path(&key(), b"identity"))
        .map_err(|error| format!("stat: {error}"))?
        .len();
    // Read side: the same entry is a hit at its size and refused one byte under.
    let at_size = matches!(
        cache.load_within(&key(), b"identity", size),
        CacheLoad::Hit(_)
    );
    let under = cache.load_within(&key(), b"identity", size - 1);
    let refused =
        matches!(&under, CacheLoad::CorruptIgnored { reason } if reason.contains("ceiling"));
    // Write side: a ceiling below the encoded size stores nothing.
    let other = RepoSeamCacheKey {
        files_content_hash: "other".to_owned(),
        ..key()
    };
    let skipped = cache.store_within(&other, b"identity", inventory(), size - 1);
    let written = cache.entry_path(&other, b"identity").exists();
    let allowed = cache
        .store_within(&other, b"identity", inventory(), size + 1024)
        .is_ok();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(at_size, "an entry at the ceiling must be served");
    assert!(
        refused,
        "an entry over the ceiling must not be read: {under:?}"
    );
    assert!(
        skipped.is_err() && !written,
        "an over-ceiling store must write nothing"
    );
    assert!(allowed, "an under-ceiling store must succeed");
    Ok(())
}

#[test]
fn tied_modification_times_never_drop_the_entry_just_written() -> Result<(), String> {
    let dir = scratch("prune-tie")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    let tied = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    let mut paths = Vec::new();
    for index in 0..(RETAINED_ENTRIES + 3) {
        let path = dir.join(format!("{index:016x}.json"));
        let file = std::fs::File::create(&path).map_err(|error| format!("create: {error}"))?;
        file.set_modified(tied)
            .map_err(|error| format!("set mtime: {error}"))?;
        paths.push(path);
    }
    // The just-written entry sorts first by name, the worst tie case.
    let written = paths[0].clone();
    cache.prune(&written);
    let remaining: Vec<bool> = paths.iter().map(|path| path.exists()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(remaining[0], "the entry just written must survive a tie");
    assert_eq!(
        remaining.iter().filter(|kept| **kept).count(),
        RETAINED_ENTRIES,
        "exactly the retained count must remain: {remaining:?}"
    );
    Ok(())
}

/// An intact entry in another on-disk shape is a miss, not a hit that happens
/// to decode.
#[test]
fn an_intact_entry_of_another_shape_version_misses() -> Result<(), String> {
    let dir = scratch("shape-version")?;
    let cache = RepoScopedInventoryCache::at_dir(dir.clone());
    let plant = |version: &str| -> Result<CacheLoad<PersistedScopedInventory>, String> {
        let envelope = ScopedInventoryEnvelope {
            payload_digest: None,
            scoped_inventory_cache_schema_version: version.to_owned(),
            key: key(),
            reuse_identity_hex: hex(b"identity"),
            inventory: inventory(),
        };
        let digest = envelope.expected_digest()?;
        let bytes = serde_json::to_vec(&checksummed_body(&envelope, digest))
            .map_err(|error| error.to_string())?;
        std::fs::write(cache.entry_path(&key(), b"identity"), bytes)
            .map_err(|error| error.to_string())?;
        Ok(cache.load(&key(), b"identity"))
    };
    let current = plant(SCOPED_INVENTORY_CACHE_SCHEMA_VERSION)?;
    let other = plant("0.0")?;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(matches!(current, CacheLoad::Hit(_)), "control: {current:?}");
    assert!(matches!(other, CacheLoad::Miss), "{other:?}");
    Ok(())
}
