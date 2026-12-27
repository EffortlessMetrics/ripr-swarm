#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::super::expand_local_test_macros;

/// The expansion texts of the invocations `calls` of `case!` with `matcher`.
fn expansions(matcher: &str, calls: &str) -> Vec<String> {
    let source = format!(
        "macro_rules! case {{\n    ({matcher}) => {{\n        #[test]\n        fn $name() {{ assert_eq!(cut($input), $want); }}\n    }};\n}}\n{calls}\n"
    );
    expand_local_test_macros(&source)
        .into_iter()
        .map(|expansion| expansion.text)
        .collect()
}

const LABELLED: &str = "$name:ident, input = $input:literal, want: $want:expr,";

#[test]
fn labelled_arguments_are_bound_without_their_labels() -> Result<(), String> {
    let found = expansions(
        LABELLED,
        "case!(root, input = \"/\", want: Some(\"\"),);\ncase!(\n    leaf,\n    input = \"/a\",\n    want: None,\n);",
    );
    let [root, leaf] = found.as_slice() else {
        return Err(format!("expected two tests, found {found:?}"));
    };
    assert!(
        root.contains("fn root() { assert_eq!(cut(\"/\"), (Some(\"\"))); }"),
        "{root}"
    );
    assert!(
        leaf.contains("fn leaf() { assert_eq!(cut(\"/a\"), None); }"),
        "{leaf}"
    );
    Ok(())
}

#[test]
fn an_argument_without_its_label_does_not_match() {
    for (reason, call) in [
        ("no label", "case!(a, \"/\", want: None,);"),
        ("another label", "case!(a, inputs = \"/\", want: None,);"),
        ("another separator", "case!(a, input: \"/\", want: None,);"),
        ("no value", "case!(a, input =, want: None,);"),
        ("a joined sign", "case!(a, input == \"/\", want: None,);"),
        ("a comment", "case!(a, input = /* x */ \"/\", want: None,);"),
        ("swapped", "case!(a, want: None, input = \"/\",);"),
        ("no trailing comma", "case!(a, input = \"/\", want: None);"),
    ] {
        let found = expansions(LABELLED, call);
        assert!(found.is_empty(), "{reason}: {found:?}");
    }
}

#[test]
fn an_optional_trailing_comma_may_be_written_or_not() {
    let calls = "case!(a, 1, 2);\ncase!(b, 1, 2,);";
    let plain = "$name:ident, $input:expr, $want:expr";
    for (matcher, count) in [
        (format!("{plain} $(,)?"), 2),
        (format!("{plain}$(,)*"), 2),
        (format!("{plain},"), 1),
        (plain.to_string(), 1),
        // Neither is an optional comma.
        (format!("{plain} $(;)?"), 0),
        (format!("{plain} $(,)+"), 0),
    ] {
        assert_eq!(expansions(&matcher, calls).len(), count, "{matcher}");
    }
}

#[test]
fn a_label_mismatch_leaves_the_later_arm() {
    let source = "macro_rules! case {\n    ($name:ident, input = $input:expr) => {\n        #[test]\n        fn $name() { assert_eq!(cut($input), 1); }\n    };\n    ($name:ident, output = $want:expr) => {\n        #[test]\n        fn $name() { assert_eq!(cut(0), $want); }\n    };\n}\ncase!(second, output = 7);\n";
    let found = expand_local_test_macros(source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].text.contains("assert_eq!(cut(0), 7)"), "{found:?}");
}
