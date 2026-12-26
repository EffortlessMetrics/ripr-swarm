#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

const TRANSPARENT: &[&str] = &["assert", "assert_eq", "panic"];

fn closed(source: &str) -> Vec<String> {
    closed_local_macros(source, TRANSPARENT)
        .into_iter()
        .collect()
}

/// The strsim-rs shape: a recursive macro over `panic!` in a test module.
const DELTA: &str = "#[cfg(test)]\nmod tests {\n    macro_rules! assert_delta {\n        ($x:expr, $y:expr) => {\n            assert_delta!($x, $y, 1e-5);\n        };\n        ($x:expr, $y:expr, $d:expr) => {\n            if !($x - $y < $d) {\n                panic!(\"{}\", $x);\n            }\n        };\n    }\n\n    #[test]\n    fn close() {\n        assert_delta!(1.0, 1.0);\n    }\n}\n";

#[test]
fn a_macro_over_transparent_macros_and_itself_is_closed() {
    assert_eq!(closed(DELTA), ["assert_delta"]);
}

#[test]
fn a_macro_over_another_closed_macro_is_closed() {
    let source = "macro_rules! inner { ($x:expr) => { assert!($x) }; }\nmacro_rules! outer { ($x:expr) => { inner!($x) }; }\n#[test]\nfn t() { outer!(true); }\n";
    assert_eq!(closed(source), ["inner", "outer"]);
}

#[test]
fn a_macro_that_may_run_code_the_file_does_not_show_is_not_closed() {
    for body in [
        "paste!([<$x _case>]())",
        "helpers::check!($x)",
        "$x!(1)",
        "unknown!($x)",
        "#[case::generated] fn made() {}",
        "#![generated] $x",
    ] {
        let source = format!("macro_rules! case {{ ($x:ident) => {{ {body} }}; }}\n");
        assert!(closed(&source).is_empty(), "{body}");
    }
    // An open macro opens everything built on it.
    let source = "macro_rules! inner { ($x:expr) => { unknown!($x) }; }\nmacro_rules! outer { ($x:expr) => { inner!($x) }; }\n";
    assert!(closed(source).is_empty());
}

#[test]
fn a_name_that_may_mean_another_macro_is_not_closed() {
    let macro_text = "macro_rules! case { ($x:expr) => { assert!($x) }; }";
    assert_eq!(closed(macro_text), ["case"]);
    for source in [
        // Two definitions.
        format!("{macro_text}\n{macro_text}\n"),
        // An import of the same name.
        format!("use helpers::case;\n{macro_text}\n"),
        // Used before, outside, or through a path.
        format!("fn t() {{ case!(true); }}\n{macro_text}\n"),
        format!("mod inner {{ {macro_text} }}\nfn t() {{ case!(true); }}\n"),
        format!("{macro_text}\nfn t() {{ helpers::case!(true); }}\n"),
        // Used in the arguments of another macro, outside the scope.
        format!("mod inner {{ {macro_text} }}\nfn t() {{ assert!(case!(true)); }}\n"),
        // An attribute on the definition.
        format!("#[generated]\n{macro_text}\n"),
        // Another file can bring in a macro.
        format!("mod helpers;\n{macro_text}\n"),
        format!("#[macro_use]\nmod helpers {{}}\n{macro_text}\n"),
        format!("include!(\"cases.rs\");\n{macro_text}\n"),
        // A local redefinition of a macro the caller calls transparent.
        format!("macro_rules! assert {{ ($x:expr) => {{ hidden!($x) }}; }}\n{macro_text}\n"),
        // The file does not parse.
        format!("{macro_text}\nfn broken( {{\n"),
    ] {
        assert!(closed(&source).is_empty(), "{source}");
    }
}
