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
