#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
//! RIPR-SPEC-0005: numeric generations are wire namespaces, not sufficient
//! semantic identities. At the same generation, model two repair builds,
//! changes to facade and linked features in isolation, and a key missing
//! the linked component. These synthetic cases complement the tests for
//! transitions between schema generations.

use super::*;
use crate::analysis::seams::SeamGripClass;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter as _};

#[test]
fn declared_language_features_require_cache_identity_coverage() -> Result<(), String> {
    let manifest: toml::Value =
        toml::from_str(include_str!("../../../Cargo.toml")).map_err(|error| error.to_string())?;
    let features = manifest
        .get("features")
        .and_then(toml::Value::as_table)
        .ok_or("missing crate feature declarations")?;
    let languages: BTreeSet<&str> = features
        .keys()
        .map(String::as_str)
        .filter(|name| name.starts_with("lang-"))
        .collect();
    assert_eq!(
        languages,
        BTreeSet::from([
            "lang-rust",
            "lang-typescript",
            "lang-python",
            "lang-perl",
            "lang-go"
        ]),
        "extend build_identity::cache_identity and its feature-set discriminator when adding a language"
    );
    Ok(())
}

#[test]
fn go_parser_feature_is_bound_into_the_cache_identity() {
    assert_eq!(
        crate::build_identity::cache_identity().contains("+parser:go"),
        cfg!(feature = "lang-go"),
        "the Go parser feature and its cache identity component must agree"
    );
}

fn other_semantic_builds() -> Result<[String; 5], String> {
    let current = crate::build_identity::cache_identity();
    let sibling = if cfg!(feature = "lang-perl") {
        current.replace("perl=1", "perl=0")
    } else {
        current.replace("perl=0", "perl=1")
    };
    assert_ne!(
        sibling, current,
        "live identity must bind compiled features"
    );
    let (source, features) = current
        .split_once("+linked-languages-v1:")
        .ok_or("missing linked language availability")?;
    let (linked, facade) = features
        .split_once("+languages:")
        .ok_or("missing facade language features")?;
    let (rest, perl) = linked
        .split_at_checked(4)
        .ok_or("incomplete linked language availability")?;
    let other_perl = match perl {
        "0" => "1",
        "1" => "0",
        _ => return Err(format!("invalid linked Perl availability {perl:?}")),
    };
    Ok([
        format!(
            "{}+1111111111111111111111111111111111111111",
            env!("CARGO_PKG_VERSION")
        ),
        format!(
            "{}+2222222222222222222222222222222222222222",
            env!("CARGO_PKG_VERSION")
        ),
        sibling,
        format!("{source}+linked-languages-v1:{rest}{other_perl}+languages:{facade}"),
        format!("{source}+languages:{facade}"),
    ])
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Result<Self, String> {
        std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
        let path = super::tests::isolated_dir(label);
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        super::ignore_remove_dir_all(&self.0);
    }
}

#[test]
fn same_generation_file_facts_refuse_other_builds_even_at_current_path() -> Result<(), String> {
    let scratch = Scratch::new("same-generation-file-facts")?;
    let cache = RepoFileFactCache::at_base(&scratch.0);
    let file = Path::new("src/lib.rs");
    let source = "pub fn owner(x: i32) -> i32 { x + 1 }\n";
    let current = RaRustSyntaxAdapter.summarize_file(file, source)?;
    assert_eq!(current.functions.len(), 1, "nonempty parser stimulus");
    let mut previous = current.clone();
    previous.functions.clear();
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    let mut previous_keys = Vec::new();
    for analyzer_version in other_semantic_builds()? {
        let previous_key = key.with_test_analyzer_identity(analyzer_version);
        assert_eq!(previous_key.schema_version, key.schema_version);
        assert_ne!(previous_key.filename(), key.filename());
        cache.store_file_facts(&previous_key, &previous)?;
        assert!(
            matches!(cache.load_file_facts(&previous_key), CacheLoad::Hit(ref facts) if facts == &previous)
        );
        // Challenge envelope admission independently of key-derived filenames.
        std::fs::copy(cache.entry_path(&previous_key), cache.entry_path(&key))
            .map_err(|error| error.to_string())?;
        assert!(matches!(cache.load_file_facts(&key), CacheLoad::Miss));
        assert!(!cache.known_file_paths().contains(file));
        previous_keys.push(previous_key);
    }
    cache.store_file_facts(&key, &current)?;
    assert!(matches!(cache.load_file_facts(&key), CacheLoad::Hit(ref facts) if facts == &current));
    assert!(cache.known_file_paths().contains(file));
    for previous_key in previous_keys {
        assert!(
            matches!(cache.load_file_facts(&previous_key), CacheLoad::Hit(ref facts) if facts == &previous)
        );
    }
    Ok(())
}

#[test]
fn same_generation_classified_builds_coexist_without_replaying_each_other() -> Result<(), String> {
    for sharded in [false, true] {
        let scratch = Scratch::new("same-generation-classified")?;
        let cache = RepoSeamFactCache::at_base(
            &scratch.0,
            ClassifiedCacheFamily::SeamFacts,
            CACHE_SCHEMA_VERSION,
        );
        let key = super::tests::empty_state().cache_key();
        let mut corrected = super::tests::sample_classified();
        corrected.class = SeamGripClass::ReachableUnrevealed;
        let count = if sharded { 2 } else { 1 };
        let corrected = vec![corrected; count];
        let mut previous_rows = Vec::new();
        let previous_classes = [
            SeamGripClass::StronglyGripped,
            SeamGripClass::WeaklyGripped,
            SeamGripClass::Ungripped,
        ];
        for (analyzer_version, class) in other_semantic_builds()?
            .into_iter()
            .zip(previous_classes.into_iter().cycle())
        {
            let previous_key = RepoSeamCacheKey {
                analyzer_version,
                ..key.clone()
            };
            assert_eq!(previous_key.schema_version, key.schema_version);
            assert_ne!(previous_key.filename(), key.filename());
            let mut previous = super::tests::sample_classified();
            previous.class = class;
            let previous = vec![previous; count];
            store(&cache, &previous_key, &previous, sharded)?;
            assert_warm(&cache, &previous_key, &previous)?;
            // Seed the complete old entry at the current key's location.
            // Valid old bytes must miss because of identity, not because
            // a file is absent or its payload digest is invalid.
            copy_entry(&cache, &previous_key, &key, sharded)?;
            assert!(matches!(
                cache.load_classified_seams_with_fallback(&key)?,
                CacheLoad::Miss
            ));
            previous_rows.push((previous_key, previous));
        }
        store(&cache, &key, &corrected, sharded)?;
        assert_warm(&cache, &key, &corrected)?;
        for (previous_key, previous) in &previous_rows {
            assert_warm(&cache, previous_key, previous)?;
        }
        if sharded {
            // Hold the current manifest fixed and transplant a prior
            // build's valid shard: the shard has its own admission guard.
            let current_manifest = read_manifest(&cache, &key)?;
            let previous_key = &previous_rows.first().ok_or("missing seeded predecessor")?.0;
            let previous_manifest = read_manifest(&cache, previous_key)?;
            let current_shard = current_manifest
                .shards
                .first()
                .ok_or("missing current shard")?;
            let previous_shard = previous_manifest
                .shards
                .first()
                .ok_or("missing previous shard")?;
            std::fs::copy(
                cache
                    .sharded_entry_dir(previous_key)
                    .join(&previous_shard.file),
                cache.sharded_entry_dir(&key).join(&current_shard.file),
            )
            .map_err(|error| error.to_string())?;
            assert!(
                matches!(cache.load_classified_seams_with_fallback(&key)?, CacheLoad::CorruptIgnored { reason } if reason.contains("sharded cache key mismatch"))
            );
            store(&cache, &key, &corrected, sharded)?;
            assert_warm(&cache, &key, &corrected)?;
        }
    }
    Ok(())
}

fn store(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    rows: &[ClassifiedSeam],
    sharded: bool,
) -> Result<(), String> {
    let limit = if sharded { 1 } else { 10 };
    cache.store_classified_seams_with_limit(key, rows, None, limit)?;
    assert_eq!(cache.sharded_manifest_path(key).exists(), sharded);
    assert_eq!(cache.entry_path(key).exists(), !sharded);
    Ok(())
}

fn assert_warm(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    expected: &[ClassifiedSeam],
) -> Result<(), String> {
    let CacheLoad::Hit((actual, _, _)) = cache.load_classified_seams_with_fallback(key)? else {
        return Err("expected nonempty warm hit".to_owned());
    };
    assert!(!actual.is_empty());
    assert_eq!(
        serde_json::to_value(actual).map_err(|error| error.to_string())?,
        serde_json::to_value(expected).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn read_manifest(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
) -> Result<ShardedCacheManifest, String> {
    codec::decode_sharded_manifest(
        &std::fs::read(cache.sharded_manifest_path(key)).map_err(|error| error.to_string())?,
    )
}

fn copy_entry(
    cache: &RepoSeamFactCache,
    from: &RepoSeamCacheKey,
    to: &RepoSeamCacheKey,
    sharded: bool,
) -> Result<(), String> {
    if sharded {
        let manifest = read_manifest(cache, from)?;
        manifest.validate_integrity()?;
        assert!(!manifest.shards.is_empty());
        for shard in &manifest.shards {
            let source = cache.sharded_entry_dir(from).join(&shard.file);
            let dest = cache.sharded_entry_dir(to).join(&shard.file);
            std::fs::create_dir_all(dest.parent().ok_or("shard has no parent")?)
                .map_err(|error| error.to_string())?;
            std::fs::copy(source, dest).map_err(|error| error.to_string())?;
        }
        std::fs::copy(
            cache.sharded_manifest_path(from),
            cache.sharded_manifest_path(to),
        )
        .map_err(|error| error.to_string())?;
    } else {
        std::fs::copy(cache.entry_path(from), cache.entry_path(to))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
