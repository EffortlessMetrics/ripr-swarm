#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
//! A stored result may serve a run only when every part of its key is the
//! run's own. Each case changes one part, so a comparison that forgets a part
//! cannot hide behind another one that also differs.

use super::*;

type KeyField = fn(&mut RepoSeamCacheKey) -> &mut String;

const EVERY_FIELD: [(&str, KeyField); 11] = [
    ("schema_version", |key| &mut key.schema_version),
    ("analyzer_version", |key| &mut key.analyzer_version),
    ("workspace_root_hash", |key| &mut key.workspace_root_hash),
    ("files_content_hash", |key| &mut key.files_content_hash),
    ("cfg_features_hash", |key| &mut key.cfg_features_hash),
    ("config_hash", |key| &mut key.config_hash),
    ("test_intent_hash", |key| &mut key.test_intent_hash),
    ("suppressions_hash", |key| &mut key.suppressions_hash),
    ("workspace_manifests_hash", |key| {
        &mut key.workspace_manifests_hash
    }),
    ("lockfile_hash", |key| &mut key.lockfile_hash),
    ("toolchain_hash", |key| &mut key.toolchain_hash),
];

fn key() -> RepoSeamCacheKey {
    let part = |name: &str| format!("{name} of this run");
    RepoSeamCacheKey {
        schema_version: part("schema_version"),
        analyzer_version: part("analyzer_version"),
        workspace_root_hash: part("workspace_root_hash"),
        files_content_hash: part("files_content_hash"),
        cfg_features_hash: part("cfg_features_hash"),
        config_hash: part("config_hash"),
        test_intent_hash: part("test_intent_hash"),
        suppressions_hash: part("suppressions_hash"),
        workspace_manifests_hash: part("workspace_manifests_hash"),
        lockfile_hash: part("lockfile_hash"),
        toolchain_hash: part("toolchain_hash"),
        seam_limit_key: "unlimited".to_string(),
    }
}

/// Asserts that `matches` takes the run's own key and refuses it with any one
/// part changed.
fn needs_every_part(stored: &str, matches: impl Fn(&RepoSeamCacheKey) -> bool) {
    assert!(matches(&key()), "{stored}: the same key");
    for (name, field) in EVERY_FIELD {
        let mut other = key();
        field(&mut other).push_str(", changed");
        assert!(!matches(&other), "{stored}: another {name}");
    }
}

#[test]
fn a_stored_result_needs_every_part_of_the_key() {
    let whole = CacheEnvelope::new(key(), Vec::new(), None);
    needs_every_part("envelope", |key| whole.matches_key(key));

    let mut manifest = ShardedCacheManifest::new(key(), 0, 0, Vec::new(), None, Vec::new());
    needs_every_part("manifest", |key| manifest.matches_key(key));

    let mut shard = ShardedCacheEnvelope::new(key(), 0, 1, Vec::new());
    needs_every_part("shard", |key| shard.matches_key(key));

    // The layout of the sharded files has a version of its own.
    manifest.sharded_cache_schema_version.push_str(".old");
    assert!(!manifest.matches_key(&key()), "manifest of another layout");
    shard.sharded_cache_schema_version.push_str(".old");
    assert!(!shard.matches_key(&key()), "shard of another layout");
}

#[test]
fn stored_file_facts_need_the_same_file_and_content() {
    let key =
        |path: &str, content: &str| RepoFileFactCacheKey::new(Path::new(path), content.as_bytes());
    let own = key("src/lib.rs", "fn a() {}");
    let stored = FileFactCacheEnvelope::new(own.clone(), FileFacts::default());
    assert!(stored.matches_key(&own));
    assert!(!stored.matches_key(&key("src/main.rs", "fn a() {}")));
    assert!(!stored.matches_key(&key("src/lib.rs", "fn b() {}")));
    for change in [
        |key: &mut RepoFileFactCacheKey| key.schema_version.push_str(".old"),
        |key: &mut RepoFileFactCacheKey| key.analyzer_version.push_str(".old"),
    ] {
        let mut other = own.clone();
        change(&mut other);
        assert!(!stored.matches_key(&other), "{other:?}");
    }
}
