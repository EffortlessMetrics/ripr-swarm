#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::*;

#[test]
fn only_a_sole_call_spelled_through_the_crate_name_binds() {
    let call = |text: &str| sole_crate_qualified_call(text, "wscore", "discount");
    assert_eq!(call("wscore::discount(price)"), Some(16));
    assert_eq!(call("    wscore::discount(price)"), Some(20));
    let nested = |text: &str| sole_crate_qualified_call(text, "wscore::pricing", "discount");
    assert_eq!(nested("wscore::pricing::discount(p)"), Some(25));
    assert_eq!(nested("wscore::discount(p)"), None);
    assert_eq!(nested("wscore::other::discount(p)"), None);
    assert_eq!(nested("app::wscore::pricing::discount(p)"), None);
    assert_eq!(nested("pricing::discount(p)"), None);
    for (label, text) in [
        ("bare", "discount(price)"),
        ("method", "x.discount(price)"),
        ("other crate", "legacy::discount(price)"),
        ("longer path", "app::wscore::discount(price)"),
        ("leading colons", "::wscore::discount(price)"),
        ("prefixed name", "xwscore::discount(price)"),
        ("generic argument", "Vec<wscore::discount(price)"),
        ("two calls", "wscore::discount(a) + wscore::discount(b)"),
        ("not called", "wscore::discount"),
        ("longer callee", "wscore::discounted(price)"),
    ] {
        assert_eq!(call(text), None, "{label}");
    }
}

#[test]
fn a_module_named_like_the_crate_is_seen_but_a_longer_name_is_not() {
    let named = |source: &str| {
        source
            .match_indices("wscore")
            .any(|(at, _)| names_a_module(source, at, "wscore".len()))
    };
    assert!(named("mod wscore {}"));
    assert!(named("pub mod wscore;"));
    assert!(!named("mod wscore_ext {}"));
    assert!(!named("let wscore = 1;"));
    assert!(!named("module wscore"));
}

#[test]
fn only_one_plain_top_level_use_by_name_imports_the_callee() {
    let imports = |source: &str| file_imports_only_by_name(source, "wscore", &[], "discount");
    let nested = |source: &str| {
        file_imports_only_by_name(source, "wscore", &["pricing".to_string()], "discount")
    };
    let call = "pub fn checkout(p: u32) -> u32 { discount(p) }\n";
    for source in [
        "use wscore::discount;\n",
        "use wscore::{discount, other};\n",
        "use wscore::{self, discount};\n",
        "use wscore::{\n    other,\n    discount,\n};\n",
        "use wscore::other;\nuse wscore::discount;\n",
        "use wscore::{discount, other::thing};\n",
        "use wscore::{discount, x as y};\nuse wscore::more::{a, b};\n",
        "struct Rates {\n    discount: u32,\n}\nuse wscore::discount;\n",
    ] {
        assert!(imports(&format!("{source}{call}")), "{source}");
    }
    for source in [
        "use wscore::pricing::discount;\n",
        "use wscore::pricing::{discount, other};\n",
    ] {
        assert!(nested(&format!("{source}{call}")), "{source}");
    }
    for source in [
        "use wscore::discount;\n",
        "use wscore::other::discount;\n",
        "use wscore::pricing::deeper::discount;\n",
        "use wscore::{pricing::discount};\n",
        "use wscore::pricing::discount as d;\n",
    ] {
        assert!(!nested(&format!("{source}{call}")), "{source}");
    }
    for (label, source) in [
        ("none", String::new()),
        ("glob", "use wscore::*;\n".to_string()),
        ("alias", "use wscore::discount as d;\n".to_string()),
        (
            "aliased in list",
            "use wscore::{discount as d};\n".to_string(),
        ),
        ("other crate", "use legacy::discount;\n".to_string()),
        ("submodule", "use wscore::pricing::discount;\n".to_string()),
        (
            "rebind in the group",
            "use wscore::{discount, inner as wscore};\n".to_string(),
        ),
        (
            "rebind by alias",
            "use legacy as wscore;\nuse wscore::discount;\n".to_string(),
        ),
        (
            "rebind by path",
            "use crate::shim::wscore;\nuse wscore::discount;\n".to_string(),
        ),
        (
            "rebind by self path",
            "use self::wscore;\nuse wscore::discount;\n".to_string(),
        ),
        (
            "rebind by renamed sibling",
            "use wscore::inner as wscore;\nuse wscore::discount;\n".to_string(),
        ),
        (
            "glob beside",
            "use other::*;\nuse wscore::discount;\n".to_string(),
        ),
        (
            "struct of the crate name",
            "struct wscore;\nuse wscore::discount;\n".to_string(),
        ),
        ("leading colons", "use ::wscore::discount;\n".to_string()),
        ("visible", "pub use wscore::discount;\n".to_string()),
        ("cfg", "#[cfg(test)]\nuse wscore::discount;\n".to_string()),
        (
            "twice",
            "use wscore::discount;\nuse legacy::discount;\n".to_string(),
        ),
        (
            "inside a function",
            "fn f() {\n    use wscore::discount;\n}\n".to_string(),
        ),
        (
            "inside a module",
            "mod m {\n    use wscore::discount;\n}\n".to_string(),
        ),
        (
            "local function",
            "use wscore::discount;\nfn discount() {}\n".to_string(),
        ),
        (
            "local binding",
            "use wscore::discount;\nfn f() { let discount = 1; }\n".to_string(),
        ),
        (
            "extern crate",
            "extern crate wscore;\nuse wscore::discount;\n".to_string(),
        ),
    ] {
        assert!(!imports(&format!("{source}{call}")), "{label}");
    }
}

#[test]
fn a_word_is_counted_only_as_a_whole_identifier() {
    assert_eq!(word_count("discount(a) + discounted(b)", "discount"), 1);
    assert_eq!(word_count("a.discount(b) + discount(c)", "discount"), 2);
    assert_eq!(word_count("x_discount(1)", "discount"), 0);
}

#[test]
fn only_an_item_outside_every_block_starts_at_the_file_root() {
    let source = "fn a() {\n}\nmod m {\n    fn b() {}\n}\n";
    assert!(starts_at_file_root(source, 1));
    assert!(starts_at_file_root(source, 3));
    assert!(!starts_at_file_root(source, 4));
}
