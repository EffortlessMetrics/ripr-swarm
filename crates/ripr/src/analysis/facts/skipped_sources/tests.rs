use super::{SkippedIdentity, cache_identity, skipped_rust_sources};
use crate::analysis::facts::model::RustIndex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CALLER: &str = "pub fn label() { needle_fn(); }\n";

fn scratch(label: &str) -> Result<PathBuf, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-skipped-sources-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    Ok(root)
}

fn write(root: &Path, name: &str, text: &str) -> Result<(), String> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn names_needle(root: &Path) -> Result<bool, String> {
    let sources = skipped_rust_sources(&RustIndex::default(), root)
        .ok_or_else(|| "the walk reported doubt".to_string())?;
    Ok(sources
        .iter()
        .any(|source| source.text.contains("needle_fn")))
}

/// A root-level `fixtures/` corpus is not read under its own name, and is
/// read once a directory link leads to it, whichever of the two names the
/// listing gives first and however deep below the link the file lies.
#[test]
fn linked_directory_is_read_under_the_name_a_mod_can_mount() -> Result<(), String> {
    let root = scratch("dir-link")?;
    write(&root, "fixtures/mod.rs", CALLER)?;
    assert!(!names_needle(&root)?);
    write(&root, "zzz/deep/fixtures/mod.rs", "")?;
    for (link, target) in [
        ("src/fixtures", "fixtures"),
        ("tests/fixtures", "fixtures"),
        ("a/src/fixtures", "fixtures"),
        // A caller deeper below the linked directory.
        ("src/a", "aaa"),
        ("src/z", "aaa"),
        ("src/m", "zzz"),
    ] {
        write(&root, "aaa/deep/fixtures/mod.rs", CALLER)?;
        write(&root, "zzz/deep/fixtures/mod.rs", CALLER)?;
        if let Some(parent) = root.join(link).parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::os::unix::fs::symlink(root.join(target), root.join(link))
            .map_err(|e| e.to_string())?;
        assert!(names_needle(&root)?, "{link}");
        std::fs::remove_file(root.join(link)).map_err(|e| e.to_string())?;
        std::fs::remove_dir_all(root.join("aaa")).map_err(|e| e.to_string())?;
        std::fs::remove_dir_all(root.join("zzz")).map_err(|e| e.to_string())?;
    }
    // A link that lies inside its own target: the target is always
    // listed before the link is found, so a walk that entered each
    // directory once would miss the caller in every listing order.
    std::os::unix::fs::symlink(".", root.join("fixtures/own")).map_err(|e| e.to_string())?;
    let sources = skipped_rust_sources(&RustIndex::default(), &root)
        .ok_or_else(|| "the walk reported doubt".to_string())?;
    assert_eq!(sources.len(), 1, "one file under two names is one text");
    assert!(names_needle(&root)?);
    std::fs::remove_file(root.join("fixtures/own")).map_err(|e| e.to_string())?;
    assert!(!names_needle(&root)?);
    // A link back to the root from inside a skipped directory ends.
    std::fs::create_dir_all(root.join("src/fixtures")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&root, root.join("src/fixtures/up")).map_err(|e| e.to_string())?;
    assert!(names_needle(&root)?);
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

/// Discovery takes neither a file link nor an upper-case extension, so
/// both are read; an ordinary unindexed file is not, and neither is a
/// link that only renames an indexed file.
#[test]
fn linked_and_oddly_spelled_sources_are_read() -> Result<(), String> {
    let root = scratch("file-link")?;
    write(&root, "src/orphan.rs", CALLER)?;
    assert!(!names_needle(&root)?);
    write(&root, "corpus/caller.rs", CALLER)?;
    assert!(!names_needle(&root)?);
    std::os::unix::fs::symlink(root.join("corpus/caller.rs"), root.join("src/linked.rs"))
        .map_err(|e| e.to_string())?;
    assert!(names_needle(&root)?);
    std::fs::remove_file(root.join("src/linked.rs")).map_err(|e| e.to_string())?;
    assert!(!names_needle(&root)?);
    write(&root, "src/made.RS", CALLER)?;
    assert!(names_needle(&root)?);
    std::fs::remove_file(root.join("src/made.RS")).map_err(|e| e.to_string())?;

    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from("src/orphan.rs"), Default::default(), false);
    std::os::unix::fs::symlink(root.join("src/orphan.rs"), root.join("src/alias.rs"))
        .map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(root.join("src"), root.join("mirror")).map_err(|e| e.to_string())?;
    let sources =
        skipped_rust_sources(&index, &root).ok_or_else(|| "the walk reported doubt".to_string())?;
    assert!(sources.is_empty(), "{}", sources.len());
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

/// The key walk has no index, so it also reads a link's second name for an
/// indexed file. That must not become doubt the analysis walk does not have,
/// and past its own bound it is doubt, not a constant identity.
#[test]
fn key_walk_reads_linked_indexed_text_without_doubting() -> Result<(), String> {
    let root = scratch("key-bound")?;
    write(&root, "big/huge.rs", "")?;
    let sized = |bytes: u64| {
        std::fs::File::options()
            .write(true)
            .open(root.join("big/huge.rs"))
            .and_then(|file| file.set_len(bytes))
            .map_err(|e| e.to_string())
    };
    sized(super::SKIPPED_TEXT_LIMIT + 1)?;
    std::os::unix::fs::symlink(root.join("big"), root.join("src/mirror"))
        .map_err(|e| e.to_string())?;
    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from("big/huge.rs"), Default::default(), false);
    let analysis =
        skipped_rust_sources(&index, &root).ok_or_else(|| "the walk reported doubt".to_string())?;
    assert!(analysis.is_empty());
    assert!(matches!(
        cache_identity(&root, &Default::default()),
        SkippedIdentity::Digests(_)
    ));
    // Both walks have room: the reading follows a skipped source's text.
    write(&root, "src/generated.rs", CALLER)?;
    let shared_reading = || -> Result<Option<bool>, String> {
        let mut index = RustIndex::default();
        index.insert_file(PathBuf::from("big/huge.rs"), Default::default(), false);
        Ok(super::shared(&index, &root)
            .map(|sources| sources.iter().any(|s| s.text.contains("needle_fn"))))
    };
    assert_eq!(shared_reading()?, Some(true));
    // Past the key's bound the analysis walk alone would still read the
    // skipped source, but the key no longer follows its text, so the reading
    // must not either.
    sized(super::KEY_TEXT_LIMIT + 1)?;
    assert!(skipped_rust_sources(&index, &root).is_some_and(|s| !s.is_empty()));
    let overflow = cache_identity(&root, &Default::default());
    assert_eq!(overflow, SkippedIdentity::Doubt("overflow".to_string()));
    assert_eq!(shared_reading()?, None);
    write(&root, "src/generated.rs", "pub fn label() {}\n")?;
    assert_eq!(cache_identity(&root, &Default::default()), overflow);
    assert_eq!(shared_reading()?, None);
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

/// The reverse: the analysis walk is past its bound and the key walk is not,
/// so the key keeps following the skipped text.
#[test]
fn analysis_only_doubt_still_moves_the_key_with_the_skipped_text() -> Result<(), String> {
    let root = scratch("analysis-bound")?;
    write(&root, "src/generated.rs", CALLER)?;
    write(&root, "src/generated_big.rs", "")?;
    std::fs::File::options()
        .write(true)
        .open(root.join("src/generated_big.rs"))
        .and_then(|file| file.set_len(super::SKIPPED_TEXT_LIMIT + 1))
        .map_err(|e| e.to_string())?;
    assert!(super::shared(&RustIndex::default(), &root).is_none());
    let before = cache_identity(&root, &Default::default());
    assert!(matches!(before, SkippedIdentity::Digests(_)));
    write(&root, "src/generated.rs", "pub fn label() {}\n")?;
    assert_ne!(cache_identity(&root, &Default::default()), before);
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

/// A path permission hides is named in a reusable identity beside the rest,
/// the reading is in doubt, and the key moves once the path can be read. An
/// error other than permission, on a directory or a file, is never reusable.
#[test]
fn denied_paths_are_named_and_other_read_errors_are_unknown() -> Result<(), String> {
    use std::io::ErrorKind;
    let root = scratch("denied")?;
    write(&root, "src/generated.rs", CALLER)?;
    write(&root, "data/pg/keep", "")?;
    let identity = || cache_identity(&root, &Default::default());
    let readable = identity();
    assert!(matches!(readable, SkippedIdentity::Digests(_)));
    for denied in ["data/pg", "src/generated.rs"] {
        let _fault = super::faults::error(root.join(denied), ErrorKind::PermissionDenied);
        let SkippedIdentity::Doubt(doubt) = identity() else {
            return Err(format!("{denied}: {:?}", identity()));
        };
        assert!(doubt.contains(&format!("denied:{denied}")), "{doubt}");
        assert!(super::shared(&RustIndex::default(), &root).is_none());
    }
    assert_eq!(identity(), readable);
    for failing in ["data/pg", "src/generated.rs"] {
        let _fault = super::faults::error(root.join(failing), ErrorKind::Other);
        assert_eq!(identity(), SkippedIdentity::Unknown, "{failing}");
        assert!(super::shared(&RustIndex::default(), &root).is_none());
    }
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

/// The same on a real mode. Root reads everything, so there is nothing to
/// see when the mode does not take.
#[test]
fn a_directory_without_read_permission_is_a_stable_identity() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("mode")?;
    write(&root, "data/pg/keep", "")?;
    let mode = |bits: u32| {
        std::fs::set_permissions(root.join("data/pg"), std::fs::Permissions::from_mode(bits))
            .map_err(|e| e.to_string())
    };
    mode(0o000)?;
    if std::fs::read_dir(root.join("data/pg")).is_err() {
        assert_eq!(
            cache_identity(&root, &Default::default()),
            SkippedIdentity::Doubt("denied:data/pg".to_string())
        );
    }
    mode(0o700)?;
    assert_eq!(
        cache_identity(&root, &Default::default()),
        SkippedIdentity::Empty
    );
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}
