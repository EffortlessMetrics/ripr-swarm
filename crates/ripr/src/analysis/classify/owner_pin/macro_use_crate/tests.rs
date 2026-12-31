#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::names_of;

/// Whether a library of these files may hand over an `assert_eq!`; `None` when
/// they leave it open.
fn hands_over(sources: &[&str]) -> Option<bool> {
    let sources: Vec<String> = sources.iter().map(ToString::to_string).collect();
    names_of(&sources).map(|names| names.contains("assert_eq"))
}

#[test]
fn a_library_without_such_a_macro_hands_over_none() {
    for sources in [
        &[
            "#[macro_use]\nmod ext;\npub use ext::*;\n",
            "#[macro_export]\nmacro_rules! emit { () => {} }\n",
        ][..],
        &["#[cfg(test)]\nmod tests {\n    use pretty_assertions::assert_eq;\n}\n"],
        &["pub use crate::kinds::Kind::*;\npub mod kinds {\n    pub enum Kind { A }\n}\n"],
        &["#[macro_use]\nextern crate log;\nuse outside::*;\npub(crate) use other::*;\n"],
        &["pub use std::collections::*;\n"],
    ] {
        assert_eq!(hands_over(sources), Some(false), "{sources:?}");
    }
}

#[test]
fn a_library_that_may_have_one_hands_it_over() {
    for sources in [
        &[
            "mod m;\n",
            "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n",
        ][..],
        &["#[cfg_attr(all(), macro_export)]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n"],
        &["pub use pretty_assertions::assert_eq;\n"],
        &["pub use other::check as assert_eq;\n"],
        &["define!(assert_eq);\n"],
    ] {
        assert_eq!(hands_over(sources), Some(true), "{sources:?}");
    }
}

#[test]
fn what_ripr_cannot_follow_leaves_it_open() {
    for sources in [
        &["pub use pretty_assertions::*;\n"][..],
        &["pub use {a::b, ::outside::*};\n"],
        &["mod kinds {}\nuse outside as other;\npub use other::*;\n"],
        &["#[path = \"../shared.rs\"]\nmod shared;\n"],
        &["include!(concat!(env!(\"OUT_DIR\"), \"/m.rs\"));\n"],
        &["reexport! { pub use pretty_assertions::*; }\n"],
        &["#[proc_macro]\npub fn assert_eq(t: TokenStream) -> TokenStream { t }\n"],
        &["fn broken( {\n"],
    ] {
        assert_eq!(hands_over(sources), None, "{sources:?}");
    }
}
