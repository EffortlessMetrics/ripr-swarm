#![cfg(not(ripr_lib_test_skip = "analysis::value_resolution"))]
use super::*;

fn value(text: &str) -> NamedConstant {
    NamedConstant::Value(text.to_string())
}

fn bare(source: &str, name: &str, line: usize) -> NamedConstant {
    owner_scoped_constant(
        Path::new("src/lib.rs"),
        source,
        name,
        line,
        ConstantSpelling::Bare,
    )
}

fn through_self(source: &str, name: &str, line: usize) -> NamedConstant {
    owner_scoped_constant(
        Path::new("src/lib.rs"),
        source,
        name,
        line,
        ConstantSpelling::ThroughSelf,
    )
}

#[test]
fn a_constant_in_the_owners_module_is_read() {
    let source = "const LIMIT: u32 = 10;\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(source, "LIMIT", 2), value("10"));
    let after = "pub fn over(x: u32) -> bool {\n    x > LIMIT\n}\npub const LIMIT: u32 = 10;\n";
    assert_eq!(bare(after, "LIMIT", 1), value("10"));
}

#[test]
fn a_constant_beside_an_owner_in_a_nested_module_or_an_impl_is_read() {
    let nested = "mod inner {\n    const LIMIT: u32 = 10;\n    pub fn over(x: u32) -> bool {\n        x > LIMIT\n    }\n}\n";
    assert_eq!(bare(nested, "LIMIT", 3), value("10"));
    let method = "const LIMIT: u32 = 10;\npub struct S;\nimpl S {\n    pub fn over(&self, x: u32) -> bool {\n        x > LIMIT\n    }\n}\n";
    assert_eq!(bare(method, "LIMIT", 4), value("10"));
}

#[test]
fn a_constant_in_the_owners_body_is_read() {
    let source = "pub fn over(x: u32) -> bool {\n    const LIMIT: u32 = 10;\n    x > LIMIT\n}\n";
    assert_eq!(bare(source, "LIMIT", 1), value("10"));
}

#[test]
fn a_constant_in_an_inner_block_of_the_owner_is_not_read() {
    let source = "use limits::LIMIT;\npub fn over(x: u32) -> bool {\n    {\n        const LIMIT: u32 = 10;\n        let _ = LIMIT;\n    }\n    x > LIMIT\n}\n";
    assert_eq!(bare(source, "LIMIT", 2), NamedConstant::OtherModule);
}

#[test]
fn an_attributed_or_documented_owner_is_found_by_its_first_line() {
    let source = "const LIMIT: u32 = 10;\n/// Whether `x` is over.\n#[inline]\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    for line in [2, 3, 4] {
        assert_eq!(bare(source, "LIMIT", line), value("10"));
    }
}

#[test]
fn a_constant_in_another_module_is_not_the_owners() {
    for import in [
        "use limits::LIMIT;",
        "use limits::{\n    LIMIT,\n};",
        "use limits::*;",
        "",
    ] {
        let source = format!(
            "mod limits;\n{import}\npub fn over(x: u32) -> bool {{\n    x > LIMIT\n}}\nmod other {{\n    pub const LIMIT: u32 = 10;\n}}\n"
        );
        let line = source
            .lines()
            .position(|line| line.starts_with("pub fn over"))
            .map_or(0, |at| at + 1);
        assert_eq!(
            bare(&source, "LIMIT", line),
            NamedConstant::OtherModule,
            "{import}"
        );
    }
}

#[test]
fn a_parent_modules_constant_is_not_a_nested_owners() {
    let source = "const LIMIT: u32 = 10;\nmod inner {\n    use crate::limits::*;\n    pub fn over(x: u32) -> bool {\n        x > LIMIT\n    }\n}\n";
    assert_eq!(bare(source, "LIMIT", 4), NamedConstant::OtherModule);
}

#[test]
fn a_constant_in_another_function_or_an_impl_is_not_the_owners() {
    let other_fn = "fn helper() -> u32 {\n    const LIMIT: u32 = 10;\n    LIMIT\n}\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(other_fn, "LIMIT", 5), NamedConstant::OtherModule);
    let associated = "pub struct S;\nimpl S {\n    const LIMIT: u32 = 10;\n}\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(associated, "LIMIT", 5), NamedConstant::OtherModule);
}

#[test]
fn the_file_wide_answers_pass_through() {
    let twice = "const LIMIT: u32 = 10;\nmod m {\n    const LIMIT: u32 = 11;\n}\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(twice, "LIMIT", 5), NamedConstant::Ambiguous);
    let none = "pub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(none, "LIMIT", 1), NamedConstant::Undeclared);
    let computed = "const LIMIT: u32 = 5 + 5;\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(computed, "LIMIT", 2), NamedConstant::Opaque);
}

#[test]
fn an_owner_line_that_holds_no_function_reads_nothing() {
    let source = "const LIMIT: u32 = 10;\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(source, "LIMIT", 1), NamedConstant::OtherModule);
    assert_eq!(bare(source, "LIMIT", 99), NamedConstant::OtherModule);
}

#[test]
fn a_child_modules_constant_is_read_through_the_owners_one_import() {
    for import in [
        "use config::LIMIT;",
        "use self::config::LIMIT;",
        "use crate::config::LIMIT;",
        "use config::{LIMIT, OTHER};",
        "use config::{\n    OTHER,\n    LIMIT,\n};",
        "use config::LIMIT;\nuse limits::*;",
        "use config::*;",
        "use self::config::{*};",
    ] {
        let source = format!(
            "pub mod config {{\n    pub const LIMIT: u32 = 10;\n    pub const OTHER: u32 = 1;\n}}\n{import}\npub fn over(x: u32) -> bool {{\n    x > LIMIT\n}}\n"
        );
        let line = source
            .lines()
            .position(|line| line.starts_with("pub fn over"))
            .map_or(0, |at| at + 1);
        assert_eq!(bare(&source, "LIMIT", line), value("10"), "{import}");
    }
}

#[test]
fn an_import_that_is_not_that_one_path_reads_nothing() {
    for import in [
        "use limits::LIMIT;",
        "use config::OTHER;",
        "use config::OTHER as LIMIT;",
        "use limits::*;",
        "use crate::limits::LIMIT;",
        "use config::*;\nuse limits::LIMIT;",
        "use config::inner::LIMIT;",
        "use limits::{config::LIMIT};",
        "use config::LIMIT as CAP;",
    ] {
        let source = format!(
            "pub mod config {{\n    pub const LIMIT: u32 = 10;\n    pub const OTHER: u32 = 1;\n}}\n{import}\npub fn over(x: u32) -> bool {{\n    x > LIMIT\n}}\n"
        );
        let line = source
            .lines()
            .position(|line| line.starts_with("pub fn over"))
            .map_or(0, |at| at + 1);
        assert_eq!(
            bare(&source, "LIMIT", line),
            NamedConstant::OtherModule,
            "{import}"
        );
    }
}

#[test]
fn a_grandchild_or_a_twice_declared_child_module_reads_nothing() {
    let grandchild = "mod outer {\n    pub mod config {\n        pub const LIMIT: u32 = 10;\n    }\n}\nuse config::LIMIT;\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(grandchild, "LIMIT", 7), NamedConstant::OtherModule);
    let twice = "#[cfg(unix)]\nmod config {\n    pub const LIMIT: u32 = 10;\n}\n#[cfg(windows)]\nmod config;\nuse config::LIMIT;\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    assert_eq!(bare(twice, "LIMIT", 8), NamedConstant::OtherModule);
}

#[test]
fn an_owner_with_a_use_of_its_own_reads_nothing() {
    let source = "const LIMIT: u32 = 10;\npub fn over(x: u32) -> bool {\n    use limits::LIMIT;\n    x > LIMIT\n}\n";
    assert_eq!(bare(source, "LIMIT", 2), NamedConstant::OtherModule);
}

#[test]
fn an_associated_constant_is_read_through_self_in_the_owners_type() {
    let same = "pub struct S;\nimpl S {\n    const LIMIT: u32 = 10;\n    pub fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n";
    assert_eq!(through_self(same, "LIMIT", 4), value("10"));
    let beside = "pub struct S;\nimpl S {\n    const LIMIT: u32 = 10;\n}\nimpl Gate for S {\n    fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n";
    assert_eq!(through_self(beside, "LIMIT", 6), value("10"));
}

#[test]
fn self_reads_no_constant_of_another_type_a_trait_or_a_module() {
    for (source, line) in [
        (
            "pub struct S;\npub struct T;\nimpl T {\n    const LIMIT: u32 = 10;\n}\nimpl S {\n    pub fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n",
            7,
        ),
        (
            "pub trait Gate {\n    const LIMIT: u32 = 10;\n    fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n",
            3,
        ),
        (
            "const LIMIT: u32 = 10;\npub struct S;\nimpl S {\n    pub fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n",
            4,
        ),
        (
            "pub struct S;\nimpl Other for S {\n    const LIMIT: u32 = 10;\n}\nimpl Gate for S {\n    fn over(x: u32) -> bool {\n        x > Self::LIMIT\n    }\n}\n",
            6,
        ),
    ] {
        assert_eq!(
            through_self(source, "LIMIT", line),
            NamedConstant::OtherModule,
            "{source}"
        );
    }
}

#[test]
fn the_spelling_is_self_only_when_every_use_is() {
    use ConstantSpelling::{Bare, ThroughSelf};
    for (text, expected) in [
        ("LIMIT", Bare),
        ("Self::LIMIT", ThroughSelf),
        ("Self::LIMIT - 2", ThroughSelf),
        ("Self::LIMIT + LIMIT", Bare),
        ("Self::LIMIT + Self::LIMIT_B", ThroughSelf),
        ("other", Bare),
    ] {
        assert_eq!(ConstantSpelling::of("LIMIT", text), expected, "{text}");
    }
}

#[test]
fn a_parent_modules_constant_is_read_through_a_super_import() {
    for (import, read) in [
        ("use super::LIMIT;", true),
        ("use super::{LIMIT, Other};", true),
        ("use super::*;", true),
        ("use super::*;\n    use limits::LIMIT;", false),
        ("use super::super::LIMIT;", false),
    ] {
        let source = format!(
            "const LIMIT: u32 = 10;\nmod inner {{\n    {import}\n    pub fn over(x: u32) -> bool {{\n        x > LIMIT\n    }}\n}}\n"
        );
        let expected = if read {
            value("10")
        } else {
            NamedConstant::OtherModule
        };
        let line = source
            .lines()
            .position(|line| line.contains("pub fn over"))
            .map_or(0, |at| at + 1);
        assert_eq!(bare(&source, "LIMIT", line), expected, "{import}");
    }
}

#[test]
fn a_path_through_the_files_own_modules_is_followed() {
    let inner = |import: &str| {
        format!(
            "mod config {{\n    pub const LIMIT: u32 = 10;\n}}\nmod inner {{\n    {import}\n    pub fn over(x: u32) -> bool {{\n        x > LIMIT\n    }}\n}}\n"
        )
    };
    for (import, read) in [
        ("use crate::config::LIMIT;", true),
        ("use super::config::LIMIT;", true),
        ("use super::config::*;", true),
        ("use crate::{config::{LIMIT}};", true),
        ("use crate::other::LIMIT;", false),
        ("use super::super::config::LIMIT;", false),
        ("use config::LIMIT;", false),
        ("use crate::config::LIMIT as TOP;", false),
    ] {
        let source = inner(import);
        let expected = if read {
            value("10")
        } else {
            NamedConstant::OtherModule
        };
        assert_eq!(bare(&source, "LIMIT", 6), expected, "{import}");
    }
    // `crate` is another file there.
    let source = inner("use crate::config::LIMIT;");
    assert_eq!(
        owner_scoped_constant(
            Path::new("src/a.rs"),
            &source,
            "LIMIT",
            6,
            ConstantSpelling::Bare
        ),
        NamedConstant::OtherModule
    );
}

#[test]
fn a_use_in_the_owners_body_counts_before_the_modules() {
    let over = |body: &str| {
        format!(
            "mod config {{\n    pub const LIMIT: u32 = 10;\n}}\npub fn over(x: u32) -> bool {{\n    {body}\n    x > LIMIT\n}}\nuse config::LIMIT;\n"
        )
    };
    for (body, read) in [
        ("use config::LIMIT;", true),
        ("use std::cmp::min;", true),
        ("use config::*;", true),
        ("use limits::LIMIT;", false),
        ("use limits::*;", false),
        ("{ use std::cmp::min; }", false),
    ] {
        let expected = if read {
            value("10")
        } else {
            NamedConstant::OtherModule
        };
        assert_eq!(bare(&over(body), "LIMIT", 4), expected, "{body}");
    }
}
