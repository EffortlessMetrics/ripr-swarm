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
fn a_moved_cargo_lib_path_counts_as_a_redirect() {
    assert!(super::cargo_lib_root_moved(
        "[lib]\npath = \"src/old.rs\"\n",
        "[lib]\npath = \"src/lib.rs\"\n"
    ));
    assert!(!super::cargo_lib_root_moved(
        "[lib]\npath = \"src/lib.rs\"\n",
        "[lib]\npath = \"src/lib.rs\"\n"
    ));
    assert!(super::cargo_lib_root_moved(
        "[lib]\nname = \"fx\"\ncrate-type = [\"rlib\"]\npath = \"src/old.rs\"\n",
        "[lib]\nname = \"fx\"\ncrate-type = [\"rlib\"]\npath = \"src/lib.rs\"\n"
    ));
    let package = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n";
    assert!(!super::cargo_lib_root_moved(
        &format!("{package}[lib]\npath = \"src/lib.rs\"\n"),
        &format!("{package}[lib]\npath = \"src/lib.rs\" # still default\n"),
    ));
    assert!(!super::cargo_lib_root_moved(
        &format!("{package}[lib]\npath = \"src/lib.rs\"\n"),
        &format!("{package}[lib]\nname = \"fx\"\n"),
    ));
    assert!(!super::cargo_lib_root_moved(
        "",
        &format!("{package}[lib]\npath = \"src/lib.rs\"\n"),
    ));
    assert!(!super::cargo_lib_root_moved(
        "",
        &format!("{package}[workspace]\nmembers = [\"fx\"]\n",),
    ));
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
