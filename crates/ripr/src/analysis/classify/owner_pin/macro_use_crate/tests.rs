#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::names_of;

/// Whether a library of these files, each with its module path, may hand over
/// an `assert_eq!`; `None` when they leave it open.
fn hands_over(files: &[(&str, &str)]) -> Option<bool> {
    let sources: Vec<(Vec<String>, String)> = files
        .iter()
        .map(|(module, source)| {
            let module = module.split_terminator('/').map(str::to_string).collect();
            (module, (*source).to_string())
        })
        .collect();
    names_of(&sources, &|krate| krate == "cfg_if").map(|names| names.contains("assert_eq"))
}

const OWN: &str = "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n";

#[test]
fn a_library_without_such_a_macro_hands_over_none() {
    for files in [
        &[
            ("", "#[macro_use]\nmod ext;\npub use ext::*;\n"),
            ("ext", "#[macro_export]\nmacro_rules! emit { () => {} }\n"),
        ][..],
        &[(
            "",
            "#[cfg(test)]\nmod tests {\n    use pretty_assertions::assert_eq;\n}\n",
        )],
        &[(
            "",
            "pub use crate::kinds::Kind::*;\npub mod kinds {\n    pub enum Kind { A }\n}\n",
        )],
        // An import of a deeper module or a function stays there.
        &[(
            "",
            "#[macro_use]\nextern crate log;\nmod a {\n    use outside::*;\n}\n",
        )],
        &[("", "fn f() {\n    use outside::*;\n}\n")],
        &[("", "pub use std::collections::*;\nuse std::assert_eq;\n")],
        // No glob carries what `h` re-exports to the root.
        &[
            ("", "pub mod h;\npub use h::m::*;\n"),
            (
                "h",
                "pub mod m {}\npub use outside::*;\npub use outside::assert_eq;\n",
            ),
        ],
        &[
            ("", "mod a;\n"),
            ("a", "mod b;\npub use b::*;\n"),
            ("a/b", "pub struct K;\n"),
        ],
        // Item macros whose body is here, and one of a registry crate.
        &[(
            "",
            "macro_rules! each { ($t:ty) => { impl K for $t { fn n() { vec![1]; } } } }\neach!(u8);\n",
        )],
        &[(
            "",
            "use cfg_if::cfg_if;\ncfg_if! { if #[cfg(unix)] { mod a; } }\n",
        )],
        &[(
            "",
            "macro_rules! t { () => { mod m { use super::*; use $crate::a::*; } } }\nmod a {}\n",
        )],
    ] {
        assert_eq!(hands_over(files), Some(false), "{files:?}");
    }
}

#[test]
fn a_library_that_may_have_one_hands_it_over() {
    for files in [
        &[("", "mod m;\n"), ("m", OWN)][..],
        &[(
            "",
            "#[cfg_attr(all(), macro_export)]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n",
        )],
        &[("", "pub use pretty_assertions::assert_eq;\n")],
        &[("", "pub use other::check as assert_eq;\n")],
        // The import takes what the root itself imports in private.
        &[("", "use pretty_assertions::assert_eq;\n")],
        &[
            ("", "mod a;\nuse a::*;\n"),
            ("a", "pub(crate) use other::assert_eq;\n"),
        ],
        &[(
            "",
            "macro_rules! p { ($($t:tt)*) => { pub $($t)* } }\np!(use mid::assert_eq;);\n",
        )],
    ] {
        assert_eq!(hands_over(files), Some(true), "{files:?}");
    }
}

#[test]
fn what_ripr_cannot_follow_leaves_it_open() {
    for files in [
        &[("", "pub use pretty_assertions::*;\n")][..],
        &[("", "use outside::*;\n")],
        &[
            ("", "mod a;\nuse a::*;\n"),
            ("a", "pub(crate) use outside::*;\n"),
        ],
        &[
            ("", "mod a;\nmod c;\nuse a::b::*;\n"),
            ("a", "pub mod b;\n"),
            ("a/b", "pub use super::super::c::*;\n"),
            ("c", "pub use outside::*;\n"),
        ],
        &[("", "pub use {a::b, ::outside::*};\n")],
        &[(
            "",
            "mod kinds {}\nuse outside as other;\npub use other::*;\n",
        )],
        &[("", "#[path = \"../shared.rs\"]\nmod shared;\n")],
        &[("", "include!(concat!(env!(\"OUT_DIR\"), \"/m.rs\"));\n")],
        &[(
            "",
            "#[proc_macro]\npub fn assert_eq(t: TokenStream) -> TokenStream { t }\n",
        )],
        &[("", "fn broken( {\n")],
        // A module of the same name elsewhere is not the glob's.
        &[("", "pub use mid::*;\npub mod a {\n    pub mod mid {}\n}\n")],
        &[(
            "",
            "pub use mid::*;\npub mod a {\n    pub enum mid { Z }\n}\n",
        )],
        &[(
            "",
            "pub use mid::inner::*;\nmod b {\n    mod mid {\n        mod inner {}\n    }\n}\n",
        )],
        &[("", "#[cfg(test)]\nmod mid {}\npub use mid::*;\n")],
        &[("", "pub extern crate mid;\npub use crate::mid::*;\n")],
        &[("", "extern crate mid as core;\npub use core::*;\n")],
    ] {
        assert_eq!(hands_over(files), None, "{files:?}");
    }
}

#[test]
fn an_item_macro_of_another_crate_leaves_it_open() {
    for source in [
        "mid::def_all!();\n",
        "mod z {\n    mid::def_all!();\n}\n",
        "#[macro_use]\nextern crate mid;\ndef_all!();\n",
        "use mid::d;\nd!();\nmod a {\n    macro_rules! d { () => {} }\n}\n",
        "macro_rules! d { () => { mid::def_all!(); } }\nd!();\n",
        "macro_rules! d { ($n:ident) => { $n!(); } }\nd!(other);\n",
        "macro_rules! d { ($($n:ident)*) => { $($n)::*!(); } }\nd!(mid exp);\n",
        "macro_rules! d { ($($t:tt)*) => { pub $($t)* } }\nd!(use mid::*;);\n",
        "macro_rules! d { ($v:vis) => { $v use mid::*; } }\nd!(pub);\n",
        "macro_rules! d { ($n:ident) => { pub use mid::$n; } }\nd!(x);\n",
        "bitflags::bitflags! { struct K: u8 {} }\n",
    ] {
        assert_eq!(hands_over(&[("", source)]), None, "{source}");
    }
}
