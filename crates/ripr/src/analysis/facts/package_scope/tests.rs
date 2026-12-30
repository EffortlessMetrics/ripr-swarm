#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

fn declared(source: &str) -> Option<Vec<String>> {
    let mut names = BTreeSet::new();
    collect_declared(source, &mut names).then(|| names.into_iter().collect())
}

#[test]
fn declared_names_are_read_from_the_text() {
    let names = |list: &[&str]| Some(list.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    assert_eq!(
        declared("pub(crate) const fn run() {}"),
        names(&["fn", "run"])
    );
    // The raw name reads as the keyword it is spelled like, so the word after it
    // counts too. A name too many only leaves a call unread.
    assert_eq!(
        declared("fn r#type() { call(); }"),
        names(&["call", "r", "type"])
    );
    assert_eq!(
        declared("use a::b as c; macro_rules! d {}"),
        names(&["c", "d"])
    );
    assert_eq!(declared("struct S<T>(T); enum E { A }"), names(&["E", "S"]));
}

#[test]
fn a_macro_under_a_standard_name_refuses_the_file() {
    assert_eq!(declared("macro_rules! vec { () => {} }"), None);
}

#[test]
fn a_macro_that_declares_a_given_name_refuses_the_file() {
    for source in [
        "macro_rules! make { ($n:ident) => { pub fn $n() {} } } make!(run);",
        "macro_rules! make { ($n:ident) => { struct $n; } }",
        "paste! { fn [<get_ $n>]() {} }",
        "quote! { pub fn #name() {} }",
        "quote! { pub fn # name() {} }",
        "include!(\"generated.rs\");",
    ] {
        assert_eq!(declared(source), None, "{source}");
    }
    assert!(declared("macro_rules! id { ($e:expr) => { $e } }").is_some());
}

#[test]
fn a_package_is_held_only_without_a_file_left_out() {
    let scope = PackageScope::new(
        Path::new("."),
        vec![
            PathBuf::from("crates/b/src/lib.rs"),
            PathBuf::from("examples/x.rs"),
        ],
    );
    assert!(scope.holds_package_of(Path::new("crates/a/src/lib.rs")));
    assert!(!scope.holds_package_of(Path::new("crates/b/tests/it.rs")));
    assert!(!scope.holds_package_of(Path::new("src/lib.rs")));
    assert!(!scope.holds_package_of(Path::new("build.rs")));
}

#[test]
fn a_file_that_cannot_be_read_may_declare_anything() {
    let scope = PackageScope::new(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        vec![PathBuf::from("no/such/src/lib.rs")],
    );
    assert!(scope.may_declare("anything"));
}
