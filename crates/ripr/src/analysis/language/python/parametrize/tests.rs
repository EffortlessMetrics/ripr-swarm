#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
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
fn uncertain_shapes_record_nothing() {
    for decorator in [
        "@pytest.mark.parametrize(\"a\", CASES)",
        "@pytest.mark.parametrize(\"a\", [1], indirect=True)",
        "@pytest.mark.parametrize(\"a,b\", [(1, 2), (3,)])",
        "@pytest.mark.parametrize(\"a,b\", [(1, *rest)])",
        "@pytest.mark.parametrize(\"a\", [1], **options)",
        "@pytest.mark.parametrize(\"a\", [1])\n@pytest.mark.parametrize(\"a\", [2])",
        "@pytest.mark.slow",
        // A skipped or xfail case may never run as a passing case.
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.skip)])",
        "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=[pytest.mark.xfail])])",
        // pytest unpacks rows for a list/tuple argnames, even of one name.
        "@pytest.mark.parametrize([\"a\"], [1, 2])",
    ] {
        let source = format!("{decorator}\ndef test_x(a, b=0):\n    pass\n");
        assert_eq!(cases(&source), None, "{decorator}");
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
