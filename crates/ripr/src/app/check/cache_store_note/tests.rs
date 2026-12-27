#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::analysis::seam_cache::{FileFactStoreError, FileFactStoreStage};

#[test]
fn healthy_or_untouched_caches_say_nothing() {
    let base = Path::new("target/ripr/cache");
    assert_eq!(cache_store_failure_note(base, None, &[]), None);
    let mut rust = FileFactCacheStats::zero_work();
    rust.stores = 3;
    let preview = PreviewFactCacheStats {
        stores: 2,
        ..Default::default()
    };
    assert_eq!(
        cache_store_failure_note(base, Some(&rust), &[&preview]),
        None
    );
}

#[test]
fn a_rust_store_failure_names_the_cache_and_the_first_error() {
    let mut rust = FileFactCacheStats::zero_work();
    rust.record_store_failure(
        "src/lib.rs".into(),
        FileFactStoreError {
            stage: FileFactStoreStage::CreateDir,
            message: "create file fact cache dir failed: Read-only file system (os error 30)"
                .to_string(),
        },
    );
    let note = cache_store_failure_note(Path::new("target/ripr/cache"), Some(&rust), &[]);
    assert_eq!(
        note.as_deref(),
        Some(
            "ripr: could not write the cache under target/ripr/cache (create file fact cache \
             dir failed: Read-only file system (os error 30)); results are correct, but the \
             next run recomputes them. Point RIPR_CACHE_DIR at a writable directory to reuse \
             them."
        )
    );
}

#[test]
fn a_preview_store_failure_is_reported_with_or_without_a_reason() {
    let base = Path::new("cache");
    let failed = PreviewFactCacheStats {
        store_errors: 2,
        ..Default::default()
    };
    let note = cache_store_failure_note(base, None, &[&failed]).unwrap_or_default();
    assert!(
        note.starts_with("ripr: could not write the cache under cache; results are correct"),
        "{note}"
    );
    let unusable = PreviewFactCacheStats {
        unusable_base: Some("cache base is a file".to_string()),
        ..Default::default()
    };
    let note = cache_store_failure_note(base, None, &[&unusable]).unwrap_or_default();
    assert!(
        note.starts_with("ripr: could not write the cache under cache (cache base is a file);"),
        "{note}"
    );
}

#[test]
fn a_cache_location_that_is_a_file_gets_its_own_sentence() -> Result<(), String> {
    let base =
        std::env::temp_dir().join(format!("ripr-cache-store-note-file-{}", std::process::id()));
    std::fs::write(&base, "x").map_err(|error| error.to_string())?;
    let unusable = PreviewFactCacheStats {
        unusable_base: Some("cache base is a file".to_string()),
        ..Default::default()
    };
    let note = cache_store_failure_note(&base, None, &[&unusable]).unwrap_or_default();
    let removed = std::fs::remove_file(&base);
    assert!(
        note.contains("is a file, not a directory, so nothing was cached")
            && note.ends_with("or unset it to use target/ripr/cache."),
        "{note}"
    );
    assert!(!note.contains("cache base is a file"), "{note}");
    removed.map_err(|error| error.to_string())
}
