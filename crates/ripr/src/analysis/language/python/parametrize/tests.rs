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
        // An xfail or conditionally skipped case may or may not run as a
        // passing case.
        "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=[pytest.mark.xfail])])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.xfail(strict=True))])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.skipif(True, reason=\"r\"))])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=MARKS)])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=my.mark.skip)])",
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.skip, values=1)])",
        // A skipped row still has to fit the argnames.
        "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, 1, marks=pytest.mark.skip)])",
        // Every row skipped leaves no case to record.
        "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=pytest.mark.skip)])",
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

/// An unconditionally skipped `pytest.param` row never runs, so it is left
/// out and the rows that run are still recorded (#17845).
#[test]
fn unconditionally_skipped_param_rows_are_left_out() {
    let expected = Some(vec![pairs(&[("a", "1")]), pairs(&[("a", "3")])]);
    for skipped in [
        "pytest.param(2, marks=pytest.mark.skip)",
        "pytest.param(2, marks=pytest.mark.skip(reason=\"later\"))",
        "pytest.param(2, marks=mark.skip(\"later\"), id=\"two\")",
        "pytest.param(2, marks=[pytest.mark.slow, pytest.mark.skip])",
        "pytest.param(2, marks=(pytest.mark.skip(reason=\"r\"),))",
    ] {
        let source = format!(
            "@pytest.mark.parametrize(\"a\", [1, {skipped}, 3])\ndef test_x(a):\n    pass\n"
        );
        assert_eq!(cases(&source), expected, "{skipped}");
    }
}

fn skips_every_row(source: &str) -> Option<bool> {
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
    Some(every_row_skipped(source, &function.decorator_list, scope))
}

/// Only a table whose every listed row is unconditionally skipped keeps the
/// body from running; an empty table is the separate empty-table control.
#[test]
fn every_row_skipped_needs_each_row_skipped() {
    for (decorator, expected) in [
        (
            "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=pytest.mark.skip)])",
            true,
        ),
        (
            "@pytest.mark.parametrize(\"a\", [1])\n@pytest.mark.parametrize(\"b\", [pytest.param(0, marks=pytest.mark.skip(reason=\"r\"))])",
            true,
        ),
        (
            "@pytest.mark.parametrize(\"a\", [1, pytest.param(0, marks=pytest.mark.skip)])",
            false,
        ),
        (
            "@pytest.mark.parametrize(\"a\", [pytest.param(0, marks=pytest.mark.xfail)])",
            false,
        ),
        ("@pytest.mark.parametrize(\"a\", [])", false),
        (
            "@cases.parametrize(\"a\", [pytest.param(0, marks=pytest.mark.skip)])",
            false,
        ),
    ] {
        let source = format!("{decorator}\ndef test_x(a, b=0):\n    pass\n");
        assert_eq!(skips_every_row(&source), Some(expected), "{decorator}");
    }
}
