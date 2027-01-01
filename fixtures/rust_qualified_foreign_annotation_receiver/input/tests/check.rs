#[test]
fn test_basic() {
    let q: &std::path::Path = std::path::Path::new("abc/def");
    assert!(q.starts_with("abc"));
}
