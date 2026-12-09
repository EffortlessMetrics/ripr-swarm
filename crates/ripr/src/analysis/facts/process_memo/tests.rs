#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::*;

fn facts(path: &str, source: &str) -> FileFacts {
    FileFacts {
        path: PathBuf::from(path),
        source: Arc::from(source),
        ..FileFacts::default()
    }
}

#[test]
fn hit_requires_the_exact_remembered_bytes() {
    let memo = ProcessFactMemo::new();
    let path = Path::new("src/lib.rs");
    let remembered = facts("src/lib.rs", "pub fn a() {}\n");
    memo.remember(path, b"pub fn a() {}\n", &remembered);

    assert_eq!(memo.lookup(path, b"pub fn a() {}\n"), Some(remembered));
    assert_eq!(memo.lookup(path, b"pub fn b() {}\n"), None);
    assert_eq!(
        memo.lookup(Path::new("src/other.rs"), b"pub fn a() {}\n"),
        None
    );
}

#[test]
fn a_new_version_replaces_the_old_one() {
    let memo = ProcessFactMemo::new();
    let path = Path::new("src/lib.rs");
    memo.remember(
        path,
        b"pub fn a() {}\n",
        &facts("src/lib.rs", "pub fn a() {}\n"),
    );
    let second = facts("src/lib.rs", "pub fn a() { 1; }\n");
    memo.remember(path, b"pub fn a() { 1; }\n", &second);

    assert_eq!(memo.len(), 1);
    assert_eq!(memo.lookup(path, b"pub fn a() {}\n"), None);
    assert_eq!(memo.lookup(path, b"pub fn a() { 1; }\n"), Some(second));
}

/// #14230: the index reads a leading BOM away and `\r\n` as `\n`, so bytes
/// whose reading is the facts' source are remembered and served.
#[test]
fn bom_and_crlf_bytes_are_served_by_their_reading() {
    let memo = ProcessFactMemo::new();
    let bom = Path::new("src/bom.rs");
    let bom_facts = facts("src/bom.rs", "pub fn a() {}\n");
    memo.remember(bom, b"\xEF\xBB\xBFpub fn a() {}\n", &bom_facts);
    let crlf = Path::new("src/crlf.rs");
    let crlf_facts = facts("src/crlf.rs", "pub fn b() {\n    1\n}\n");
    memo.remember(crlf, b"pub fn b() {\r\n    1\r\n}\r\n", &crlf_facts);

    assert_eq!(memo.len(), 2);
    assert_eq!(
        memo.lookup(bom, b"\xEF\xBB\xBFpub fn a() {}\n"),
        Some(bom_facts.clone())
    );
    // The LF bytes read the same, so they are the same file to the index.
    assert_eq!(memo.lookup(bom, b"pub fn a() {}\n"), Some(bom_facts));
    assert_eq!(
        memo.lookup(crlf, b"pub fn b() {\r\n    1\r\n}\r\n"),
        Some(crlf_facts)
    );
}

#[test]
fn bytes_whose_reading_differs_are_never_remembered() {
    let memo = ProcessFactMemo::new();
    let path = Path::new("src/lib.rs");
    // Not UTF-8: two different invalid runs decode to the same text.
    memo.remember(
        path,
        b"// \xFF\npub fn a() {}\n",
        &facts("src/lib.rs", "// \u{fffd}\npub fn a() {}\n"),
    );
    // Facts produced for another path are not remembered.
    memo.remember(
        path,
        b"pub fn a() {}\n",
        &facts("src/other.rs", "pub fn a() {}\n"),
    );
    // Changed content: a lone `\r` is kept, so it is not the LF text.
    memo.remember(
        path,
        b"pub fn a() {}\r",
        &facts("src/lib.rs", "pub fn a() {}\n"),
    );

    assert_eq!(memo.len(), 0);
    assert_eq!(memo.lookup(path, b"// \xFE\npub fn a() {}\n"), None);
    assert_eq!(memo.lookup(path, b"pub fn a() {}\n"), None);
}
