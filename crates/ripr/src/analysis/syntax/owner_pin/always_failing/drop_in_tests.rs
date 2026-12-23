#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
//! #20115: `pretty_assertions::assert_eq!` and `assert_ne!` fail exactly when
//! the standard macros do, so importing or path-qualifying them does not
//! switch the always-failing reading off. Anything that could put another
//! macro behind the name keeps the earlier refusal to read.

use super::*;
use ra_ap_syntax::Edition;

/// What the reading says about the body of `fn t` in `source`.
fn reading(source: &str) -> Option<String> {
    let body = ast::SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| function.name().is_some_and(|name| name.text() == "t"))
        .and_then(|function| function.body())?;
    always_failing_statement(&body, &[])
}

#[test]
fn an_imported_drop_in_assertion_still_reads_as_always_failing() {
    for (source, statement) in [
        (
            "use pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        (
            "use ::pretty_assertions::assert_eq;\nfn t() { assert_eq!(true, false); }\n",
            "assert_eq!(true, false)",
        ),
        (
            "use pretty_assertions::{assert_eq, assert_ne};\nfn t() { assert_ne!(1, 1); }\n",
            "assert_ne!(1, 1)",
        ),
        (
            "use pretty_assertions::{self, assert_eq};\nfn t() { assert_eq!(\"a\", \"b\"); }\n",
            "assert_eq!(\"a\", \"b\")",
        ),
        // An alias that repeats the name, and a comment inside the path.
        (
            "use pretty_assertions::assert_eq as assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        (
            "use pretty_assertions::/* a */assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        // A function or constant of the crate's name cannot root a path.
        (
            "use pretty_assertions::assert_eq;\nfn pretty_assertions() {}\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        // Naming the crate itself binds nothing new.
        (
            "use pretty_assertions;\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        // `as _` binds no name, so the standard macro is still the one read.
        (
            "use pretty_assertions::assert_eq as _;\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        // The import replaces neither `assert!` nor `panic!`.
        (
            "use pretty_assertions::assert_eq;\nfn t() { assert!(false); }\n",
            "assert!(false)",
        ),
        // An import inside the test body or another module binds the same macro.
        (
            "fn t() { use pretty_assertions::assert_eq; assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
        (
            "mod other { use pretty_assertions::assert_ne; }\nfn t() { assert_eq!(1, 2); }\n",
            "assert_eq!(1, 2)",
        ),
    ] {
        assert_eq!(reading(source).as_deref(), Some(statement), "{source}");
    }
}

#[test]
fn a_path_qualified_drop_in_assertion_reads_as_the_standard_macro() {
    for (source, statement) in [
        (
            "fn t() { pretty_assertions::assert_eq!(1, 2); }\n",
            Some("pretty_assertions::assert_eq!(1, 2)"),
        ),
        (
            "fn t() { ::pretty_assertions::assert_ne!(1, 1); }\n",
            Some("::pretty_assertions::assert_ne!(1, 1)"),
        ),
        // A passing drop-in assertion cannot leave the test, so the scan
        // goes on to the statement after it.
        (
            "fn t() { pretty_assertions::assert_eq!(1, 1); assert!(false); }\n",
            Some("assert!(false)"),
        ),
        ("fn t() { pretty_assertions::assert_eq!(1, 1); }\n", None),
        // Only the two macros that mirror the standard ones are read.
        (
            "fn t() { pretty_assertions::assert_str_eq!(\"a\", \"b\"); assert!(false); }\n",
            None,
        ),
        (
            "fn t() { pretty_assertions::inner::assert_eq!(1, 2); }\n",
            None,
        ),
        (
            "fn t() { crate::pretty_assertions::assert_eq!(1, 2); }\n",
            None,
        ),
        ("fn t() { similar_asserts::assert_eq!(1, 2); }\n", None),
    ] {
        assert_eq!(reading(source).as_deref(), statement, "{source}");
    }
}

#[test]
fn a_binding_that_may_not_be_the_drop_in_macro_keeps_the_refusal() {
    for source in [
        // A rename can swap the two macros.
        "use pretty_assertions::assert_eq as assert_ne;\nfn t() { assert_ne!(1, 1); }\n",
        "use pretty_assertions::assert_ne as assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use pretty_assertions::{assert_ne as assert_eq};\nfn t() { assert_eq!(1, 2); }\n",
        "use pretty_assertions::assert_eq as assert;\nfn t() { assert!(false); }\n",
        // Another path that only ends like the drop-in one.
        "use crate::pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use self::pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use pretty_assertions::inner::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use similar_asserts::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use other::{pretty_assertions::assert_eq};\nfn t() { assert_eq!(1, 2); }\n",
        // The file declares something under the crate's name.
        "mod pretty_assertions;\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use other as pretty_assertions;\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "extern crate other as pretty_assertions;\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        // An import of a module of that name declared in another file.
        "use crate::helpers::pretty_assertions;\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use helpers::{pretty_assertions, other};\nuse pretty_assertions::assert_ne;\nfn t() { assert_ne!(1, 1); }\n",
        "use shim::pretty_assertions::{self};\nuse pretty_assertions::assert_eq;\nfn t() { assert_eq!(1, 2); }\n",
        "use shim::r#pretty_assertions;\nfn t() { pretty_assertions::assert_eq!(1, 2); }\n",
        "mod pretty_assertions;\nfn t() { pretty_assertions::assert_eq!(1, 2); }\n",
        "use other as pretty_assertions;\nfn t() { pretty_assertions::assert_eq!(1, 2); }\n",
        "mod r#pretty_assertions;\nfn t() { pretty_assertions::assert_eq!(1, 2); }\n",
    ] {
        assert_eq!(reading(source), None, "{source}");
    }
}

#[test]
fn the_standard_reading_is_unchanged_without_the_drop_in() {
    assert_eq!(
        reading("fn t() { assert_eq!(1, 2); }\n").as_deref(),
        Some("assert_eq!(1, 2)")
    );
    assert_eq!(reading("fn t() { assert_eq!(1, 1); }\n"), None);
    assert_eq!(
        reading("use other::assert_eq;\nfn t() { assert_eq!(1, 2); }\n"),
        None
    );
}
