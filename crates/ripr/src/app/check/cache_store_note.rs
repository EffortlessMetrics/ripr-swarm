//! The default-screen note for a check whose fact caches could not be
//! written (#17615).
//!
//! A read-only checkout, a container with a read-only workspace mount, or a
//! blocked `RIPR_CACHE_DIR` analyzes correctly but stores nothing, so every
//! later run starts cold. `-v` already lists each store failure; without it
//! nothing said so, and the user never learned about `RIPR_CACHE_DIR`.

use crate::analysis::language::adapter::PreviewFactCacheStats;
use crate::analysis::seam_cache::FileFactCacheStats;
use std::path::Path;

/// The one stderr line for a run whose Rust or preview-language fact cache
/// failed to store anything it computed, or `None` when every store
/// succeeded. `cache_base` is the cache root the run used.
pub(super) fn cache_store_failure_note(
    cache_base: &Path,
    rust: Option<&FileFactCacheStats>,
    preview: &[&PreviewFactCacheStats],
) -> Option<String> {
    let rust_failure = rust.filter(|stats| stats.store_errors > 0).map(|stats| {
        stats
            .store_failures
            .first()
            .map(|failure| failure.error.clone())
    });
    let preview_failure = preview
        .iter()
        .find(|stats| stats.store_errors > 0 || stats.unusable_base.is_some())
        .map(|stats| stats.unusable_base.clone());
    let reason = match (rust_failure, preview_failure) {
        (None, None) => return None,
        (Some(Some(reason)), _) | (_, Some(Some(reason))) => format!(" ({reason})"),
        _ => String::new(),
    };
    Some(format!(
        "ripr: could not write the cache under {}{reason}; results are correct, but the next \
         run recomputes them. Point RIPR_CACHE_DIR at a writable directory to reuse them.",
        crate::output::path::human_path(cache_base)
    ))
}

/// True the first time a process asks. A long-lived LSP or MCP server
/// re-runs checks on every refresh; the cache stays unwritable for all of
/// them, so its log gets the note once instead of once per refresh.
pub(super) fn first_in_process() -> bool {
    static NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    !NOTED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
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
}
