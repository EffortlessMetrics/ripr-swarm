use super::library_public_uses;

#[test]
fn only_a_module_plainly_declared_in_the_same_scope_is_the_librarys_own() {
    for (label, source, expected) in [
        (
            "file module",
            "mod file;\npub use file::free;\n",
            "use self::file::free",
        ),
        ("glob", "mod file;\npub use file::*;\n", "use self::file::*"),
        (
            "group",
            "mod file;\npub use file::{File, free};\n",
            "use self::file::{File, free}",
        ),
        (
            "inline module",
            "mod inner { pub fn free() {} }\npub use inner::free;\n",
            "use self::inner::free",
        ),
        (
            "nested scope",
            "pub mod a {\n    mod file;\n    pub use file::free;\n}\n",
            "use self::file::free",
        ),
        (
            "outside crate",
            "mod other;\npub use file::free;\n",
            "use file::free",
        ),
        (
            "module of another scope",
            "mod a { mod file; }\npub use file::free;\n",
            "use file::free",
        ),
        (
            "gated module",
            "#[cfg(feature = \"x\")]\nmod file;\npub use file::free;\n",
            "use file::free",
        ),
        (
            "one gated declaration",
            "#[cfg(unix)]\nmod file;\n#[cfg_attr(windows, path = \"w.rs\")]\nmod file;\npub use file::free;\n",
            "use file::free",
        ),
        (
            "module gated from inside",
            "mod file { #![cfg(any())] pub fn free() {} }\npub use file::free;\n",
            "use file::free",
        ),
        (
            "absolute path",
            "mod file;\npub use ::file::free;\n",
            "use ::file::free",
        ),
        (
            "written root",
            "mod file;\npub use crate::file::free;\n",
            "use crate::file::free",
        ),
        (
            "unreadable file",
            "mod file;\npub use file::free;\nfn (\n",
            "use file::free",
        ),
    ] {
        assert_eq!(
            library_public_uses(source, true, || false),
            [expected],
            "{label}"
        );
    }
}

#[test]
fn an_edition_2015_path_starts_at_the_crate_root() {
    let top = "mod file;\npub use file::free;\n";
    let nested = "pub mod a {\n    mod file;\n    pub use file::free;\n}\n";
    assert_eq!(
        library_public_uses(top, true, || true),
        ["use self::file::free"]
    );
    assert_eq!(library_public_uses(top, false, || true), ["use file::free"]);
    assert_eq!(
        library_public_uses(nested, true, || true),
        ["use file::free"]
    );
}
