#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::*;
use crate::analysis::syntax::MacroBindingKind;

fn scan() -> PersistedMacroSiteScan {
    PersistedMacroSiteScan {
        source_len: 12,
        module_questions: vec![(3, "helpers".to_owned(), true)],
        drop_in_questions: vec![("pretty_assertions".to_owned(), false)],
        union: vec![(
            "assert_eq".to_owned(),
            MacroBindingSite {
                line: 4,
                kind: MacroBindingKind::MacroUse("mod helpers;".to_owned()),
                scope: Some((4, 9)),
                scope_bytes: Some((30, 90)),
                crate_local: true,
                module_local: false,
            },
        )],
        singletons: Vec::new(),
    }
}

fn scratch(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-macro-site-cache-{label}-{}-{}",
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
fn stored_scan_round_trips_under_its_key() -> Result<(), String> {
    let dir = scratch("round-trip")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let key = macro_site_scan_key("fn main() {}", &[], &[], &[]);
    let missing = cache.load(&key);
    cache.store_new(&key, &scan())?;
    let loaded = cache.load(&key);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(missing, None);
    assert_eq!(loaded, Some(scan()));
    Ok(())
}

#[test]
fn an_existing_entry_is_never_rewritten() -> Result<(), String> {
    let dir = scratch("write-once")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let key = macro_site_scan_key("fn main() {}", &[], &[], &[]);
    cache.store_new(&key, &scan())?;
    let first = std::fs::read(cache.entry_path(&key)).map_err(|error| error.to_string())?;
    let mut other = scan();
    other.union.clear();
    cache.store_new(&key, &other)?;
    let second = std::fs::read(cache.entry_path(&key)).map_err(|error| error.to_string())?;
    let loaded = cache.load(&key);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(first, second);
    assert_eq!(loaded, Some(scan()));
    Ok(())
}

#[test]
fn an_edited_entry_fails_its_digest_and_misses() -> Result<(), String> {
    let dir = scratch("tamper")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let key = macro_site_scan_key("fn main() {}", &[], &[], &[]);
    cache.store_new(&key, &scan())?;
    let path = cache.entry_path(&key);
    let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    // Flip the recorded answer: a forged trace must not replay.
    let forged = text.replacen("\"helpers\",true", "\"helpers\",false", 1);
    assert_ne!(forged, text, "the fixture must contain the recorded answer");
    std::fs::write(&path, forged).map_err(|error| error.to_string())?;
    let loaded = cache.load(&key);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(loaded, None);
    Ok(())
}

#[test]
fn an_entry_from_another_build_misses() -> Result<(), String> {
    let dir = scratch("other-build")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let key = macro_site_scan_key("fn main() {}", &[], &[], &[]);
    let envelope = MacroSiteScanEnvelope {
        payload_digest: None,
        macro_site_scan_cache_schema_version: MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION.to_owned(),
        analyzer_version: "another-build".to_owned(),
        scan: scan(),
    };
    let bytes = encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
    std::fs::write(cache.entry_path(&key), bytes).map_err(|error| error.to_string())?;
    let loaded = cache.load(&key);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(loaded, None);
    Ok(())
}

#[test]
fn the_key_separates_text_and_every_name_input() {
    let base = macro_site_scan_key("ab", &["c"], &[], &[]);
    assert_ne!(base, macro_site_scan_key("abc", &[], &[], &[]));
    assert_ne!(base, macro_site_scan_key("ab", &[], &["c"], &[]));
    assert_ne!(base, macro_site_scan_key("ab", &[], &[], &["c"]));
    assert_ne!(base, macro_site_scan_key("ab", &["c", "d"], &[], &[]));
    assert_eq!(base, macro_site_scan_key("ab", &["c"], &[], &[]));
}

#[test]
fn a_new_build_stores_and_hits_beside_an_older_builds_entry() -> Result<(), String> {
    let dir = scratch("rebuild")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let source = "fn main() {}";
    // What an earlier build left under its own name.
    let old_key = macro_site_scan_key_for("another-build", source, &[], &[], &[]);
    let envelope = MacroSiteScanEnvelope {
        payload_digest: None,
        macro_site_scan_cache_schema_version: MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION.to_owned(),
        analyzer_version: "another-build".to_owned(),
        scan: scan(),
    };
    let bytes = encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
    std::fs::write(cache.entry_path(&old_key), &bytes).map_err(|error| error.to_string())?;
    let key = macro_site_scan_key(source, &[], &[], &[]);
    let before = cache.load(&key);
    cache.store_new(&key, &scan())?;
    let after = cache.load(&key);
    let old_bytes = std::fs::read(cache.entry_path(&old_key)).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    assert_ne!(key, old_key, "the build identity is part of the entry name");
    assert_eq!(before, None);
    assert_eq!(after, Some(scan()), "the new build's store is served");
    assert_eq!(old_bytes, bytes, "the older entry is left as it was");
    Ok(())
}

/// #17514: a link at the layer folder must not carry entries outside the cache.
#[cfg(unix)]
#[test]
fn a_layer_linked_outside_the_base_stores_nothing() -> Result<(), String> {
    let top = std::env::temp_dir().join(format!("ripr-macro-layer-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    let base = top.join("cache");
    let outside = top.join("outside");
    for dir in [&base, &outside] {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    std::os::unix::fs::symlink(&outside, base.join(CacheLayer::MacroSiteScans.name()))
        .map_err(|err| err.to_string())?;
    let linked = RepoMacroSiteScanCache::at_base(&base).store_new("key", &scan());
    let escaped = std::fs::read_dir(&outside)
        .map_err(|err| err.to_string())?
        .count();
    let real = RepoMacroSiteScanCache::at_base(&top.join("real")).store_new("key", &scan());
    std::fs::remove_dir_all(&top).map_err(|err| err.to_string())?;
    assert!(
        linked
            .as_ref()
            .is_err_and(|err| err.contains("resolves outside")),
        "{linked:?}"
    );
    assert_eq!(escaped, 0);
    real
}
