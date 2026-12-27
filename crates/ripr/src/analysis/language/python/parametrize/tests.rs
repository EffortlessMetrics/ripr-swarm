#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use rustpython_parser::ast::Stmt;

fn cases(source: &str) -> Option<Vec<Vec<(String, String)>>> {
    let module = super::super::source_facts::parse_module(std::path::Path::new("t.py"), source)?;
    let body = match module {
        ast::Mod::Module(module) => module.body,
        _ => return None,
    };
    let Some(Stmt::FunctionDef(function)) = body.into_iter().last() else {
        return None;
    };
    let module_values = PythonModuleNames::default();
    let scope = ParametrizeScope {
        imports: &[],
        module_values: &module_values,
        class_names: &[],
        class_opaque: false,
        module_source: None,
        module_statements: None,
    };
    parametrize_cases(source, &function.decorator_list, scope).map(|found| {
        found
            .cases
            .into_iter()
            .map(|case| case.into_iter().collect())
            .collect()
    })
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

#[test]
fn records_string_list_and_tuple_argnames_with_param_rows() {
    let expected = Some(vec![
        pairs(&[("a", "1"), ("b", "'x'")]),
        pairs(&[("a", "-2"), ("b", "None")]),
    ]);
    for decorator in [
        "@pytest.mark.parametrize(\"a,b\", [(1, 'x'), pytest.param(-2, None, id=\"n\")])",
        "@pytest.mark.parametrize([\"a\", \"b\"], ((1, 'x'), [-2, None]))",
        "@mark.parametrize(argnames=(\"a\", \"b\"), argvalues=[(1, 'x'), (-2, None)], ids=str)",
    ] {
        let source = format!("{decorator}\ndef test_x(a, b):\n    pass\n");
        assert_eq!(cases(&source), expected, "{decorator}");
    }
}

/// Only pytest's own decorator is expanded: a plugin or project
/// `.parametrize` may supply other values.
#[test]
fn non_pytest_parametrize_decorators_record_nothing() {
    for decorator in [
        "@cases.parametrize(\"a\", [1])",
        "@parametrize(\"a\", [1])",
        "@my.mark.parametrize(\"a\", [1])",
    ] {
        let source = format!("{decorator}\ndef test_x(a):\n    pass\n");
        assert_eq!(cases(&source), None, "{decorator}");
    }
}

#[test]
fn single_name_sequence_argnames_unpack_their_rows() {
    let source = "@pytest.mark.parametrize((\"a\",), [(1,), [2]])\ndef test_x(a):\n    pass\n";
    assert_eq!(
        cases(source),
        Some(vec![pairs(&[("a", "1")]), pairs(&[("a", "2")])])
    );
}

#[test]
fn stacked_decorators_form_a_product() {
    let source = "@pytest.mark.parametrize(\"a\", [1, 2])\n@pytest.mark.parametrize(\"b\", [3])\ndef test_x(a, b):\n    pass\n";
    assert_eq!(
        cases(source),
        Some(vec![
            pairs(&[("a", "1"), ("b", "3")]),
            pairs(&[("a", "2"), ("b", "3")]),
        ])
    );
}

#[test]
fn reads_a_stable_module_case_list() {
    let source = "CASES = [(1,), (2,)]\n\n@pytest.mark.parametrize(\"a\", CASES)\ndef test_x(a):\n    pass\n";
    let path = std::path::Path::new("tests/test_x.py");
    let text = super::super::source_utils::SourceText::new(source);
    let Some(module) = super::super::source_facts::parse_module(path, source) else {
        assert!(false, "expected module parse");
        return;
    };
    let body = match module {
        rustpython_parser::ast::Mod::Module(module) => module.body,
        _ => {
            assert!(false, "expected module body");
            return;
        }
    };
    let rustpython_parser::ast::Stmt::FunctionDef(function) = &body[1] else {
        assert!(false, "expected function def at body[1]");
        return;
    };
    let module_values = super::super::module_constants::module_stable_names(&text, &body);
    let scope = ParametrizeScope {
        imports: &[],
        module_values: &module_values,
        class_names: &[],
        class_opaque: false,
        module_source: Some(&text),
        module_statements: Some(&body),
    };
    let Some(found) = parametrize_cases(source, &function.decorator_list, scope) else {
        assert!(false, "expected parametrize cases");
        return;
    };
    assert_eq!(found.cases.len(), 2);
}

#[test]
fn uncertain_shapes_record_nothing() {
    for decorator in [
        "@pytest.mark.parametrize(\"a\", CASES)",
        "@pytest.mark.parametrize(\"a\", [1], indirect=True)",
        "@pytest.mark.parametrize(\"a,b\", [(1, 2), (3,)])",
        "@pytest.mark.parametrize(\"a,b\", [(1, *rest)])",
        "@pytest.mark.parametrize(\"a\", [1], **options)",
        "@pytest.mark.parametrize(\"a\", [1])\n@pytest.mark.parametrize(\"a\", [2])",
        "@pytest.mark.slow",
        // Every row skipped or expected to fail: no passing case is read.
        "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=[pytest.mark.xfail])])",
        // A conditional or unrecognized mark may or may not run the row.
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.skipif(X, reason='r'))])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.xfail(X, reason='r'))])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.xfail(raises=E))])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.slow)])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=other.skip)])",
        // pytest unpacks rows for a list/tuple argnames, even of one name.
        "@pytest.mark.parametrize([\"a\"], [1, 2])",
    ] {
        let source = format!("{decorator}\ndef test_x(a, b=0):\n    pass\n");
        assert_eq!(cases(&source), None, "{decorator}");
    }
}

/// #17845: a row pytest always skips or expects to fail is left out, so
/// activation reads only the rows that run as passing cases.
#[test]
fn unconditionally_skipped_or_xfail_rows_are_left_out() {
    let expected = Some(vec![pairs(&[("a", "1")])]);
    for mark in [
        "pytest.mark.skip",
        "pytest.mark.skip(reason='later')",
        "pytest.mark.skip('later')",
        "pytest.mark.xfail",
        "pytest.mark.xfail(reason='bug', strict=True)",
        "[pytest.mark.slow, pytest.mark.skip]",
        "(pytest.mark.xfail(run=False),)",
        "mark.skip",
    ] {
        let source = format!(
            "@pytest.mark.parametrize(\"a\", [pytest.param(75, marks={mark}, id='x'), 1])\ndef test_x(a):\n    pass\n"
        );
        assert_eq!(cases(&source), expected, "{mark}");
    }
}

#[test]
fn oversized_product_records_nothing() {
    let values = (0..20)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "@pytest.mark.parametrize(\"a\", [{values}])\n@pytest.mark.parametrize(\"b\", [{values}])\ndef test_x(a, b):\n    pass\n"
    );
    assert_eq!(cases(&source), None);
}
