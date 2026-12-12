#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::*;
use crate::analysis::syntax::RustSyntaxAdapter as _;

fn isolated_dir(label: &str) -> PathBuf {
    let suffix = crate::testing::unique_temp_suffix();
    std::env::temp_dir().join(format!("ripr-cache-gen-{label}-{suffix}"))
}

fn cfg_test_helper_source() -> &'static str {
    // The #3286 shape: a plain helper inside an inline #[cfg(test)]
    // module mediating a #[test] -> owner relation.
    "pub fn device_labels() -> Vec<&'static str> {\n  Vec::new()\n}\n\n#[cfg(test)]\nmod tests {\n  use super::*;\n\n  fn exercise_device_labels() -> Vec<&'static str> {\n    device_labels()\n  }\n\n  #[test]\n  fn helper_reaches_device_labels() {\n    let labels = exercise_device_labels();\n    assert!(labels.is_empty());\n  }\n}\n"
}

#[test]
fn previous_generation_file_fact_envelope_with_identical_identity_is_a_miss() -> Result<(), String>
{
    // #3287: seed an envelope under the previous generation with the
    // same package/path/content identity, then prove the current
    // generation cannot return it — even if the file were copied into
    // the current directory, the embedded key identity mismatches.
    let dir = isolated_dir("gen-file-fact");
    super::ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let file = Path::new("src/labels.rs");
    let content = cfg_test_helper_source().as_bytes().to_vec();
    for predecessor in [
        "1.21", "1.22", "1.23", "1.24", "1.25", "1.26", "1.27", "1.37",
    ] {
        let previous_key = RepoFileFactCacheKey {
            schema_version: predecessor.to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            file_path: file.to_path_buf(),
            content_hash: content_hash_for(&content),
        };
        let previous_facts = FileFacts::default();
        cache.store_file_facts(&previous_key, &previous_facts)?;
        // The stale envelope stays on disk...
        assert!(cache.entry_path(&previous_key).exists());

        // ...but the current-generation key with identical package, path,
        // and content identity must miss.
        let current_key = RepoFileFactCacheKey::new(file, &content);
        assert_ne!(previous_key.schema_version, current_key.schema_version);
        match cache.load_file_facts(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "expected Miss across the generation transition, got {other:?}"
                ));
            }
        }
        // Copied-file defense: even if the stale envelope were copied to
        // the current key's entry path, the embedded key identity inside
        // the envelope mismatches and the load still misses.
        let current_path = cache.entry_path(&current_key);
        let stale_bytes = std::fs::read(cache.entry_path(&previous_key))
            .map_err(|error| format!("read stale envelope: {error}"))?;
        if let Some(parent) = current_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create current entry dir: {error}"))?;
        }
        std::fs::write(&current_path, stale_bytes)
            .map_err(|error| format!("copy stale envelope: {error}"))?;
        match cache.load_file_facts(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "expected Miss for a copied previous-generation envelope, got {other:?}"
                ));
            }
        }
        // And the stale entry itself, loaded by its own key, no longer
        // satisfies current analysis identity: it can only be reached by
        // the previous key, which current code never constructs.
        match cache.load_file_facts(&previous_key) {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: previous key should still read its own envelope, got {other:?}"
                ));
            }
        }
    }
    super::ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn classified_generation_before_parser_backed_shadow_facts_is_a_miss() -> Result<(), String> {
    // #3739 review (codex h6Z9w): the parser-backed shadow facts
    // (#3727 Slice A) change the shadow authority behind the
    // `SeamCalleeCall` relation and the guarded-match oracle, and the
    // classified-seam cache loads BEFORE any file-fact rebuild — a warm
    // hit returns classified seams without re-reading a single file —
    // so the file-fact generation bump alone cannot invalidate it. A
    // classified envelope seeded under the pre-#3727 1.11 generation
    // with identical identity fields must miss the current generation's
    // key, or warm workspaces would replay pre-#3727 shadow
    // classification indefinitely.
    let dir = isolated_dir("gen-shadow-facts-classified");
    super::ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let previous_key = RepoSeamCacheKey {
        schema_version: "1.11".to_string(),
        analyzer_version: crate::build_identity::cache_identity().to_string(),
        workspace_root_hash: hash_str("/ws"),
        files_content_hash: hash_str("corpus"),
        cfg_features_hash: hash_str(""),
        config_hash: hash_str(""),
        test_intent_hash: hash_str(""),
        suppressions_hash: hash_str(""),
        workspace_manifests_hash: hash_str("manifests"),
        lockfile_hash: hash_str("lock"),
        toolchain_hash: hash_str("toolchain"),
        seam_limit_key: "unlimited".to_string(),
    };
    cache.store_classified_seams_with_limit(
        &previous_key,
        &[],
        None,
        CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
    )?;
    // The stale envelope stays on disk...
    assert!(cache.entry_path(&previous_key).exists());

    // ...but the current-generation key with identical identity fields
    // must miss — through the single AND the sharded fallback path.
    let mut current_key = previous_key.clone();
    current_key.schema_version = CACHE_SCHEMA_VERSION.to_string();
    assert_ne!(previous_key.schema_version, current_key.schema_version);
    match cache.load_classified_seams_with_fallback(&current_key)? {
        CacheLoad::Miss => {}
        other => {
            return Err(format!(
                "expected Miss across the pre-#3727 classified generation, got {other:?}"
            ));
        }
    }
    match cache.load_classified_seams_with_fallback(&previous_key)? {
        CacheLoad::Hit(_) => {}
        other => {
            return Err(format!(
                "seed sanity: previous key should still read its own envelope, got {other:?}"
            ));
        }
    }
    super::ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn file_fact_generation_before_comment_masking_is_a_miss() -> Result<(), String> {
    // #3633 review (coderabbit Ltle): call and literal extraction now
    // masks comments and string contents, changing the stored
    // FileFacts.calls/literals. An envelope seeded under the 0.9
    // generation (pre-masking) must miss the current generation's key
    // with identical identity fields.
    let dir = isolated_dir("gen-masked-facts");
    super::ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let file = Path::new("src/commented.rs");
    let content = "fn check() {\n    /* other_call(9); */\n    live_call(3);\n}\n"
        .as_bytes()
        .to_vec();
    let previous_key = RepoFileFactCacheKey {
        schema_version: "0.9".to_string(),
        analyzer_version: crate::build_identity::cache_identity().to_string(),
        file_path: file.to_path_buf(),
        // Production derives this field via `hash_bytes`, so the seed
        // must too: the only difference from the current key is then
        // the schema generation, making the miss prove the boundary.
        content_hash: hash_bytes(&content),
    };
    cache.store_file_facts(&previous_key, &FileFacts::default())?;
    assert!(cache.entry_path(&previous_key).exists());

    let current_key = RepoFileFactCacheKey::new(file, &content);
    assert_ne!(previous_key.schema_version, current_key.schema_version);
    match cache.load_file_facts(&current_key) {
        CacheLoad::Miss => {}
        other => {
            return Err(format!(
                "expected Miss across the pre-masking file-fact generation, got {other:?}"
            ));
        }
    }
    match cache.load_file_facts(&previous_key) {
        CacheLoad::Hit(_) => {}
        other => {
            return Err(format!(
                "seed sanity: previous key should still read its own envelope, got {other:?}"
            ));
        }
    }
    super::ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cold_current_run_then_warm_rerun_preserves_3286_semantics() -> Result<(), String> {
    // #3287: cold populate under the current generation from the real
    // indexer, warm-load the same identity, and prove the #3273/#3286
    // semantics survive as a genuine cache hit.
    let dir = isolated_dir("gen-cold-warm");
    super::ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let file = Path::new("src/labels.rs");
    let source = cfg_test_helper_source();
    let content = source.as_bytes().to_vec();
    let key = RepoFileFactCacheKey::new(file, &content);

    // Cold: current producer facts carry the corrected semantics.
    let parsed = crate::analysis::syntax::RaRustSyntaxAdapter
        .summarize_file(file, source)
        .map_err(|error| format!("parse fixture: {error}"))?;
    cache.store_file_facts(&key, &parsed)?;
    let warm = match cache.load_file_facts(&key) {
        CacheLoad::Hit(facts) => facts,
        other => return Err(format!("expected warm Hit, got {other:?}")),
    };
    let helper = warm
        .functions
        .iter()
        .find(|function| function.name == "exercise_device_labels")
        .ok_or("helper missing from warm facts")?;
    assert!(
        helper.source_role.is_evidence_role(),
        "warm hit keeps the #3273 evidence role"
    );
    assert!(
        !warm
            .tests
            .iter()
            .any(|test| test.name == "exercise_device_labels"),
        "warm hit keeps TestFact reserved for actual tests"
    );
    assert!(
        warm.tests
            .iter()
            .any(|test| test.name == "helper_reaches_device_labels"),
        "warm hit keeps the real test as an executable selector"
    );
    super::ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn generation_law_follows_env_relocation_and_sharded_paths() -> Result<(), String> {
    // #3287: RIPR_CACHE_DIR relocation and sharded classified paths
    // obey the same generation law.
    let relocated = cache_base_dir_from_env(Path::new("/ws"), Ok("/custom/cache".to_string()));
    assert_eq!(relocated, PathBuf::from("/custom/cache"));

    let full = RepoSeamFactCache::at(Path::new("/ws"));
    assert!(
        full.dir.ends_with(CACHE_SCHEMA_VERSION),
        "full cache directory must be generation-scoped: {:?}",
        full.dir
    );
    assert!(
        full.sharded_dir
            .ends_with(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
        "sharded paths must be generation-scoped: {:?}",
        full.sharded_dir
    );
    let mut outer = full.sharded_dir.ancestors();
    // `ancestors()` yields the path itself first. Use that step so the
    // `#[must_use]` `Option` is not discarded with `let _ =`.
    let skipped_self = outer.next();
    assert!(
        skipped_self.is_some(),
        "ancestors() yields the sharded dir itself before its parents"
    );
    assert!(
        outer
            .next()
            .is_some_and(|component| component.ends_with(CACHE_SCHEMA_VERSION)),
        "sharded paths embed the outer generation and cannot bypass it: {:?}",
        full.sharded_dir
    );

    let compact = RepoSeamFactCache::at_compact_classified(Path::new("/ws"));
    assert!(
        compact
            .dir
            .ends_with(COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
        "compact cache directory must be generation-scoped: {:?}",
        compact.dir
    );

    let file_facts = RepoFileFactCache::at(Path::new("/ws"));
    assert!(
        file_facts.dir.ends_with(FILE_FACT_CACHE_SCHEMA_VERSION),
        "file-fact cache directory must be generation-scoped: {:?}",
        file_facts.dir
    );
    Ok(())
}

#[test]
fn production_entry_dirs_match_every_production_cache_constructor() {
    let root = Path::new("/ws");
    let full = RepoSeamFactCache::at(root);
    let compact = RepoSeamFactCache::at_compact_classified(root);
    // Independent expectation, hand-written here: only the two
    // sharded caches create subdirectories (a per-key directory and
    // a generation directory under `sharded_dir`); the single-entry,
    // corpus-fingerprint and file-fact caches write files directly
    // in their entry directory. Production derives its flags from
    // each constructor's `entry_dirs`/`entry_dir` (#6707), so this
    // table must not: flipping a constructor flag changes the
    // production side only and fails this test.
    let mut expected = vec![
        (full.dir.clone(), false),
        (full.sharded_dir.clone(), true),
        (compact.dir.clone(), false),
        (compact.sharded_dir.clone(), true),
        (RepoCorpusFingerprintCache::at(root).dir, false),
        (RepoFileFactCache::at(root).dir, false),
    ];
    #[cfg(feature = "lang-typescript")]
    expected.push((
        TypeScriptFileFactStore::at(root).dir_path().to_path_buf(),
        false,
    ));
    #[cfg(feature = "lang-python")]
    expected.push((
        PythonFileFactStore::at(root).dir_path().to_path_buf(),
        false,
    ));
    expected.extend([
        (RepoModuleTreeScanCache::at(root).dir, false),
        (
            cache_base_dir(root).join("repo-macro-site-scans/0.1"),
            false,
        ),
        (RepoScopedInventoryCache::at(root).dir, false),
    ]);
    assert_eq!(production_entry_dirs(&cache_base_dir(root)), expected);
    // The constructors doctor's list is derived from must carry the
    // same flags, so a flag flipped in `entry_dirs`/`entry_dir`
    // alone (without touching `production_entry_dirs`) also fails.
    let mut constructed = Vec::new();
    constructed.extend(full.entry_dirs());
    constructed.extend(compact.entry_dirs());
    constructed.push(RepoCorpusFingerprintCache::at(root).entry_dir());
    constructed.push(RepoFileFactCache::at(root).entry_dir());
    #[cfg(feature = "lang-typescript")]
    constructed.push(TypeScriptFileFactStore::at(root).entry_dir());
    #[cfg(feature = "lang-python")]
    constructed.push(PythonFileFactStore::at(root).entry_dir());
    constructed.push(RepoModuleTreeScanCache::at(root).entry_dir());
    constructed.push(RepoMacroSiteScanCache::at(root).entry_dir());
    constructed.push(RepoScopedInventoryCache::at(root).entry_dir());
    assert_eq!(constructed, expected);
}

/// Analyzer identities another build of this same package version could
/// have written: the bare version (every build before the cache keyed on
/// the build) and a clean build of a different commit.
fn other_builds_of_this_version() -> [String; 2] {
    [
        env!("CARGO_PKG_VERSION").to_string(),
        format!(
            "{}+0123456789abcdef0123456789abcdef01234567",
            env!("CARGO_PKG_VERSION")
        ),
    ]
}

#[test]
fn file_facts_written_by_another_build_of_this_version_are_a_miss() -> Result<(), String> {
    let file = Path::new("src/lib.rs");
    let content = b"pub fn f() -> u32 { 1 }\n".to_vec();
    let current_key = RepoFileFactCacheKey::new(file, &content);
    for analyzer_version in other_builds_of_this_version() {
        let dir = isolated_dir("other-build-facts");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let other_build_key = RepoFileFactCacheKey {
            analyzer_version: analyzer_version.clone(),
            ..current_key.clone()
        };
        assert_ne!(other_build_key, current_key);
        let facts = FileFacts {
            path: file.to_path_buf(),
            ..FileFacts::default()
        };
        cache.store_file_facts(&other_build_key, &facts)?;
        match cache.load_file_facts(&other_build_key) {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: {analyzer_version} should read its own entry, got {other:?}"
                ));
            }
        }
        match cache.load_file_facts(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "file facts from build {analyzer_version} were served to build {}: {other:?}",
                    crate::build_identity::cache_identity()
                ));
            }
        }
        // That miss is a build change, not a content change: another
        // build's entry must not mark the file as previously cached.
        assert!(
            !cache.known_file_paths().contains(file),
            "an entry from build {analyzer_version} was attributed as this file's earlier content"
        );
        cache.store_file_facts(&current_key, &facts)?;
        assert!(cache.known_file_paths().contains(file));
        super::ignore_remove_dir_all(&dir);
    }
    Ok(())
}

#[test]
fn classified_seams_written_by_another_build_of_this_version_are_a_miss() -> Result<(), String> {
    let current_key = WorkspaceKeyContext {
        rust_config: &Default::default(),
        workspace_root: Path::new("/ws"),
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key(hash_str("corpus"));
    for analyzer_version in other_builds_of_this_version() {
        let dir = isolated_dir("other-build-seams");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let other_build_key = RepoSeamCacheKey {
            analyzer_version: analyzer_version.clone(),
            ..current_key.clone()
        };
        cache.store_classified_seams_with_limit(
            &other_build_key,
            &[],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )?;
        match cache.load_classified_seams_with_fallback(&other_build_key)? {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: {analyzer_version} should read its own entry, got {other:?}"
                ));
            }
        }
        match cache.load_classified_seams_with_fallback(&current_key)? {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "classified seams from build {analyzer_version} were served to build {}: {other:?}",
                    crate::build_identity::cache_identity()
                ));
            }
        }
        super::ignore_remove_dir_all(&dir);
    }
    Ok(())
}

fn content_hash_for(content: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = <sha2::Sha256 as sha2::Digest>::digest(content);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let wrote = write!(hex, "{byte:02x}");
        assert!(wrote.is_ok(), "writing hex into a String is infallible");
    }
    hex
}
