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
    sized(super::KEY_TEXT_LIMIT + 1)?;
    assert_eq!(
        cache_identity(&root, &Default::default()),
        SkippedIdentity::Unknown
    );
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}
