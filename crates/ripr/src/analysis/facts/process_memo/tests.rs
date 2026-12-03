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

#[test]
fn bytes_that_differ_from_the_decoded_text_are_never_remembered() {
    let memo = ProcessFactMemo::new();
    let path = Path::new("src/lib.rs");
    // A BOM is stripped from the decoded source, so the bytes differ.
    memo.remember(
        path,
        b"\xEF\xBB\xBFpub fn a() {}\n",
        &facts("src/lib.rs", "pub fn a() {}\n"),
    );
    // Facts produced for another path are not remembered either.
    memo.remember(
        path,
        b"pub fn a() {}\n",
        &facts("src/other.rs", "pub fn a() {}\n"),
    );

    assert_eq!(memo.len(), 0);
    assert_eq!(memo.lookup(path, b"pub fn a() {}\n"), None);
    assert_eq!(memo.lookup(path, b"\xEF\xBB\xBFpub fn a() {}\n"), None);
}
