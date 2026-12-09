#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::generated_rust_corpus"))]
use super::partition_analyzable_rust_corpus;
use crate::config::RiprConfig;
use std::path::{Path, PathBuf};

fn paths(values: &[&str]) -> Vec<PathBuf> {
    values.iter().map(PathBuf::from).collect()
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn changed_vendor_context_excludes_evidence_and_refreshes_skip_strength() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-contextual-corpus-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    for path in [
        "src/lib.rs",
        "src/third_party/lib.rs",
        "src/third_party/tests/oracle.rs",
        "src/third_party/generated.rs",
    ] {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().ok_or("missing fixture parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(full, "pub fn value() -> u32 { 1 }\n").map_err(|error| error.to_string())?;
    }
    let config = RiprConfig::default();
    let changed = paths(&["src/third_party/.cargo-checksum.json"]);
    assert!(!root.join(&changed[0]).exists());
    let canonical = super::discover_analyzable_rust_corpus(&root, &config)?;
    assert_eq!(
        canonical.analyzable,
        paths(&[
            "src/lib.rs",
            "src/third_party/lib.rs",
            "src/third_party/tests/oracle.rs"
        ])
    );
    assert_eq!(
        canonical.naming_only_skips,
        paths(&["src/third_party/generated.rs"])
    );
    let (selected, different) =
        super::discover_analyzable_rust_corpus_for_changed_paths(&root, &config, &changed)?;
    assert!(
        different,
        "evidence inputs are part of corpus comparability"
    );
    assert_eq!(selected.analyzable, paths(&["src/lib.rs"]));
    assert!(
        selected.naming_only_skips.is_empty(),
        "vendor exclusion is stronger than naming"
    );
    for path in ["src/third_party/lib.rs", "src/third_party/tests/oracle.rs"] {
        std::fs::remove_file(root.join(path)).map_err(|error| error.to_string())?;
    }
    let (same, different) =
        super::discover_analyzable_rust_corpus_for_changed_paths(&root, &config, &changed)?;
    assert!(
        !different,
        "both views exclude the remaining convention-only source"
    );
    assert_eq!(same.analyzable, selected.analyzable);
    assert!(
        same.naming_only_skips.is_empty(),
        "fresh guidance still recognizes vendor context"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn payload_census_distinguishes_absent_owner_from_disappeared_corpus() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-census-absent-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    assert!(
        !root.exists(),
        "missing-file control must start with an absent fixture"
    );
    let missing = PathBuf::from("missing.rs");
    let absent_owner =
        super::corpus_payload_size_for_paths(&root, Vec::new(), std::slice::from_ref(&missing))?;
    assert_eq!(absent_owner.file_count, 0);
    assert_eq!(absent_owner.total_bytes, 0);
    // Even when the diff names it, a file already observed by discovery
    // cannot vanish silently from the admitted workspace denominator.
    let error = super::corpus_payload_size_for_paths(&root, vec![missing.clone()], &[missing])
        .err()
        .ok_or("a disappeared discovered file must fail closed")?;
    assert!(error.starts_with("stat missing.rs failed:"));
    Ok(())
}

#[test]
fn payload_census_observes_cancellation_before_metadata() -> Result<(), String> {
    let token = crate::analysis::cancellation::AnalysisCancellationToken::new();
    assert!(token.cancel(crate::analysis::cancellation::AnalysisAbortKind::Cancelled));
    let error = crate::analysis::cancellation::with_token(&token, || {
        super::corpus_payload_size_for_paths(
            Path::new("unused-cancelled-root"),
            vec![PathBuf::from("missing.rs")],
            &[],
        )
    })
    .err()
    .ok_or("cancelled census must not complete")?;
    assert!(
        crate::analysis::cancellation::is_cancellation_error(&error),
        "metadata failure must not replace cancellation: {error}"
    );
    Ok(())
}

#[test]
fn payload_census_matches_handwritten_and_stronger_exclusion_policy() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-census-handwritten-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    for (path, text) in [
        ("src/plain.rs", "pub fn plain() -> i32 { 1 }\n"),
        ("src/schema.rs", "pub fn handwritten() -> i32 { 2 }\n"),
        (
            "src/header.rs",
            "// @generated\npub fn generated() -> i32 { 3 }\n",
        ),
        ("src/explicit.rs", "pub fn explicit() -> i32 { 4 }\n"),
        ("deps/external/lib.rs", "pub fn vendored() -> i32 { 5 }\n"),
        ("deps/external/.cargo-checksum.json", "{}"),
    ] {
        let path = root.join(path);
        let parent = path.parent().ok_or("fixture source lacks a parent")?;
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        std::fs::write(path, text).map_err(|err| err.to_string())?;
    }
    let check = |config: &RiprConfig, expected: &[&str]| -> Result<(), String> {
        let corpus = super::discover_analyzable_rust_corpus(&root, config)?;
        assert_eq!(corpus.analyzable, paths(expected));
        let census = super::analyzable_corpus_payload_size(&root, config, &[])?;
        assert_eq!(census.file_count, expected.len());
        let expected_bytes = expected.iter().try_fold(0u64, |sum, path| {
            std::fs::metadata(root.join(path))
                .map(|metadata| sum + metadata.len())
                .map_err(|err| err.to_string())
        })?;
        assert_eq!(census.total_bytes, expected_bytes);
        Ok(())
    };
    let explicit = "[languages.rust]\ngenerated_file_patterns = ['src/explicit.rs']\n";
    std::fs::write(root.join("ripr.toml"), explicit).map_err(|err| err.to_string())?;
    let default = crate::config::load_for_root(&root)?;
    check(&default, &["src/plain.rs"])?;
    std::fs::write(root.join("ripr.toml"), format!("{explicit}handwritten_files = ['src/schema.rs', 'src/header.rs', 'src/explicit.rs', 'deps/external/lib.rs']\n")).map_err(|err| err.to_string())?;
    let handwritten = crate::config::load_for_root(&root)?;
    check(&handwritten, &["src/plain.rs", "src/schema.rs"])?;
    // Reloading/removing an opt-in changes the census as it changes the
    // canonical corpus; stronger header, pattern and vendor signals win.
    check(&default, &["src/plain.rs"])?;
    std::fs::write(
        root.join("src/schema.rs"),
        "pub fn handwritten() -> i32 { 123456 }\n",
    )
    .map_err(|err| err.to_string())?;
    check(&handwritten, &["src/plain.rs", "src/schema.rs"])?;
    std::fs::write(root.join(".cargo-checksum.json"), "{}").map_err(|err| err.to_string())?;
    check(&handwritten, &[])?;
    // Owner attribution still consumes changed excluded paths. They are
    // counted by admission even when the canonical inventory is empty.
    let owners =
        super::analyzable_corpus_payload_size(&root, &handwritten, &paths(&["src/header.rs"]))?;
    assert_eq!(owners.file_count, 1);
    assert_eq!(
        owners.total_bytes,
        std::fs::metadata(root.join("src/header.rs"))
            .map_err(|err| err.to_string())?
            .len()
    );
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

#[test]
fn partition_drops_conventional_generated_rust_and_keeps_near_misses() {
    let corpus = partition_analyzable_rust_corpus(
        Path::new("/tmp/unused-root"),
        paths(&[
            "src/lib.rs",
            "src/bindings.rs",
            "src/schema.rs",
            "src/bind.rs",
            "src/ffi.rs",
            "src/gen/model.rs",
            "src/out_of_band.rs",
        ]),
        &RiprConfig::default(),
    );
    let analyzable: Vec<String> = corpus.analyzable.iter().map(|p| portable(p)).collect();
    let skipped: Vec<String> = corpus
        .skipped_generated
        .iter()
        .map(|p| portable(p))
        .collect();
    assert_eq!(
        analyzable,
        vec![
            "src/lib.rs".to_string(),
            "src/bind.rs".to_string(),
            "src/ffi.rs".to_string(),
            "src/out_of_band.rs".to_string()
        ]
    );
    assert_eq!(
        skipped,
        vec![
            "src/bindings.rs".to_string(),
            "src/schema.rs".to_string(),
            "src/gen/model.rs".to_string()
        ]
    );
}

#[test]
fn partition_applies_configured_generated_file_patterns() -> Result<(), String> {
    let config = crate::config::tests_only_parse(
        "[languages.rust]\ngenerated_file_patterns = [\"src/ffi.rs\"]\n",
    )
    .map_err(|error| format!("fixture config parses: {error}"))?;
    let corpus = partition_analyzable_rust_corpus(
        Path::new("/tmp/unused-root"),
        paths(&["src/lib.rs", "src/ffi.rs"]),
        &config,
    );
    assert_eq!(
        corpus
            .analyzable
            .iter()
            .map(|p| portable(p))
            .collect::<Vec<_>>(),
        vec!["src/lib.rs".to_string()]
    );
    assert_eq!(
        corpus
            .skipped_generated
            .iter()
            .map(|p| portable(p))
            .collect::<Vec<_>>(),
        vec!["src/ffi.rs".to_string()]
    );
    Ok(())
}
#[test]
fn tolerant_corpus_matches_strict_when_nothing_is_unreadable() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-tolerant-corpus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\n")
        .map_err(|error| error.to_string())?;
    let config = RiprConfig::default();
    let strict = super::discover_analyzable_rust_corpus(&root, &config)?;
    let tolerant = super::discover_analyzable_rust_corpus_tolerating_unreadable(&root, &config)?;
    let changed = super::discover_analyzable_rust_corpus_for_changed_paths_tolerating_unreadable(
        &root,
        &config,
        &paths(&["src/lib.rs"]),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(tolerant, strict);
    assert!(tolerant.unreadable_paths.is_empty());
    assert_eq!(tolerant.analyzable, paths(&["src/lib.rs"]));
    assert!(changed.0.unreadable_paths.is_empty());
    Ok(())
}

#[test]
fn tolerant_corpus_keeps_an_unreadable_root_an_error() {
    let root = std::env::temp_dir().join(format!("ripr-tolerant-noroot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let config = RiprConfig::default();
    let refused =
        super::discover_analyzable_rust_corpus_tolerating_unreadable(&root, &config).err();
    assert!(refused.is_some(), "an absent root must stay an error");
}
