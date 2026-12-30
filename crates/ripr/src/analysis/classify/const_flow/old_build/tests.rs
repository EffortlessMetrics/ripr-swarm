use super::*;

fn given(source: &str) -> Option<BTreeSet<Route>> {
    routes(source)
}

#[test]
fn a_use_tree_gives_each_leaf_and_no_test_only_name() {
    let source = "pub use a::{b, c as d, e::{self, *}, _x as _};\nuse std::fmt::*;\n#[cfg(test)]\nmod tests { use super::*; }\n";
    let names: Vec<String> = given(source)
        .into_iter()
        .flatten()
        .map(|route| route.name)
        .collect();
    assert_eq!(names, ["*", "*", "b", "d", "e"]);
}

#[test]
fn a_body_or_visibility_edit_changes_no_route() {
    assert_eq!(
        given("mod m;\nfn f() { 1 }\nuse a::{b, c};\n"),
        given("#[doc(hidden)]\npub mod m;\nfn f() { use x::y; 2 }\nuse a::c;\nuse a::b;\n")
    );
    assert_ne!(given("mod m;\n"), given("#[path = \"n.rs\"]\nmod m;\n"));
}

#[test]
fn a_library_starts_where_its_manifest_says() {
    let package = "[package]\nname = \"fx\"\n";
    let root = |rest: &str| super::library_root(&format!("{package}{rest}"));
    let default = Some("src/lib.rs".to_string());
    assert_eq!(root(""), default);
    assert_eq!(root("[lib]\nname = \"fx\"\n"), default);
    assert_eq!(
        root("[lib]\npath = \"src/old.rs\"\n"),
        Some("src/old.rs".to_string())
    );
    // A manifest the diff adds was empty before, and a workspace has none.
    assert_eq!(super::library_root(""), None);
    assert_eq!(
        super::library_root("[workspace]\nmembers = [\"a\"]\n"),
        None
    );
}

#[test]
fn the_old_file_gets_the_new_tests() {
    let old = "mod m {\n    fn f() {}\n    #[test]\n    fn t() { 1 }\n}\n#[test]\nfn u() {}\n";
    let new = "mod m {\n    #[test]\n    fn t() { 2 }\n    #[test]\n    fn v() {}\n}\nmod n {\n    #[test]\n    fn w() {}\n}\n";
    assert_eq!(
        with_tests_of(old, new).as_deref(),
        Some(
            "mod m {\n    fn f() {}\n    \n\n#[test]\n    fn t() { 2 }\n\n#[test]\n    fn v() {}\n}\n\n"
        )
    );
    let old = "use a::f;\n#[cfg(test)]\nmod tests { fn old() {} }\nfn g() {}\n";
    let new = "use b::f;\nfn g() {}\n#[cfg(test)]\nmod tests { fn new() {} }\n";
    assert_eq!(
        with_tests_of(old, new).as_deref(),
        Some("use a::f;\n\nfn g() {}\n\n#[cfg(test)]\nmod tests { fn new() {} }\n")
    );
}
