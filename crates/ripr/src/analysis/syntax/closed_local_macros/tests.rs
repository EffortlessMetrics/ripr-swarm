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

/// The indexmap shape (#21279): the crate's exported macro, seen from a test
/// module in another file.
const INDEXSET: &str = "#[cfg(feature = \"std\")] #[macro_export] macro_rules! indexset { ($($v:expr),*) => { { const _: () = { stringify!($($v),*); }; let mut set = $crate::IndexSet::new(); $(set.insert($v);)* set } }; }";

fn visible(definition: &str, test_file: &str, declaring: Option<&[&str]>) -> Vec<String> {
    let imported = ImportedMacros {
        definitions: definition.to_string(),
        ..ImportedMacros::default()
    };
    closed_visible_macros(
        test_file,
        &imported,
        declaring,
        &["assert", "assert_eq", "stringify"],
    )
    .into_iter()
    .collect()
}

#[test]
fn a_crate_macro_from_another_file_is_closed() {
    let test_file = "use super::*;\n#[test]\nfn t() { assert_eq!(indexset![1].len(), 1); }\n";
    let parent = "use crate::vec::Vec;\nuse std::ops::*;\n#[cfg(test)]\nmod tests;\n";
    let root = "#[macro_use]\nextern crate std;\n#[macro_use]\nmod macros;\npub mod set;\npub use other::Equivalent;\n";
    let declaring = [test_file, parent, root];
    assert_eq!(visible(INDEXSET, test_file, Some(&declaring)), ["indexset"]);
    let documented = INDEXSET.replace(
        "#[macro_export]",
        "#[cfg_attr(docsrs, doc(cfg(feature = \"std\")))] #[macro_export]",
    );
    assert_eq!(
        visible(&documented, test_file, Some(&declaring)),
        ["indexset"]
    );
    // The file's own text alone does not hold the definition.
    assert!(closed(test_file).is_empty());

    // The definition may be compiled out, and another crate's macro of the
    // name may then answer.
    for elsewhere in [
        "use other::indexset;\n",
        "use other::{thing, make as indexset};\n",
        "use other::*;\n",
        "use crate::prelude::*;\n",
        "#[macro_use]\nextern crate other;\n",
    ] {
        let declaring = [test_file, elsewhere, root];
        assert!(
            visible(INDEXSET, test_file, Some(&declaring)).is_empty(),
            "{elsewhere}"
        );
    }
    assert!(visible(INDEXSET, test_file, None).is_empty());

    // Without a `cfg` the definition is always there, so textual scope
    // settles the call whatever a glob brings in.
    let always = INDEXSET.replace("#[cfg(feature = \"std\")] ", "");
    assert_eq!(
        visible(&always, test_file, Some(&["use other::*;\n"])),
        ["indexset"]
    );
}

#[test]
fn a_crate_macro_that_may_hide_a_call_is_not_closed() {
    let test_file = "#[test]\nfn t() { assert_eq!(indexset![1].len(), 1); }\n";
    let declaring = [test_file];
    let refused = |definition: &str, test_file: &str| {
        assert!(
            visible(definition, test_file, Some(&declaring)).is_empty(),
            "{definition} {test_file}"
        );
    };
    refused(&INDEXSET.replace("stringify!", "paste!"), test_file);
    refused(
        &INDEXSET.replace("stringify!", "helpers::stringify!"),
        test_file,
    );
    refused(&format!("#[generated] {INDEXSET}"), test_file);
    refused(
        &format!("#[cfg_attr(docsrs, doc(hidden), generated)] {INDEXSET}"),
        test_file,
    );
    refused(
        &format!("#[cfg_attr(docsrs, generated)] {INDEXSET}"),
        test_file,
    );
    refused(
        &INDEXSET.replace("macro_export", "macro_export(local_inner_macros)"),
        test_file,
    );
    refused(&format!("{INDEXSET} {INDEXSET}"), test_file);
    // The test file defines or imports the name itself.
    refused(
        INDEXSET,
        &format!("macro_rules! indexset {{ () => {{}}; }}\n{test_file}"),
    );
    refused(INDEXSET, &format!("use other::indexset;\n{test_file}"));
    // A crate macro that replaces a standard one.
    refused(
        &format!("{INDEXSET} macro_rules! assert_eq {{ ($($t:tt)*) => {{ hidden!() }}; }}"),
        test_file,
    );
}

/// A name a macro input declares is a name the macro can call.
#[test]
fn a_declaration_counts_only_inside_a_macro_input() {
    let inside = "fn t() { run! { fn price() {} } }";
    assert!(macro_input_declares(inside, "price"));
    assert!(!macro_input_declares(inside, "pric"));
    assert!(!macro_input_declares(
        "fn price() {} fn t() { run!(1); }",
        "price"
    ));
}

/// A file nested past the parser's budget is not parsed, which would overflow
/// the stack; it may still hold a declaring macro input.
#[test]
fn a_file_the_parser_refuses_may_declare_the_name() {
    let deep = |note: &str| {
        format!(
            "{note}fn deep() -> u32 {{ {}1{} }}\n",
            "(".repeat(200_000),
            ")".repeat(200_000)
        )
    };
    assert!(macro_input_declares(&deep("// nth\n"), "nth"));
    assert!(!macro_input_declares(&deep(""), "nth"));
    assert!(!macro_input_declares("// nth\nfn shallow() {}\n", "nth"));
}
