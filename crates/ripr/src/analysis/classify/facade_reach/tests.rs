#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::facade_reach"))]
use super::*;

fn path(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn covers(source: &str, owner: &[&str]) -> bool {
    root_pub_use_trees(source)
        .iter()
        .any(|tree| use_tree_covers(tree, "inner", &path(owner)))
}

#[test]
fn whole_crate_reexports_cover_any_owner() {
    for source in [
        "pub use inner::*;",
        "pub use inner as other;",
        "pub use ::inner::*;",
        "mod x {}\npub use inner;\n",
        "pub use inner::{self};",
        "pub use {inner::*, other::A};",
    ] {
        assert!(covers(source, &["sub", "f"]), "{source}");
    }
}

#[test]
fn paths_must_be_a_prefix_of_the_owners_path() {
    assert!(covers("pub use inner::{Ext, f};", &["f"]));
    assert!(covers("pub use inner::f;", &["f"]));
    assert!(covers("pub use inner::sub::*;", &["sub", "f"]));
    assert!(covers("pub use inner::sub::f;", &["sub", "f"]));
    assert!(covers("pub use inner::sub;", &["sub", "f"]));
    assert!(covers("pub use inner::sub::{x, *};", &["sub", "f"]));
    assert!(covers("pub use inner::sub::{self};", &["sub", "f"]));
    assert!(covers("pub use inner::sub::Ty as T;", &["sub", "Ty"]));
    assert!(!covers("pub use inner::{Other};", &["f"]));
    assert!(!covers("pub use inner::Other;", &["f"]));
    assert!(!covers("pub use inner::sub::Other;", &["sub", "f"]));
    assert!(!covers("pub use inner::sub::*;", &["f"]));
    assert!(!covers("pub use inner::other::*;", &["sub", "f"]));
    assert!(!covers("pub use inner::{Other, nested::{g}};", &["f"]));
    // Below the type is not the method: `Ty::*`, `Ty::Variant`.
    assert!(covers("pub use inner::Ty;", &["Ty"]));
    assert!(!covers("pub use inner::Ty::*;", &["Ty"]));
    assert!(!covers("pub use inner::Ty::Variant;", &["Ty"]));
}

#[test]
fn only_crate_root_unconditional_public_uses_count() {
    for source in [
        "pub(crate) use inner::*;",
        "use inner::*;",
        "pub use inner_extra::*;",
        "pub use other::inner::*;",
        "#[cfg(feature = \"x\")]\npub use inner::*;",
        "#[cfg_attr(unix, allow(unused))]\npub use inner::*;",
        "mod x { pub use inner::*; }",
        "fn f() { pub use inner::*; }",
        "macro_rules! m { () => { pub use inner::*; } }",
        "m! { pub use inner::*; }",
        "impl X { }\n}\npub use inner::*;",
        "mod x { \npub use inner::*;",
    ] {
        assert!(!covers(source, &["f"]), "{source}");
    }
    // Text around a valid `pub use` is never part of its tree.
    for source in [
        "pub use other::X; const A: [u8; 2] = [1, 2];\n",
        "pub use inner::{Other};\n#[cfg(feature = \"x\")]\nfn f() {}\n",
        "pub use other::X\n#[cfg(feature = \"x\")]\npub use inner::*;\n",
        "pub use other::X; // pub use inner::*;\n",
    ] {
        assert!(!covers(source, &["f"]), "{source}");
    }
    assert!(covers("#[doc(hidden)]\npub use inner::*;", &["f"]));
    assert!(covers("mod x { }\nfn f() {}\npub use inner::*;", &["f"]));
}

#[test]
fn facade_tests_tie_by_owner_name_type_or_glob() {
    assert!(globs_root("use facade::*;", "facade"));
    assert!(globs_root("use facade::{Ext, *};", "facade"));
    assert!(!globs_root("use facade::{Ext};", "facade"));
    assert!(!globs_root("use other_facade::*;", "facade"));
    assert!(contains_word("facade::bump_counter(1)", "bump_counter"));
    assert!(!contains_word("facade::bump_counter_x(1)", "bump_counter"));
    assert!(!contains_word("facade::VERSION", "bump_counter"));
}

#[test]
fn pub_items_need_pub_attribute_free_declarations() {
    assert!(declares_pub_item(
        "#[derive(Debug)]\npub struct T {}",
        "struct",
        "T"
    ));
    assert!(!declares_pub_item(
        "#[cfg(x)]\npub struct T {}",
        "struct",
        "T"
    ));
    assert!(!declares_pub_item("pub(crate) struct T {}", "struct", "T"));
    assert!(!declares_pub_item("pub (crate) struct T {}", "struct", "T"));
    assert!(!declares_pub_item("pub struct Tx {}", "struct", "T"));
    assert!(declares_pub_item("pub mod a;", "mod", "a"));
    assert!(!declares_pub_item("mod a;", "mod", "a"));
}
