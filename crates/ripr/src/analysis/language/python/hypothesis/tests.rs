#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;
use rustpython_parser::ast::Stmt;

fn function(source: &str) -> Option<ast::StmtFunctionDef> {
    let module = super::super::source_facts::parse_module(std::path::Path::new("t.py"), source)?;
    let ast::Mod::Module(module) = module else {
        return None;
    };
    match module.body.into_iter().last() {
        Some(Stmt::FunctionDef(function)) => Some(function),
        _ => None,
    }
}

fn given_names(source: &str) -> Vec<String> {
    function(source)
        .map(|f| given_parameter_names(&f.args, &f.decorator_list))
        .unwrap_or_default()
}

fn examples(source: &str, imports: &[PythonImport]) -> Option<Vec<Vec<(String, String)>>> {
    let f = function(source)?;
    example_cases(source, &f.args, &f.decorator_list, imports).map(|found| {
        found
            .cases
            .into_iter()
            .map(|case| case.into_iter().collect())
            .collect()
    })
}

#[test]
fn positional_strategies_fill_the_rightmost_parameters() {
    assert_eq!(
        given_names("@given(st.integers())\ndef test_a(tmp_path, x):\n    pass\n"),
        vec!["x".to_string()]
    );
    assert_eq!(
        given_names("@given(st.integers(), st.integers())\ndef test_a(self, lo, hi):\n    pass\n"),
        vec!["hi".to_string(), "lo".to_string()]
    );
}

#[test]
fn keyword_strategies_fill_the_parameters_they_name() {
    assert_eq!(
        given_names("@hypothesis.given(x=st.integers())\ndef test_a(capsys, x):\n    pass\n"),
        vec!["x".to_string()]
    );
}

#[test]
fn a_test_without_given_supplies_nothing() {
    assert!(given_names("@example(1)\ndef test_a(x):\n    pass\n").is_empty());
    assert!(given_names("def test_a(x):\n    pass\n").is_empty());
}

fn phase_imports() -> Vec<PythonImport> {
    vec![PythonImport {
        imported: "Phase".to_string(),
        alias: "Phase".to_string(),
        source_module: "hypothesis".to_string(),
    }]
}

#[test]
fn example_rows_bind_the_given_parameters() {
    let source = "@given(st.integers(0, 100))\n@example(49)\n@example(score=50)\ndef test_a(score):\n    pass\n";
    assert_eq!(
        examples(source, &[]),
        Some(vec![
            vec![("score".to_string(), "49".to_string())],
            vec![("score".to_string(), "50".to_string())],
        ])
    );
}

#[test]
fn chained_examples_and_examples_without_given_record_no_row() {
    assert_eq!(
        examples(
            "@given(st.integers())\n@example(1).xfail()\ndef test_a(x):\n    pass\n",
            &[]
        ),
        None
    );
    assert_eq!(
        examples("@example(1)\ndef test_a(x):\n    pass\n", &[]),
        None
    );
    assert_eq!(
        examples(
            "@given(st.integers())\n@example(1, 2)\ndef test_a(x):\n    pass\n",
            &[]
        ),
        None
    );
}

#[test]
fn positional_example_values_fill_the_rightmost_parameters() {
    // Hypothesis zips `@example(5)` with the last parameter, whatever
    // `@given` supplies.
    assert_eq!(
        examples(
            "@given(st.integers(), st.integers())\n@example(5)\ndef test_a(lo, hi):\n    pass\n",
            &[],
        ),
        Some(vec![vec![("hi".to_string(), "5".to_string())]])
    );
}

#[test]
fn examples_withheld_when_settings_omit_explicit_phase() {
    let source = "@settings(phases=[Phase.generate])\n@given(st.integers(0, 100))\n@example(49)\ndef test_a(score):\n    pass\n";
    assert_eq!(examples(source, &phase_imports()), None);
}

#[test]
fn examples_admitted_when_settings_include_explicit_phase() {
    let source = "@settings(phases=[Phase.generate, Phase.explicit])\n@given(st.integers(0, 100))\n@example(49)\ndef test_a(score):\n    pass\n";
    assert_eq!(
        examples(source, &phase_imports()),
        Some(vec![vec![("score".to_string(), "49".to_string())]])
    );
}

#[test]
fn settings_below_given_still_governs_examples() {
    let source = "@given(st.integers(0, 100))\n@settings(phases=[Phase.generate])\n@example(49)\ndef test_a(score):\n    pass\n";
    assert_eq!(examples(source, &phase_imports()), None);
}

#[test]
fn unresolved_phases_withhold_examples() {
    let source = "@settings(phases=enabled_phases())\n@given(st.integers())\n@example(1)\ndef test_a(x):\n    pass\n";
    assert_eq!(examples(source, &[]), None);
}

#[test]
fn shadowed_phase_name_withholds_examples() {
    let source = "@settings(phases=[Phase.generate])\n@given(st.integers())\n@example(1)\ndef test_a(x):\n    pass\n";
    assert_eq!(examples(source, &[]), None);
}

#[test]
fn aliased_settings_decorator_governs_examples() {
    let source = "@config(phases=[Phase.generate])\n@given(st.integers(0, 100))\n@example(50)\ndef test_a(score):\n    pass\n";
    let mut imports = phase_imports();
    imports.push(PythonImport {
        imported: "settings".to_string(),
        alias: "config".to_string(),
        source_module: "hypothesis".to_string(),
    });
    assert_eq!(examples(source, &imports), None);
}

#[test]
fn expanded_settings_keywords_withhold_examples() {
    let source = "@settings(**{'phases': [Phase.generate]})\n@given(st.integers(0, 100))\n@example(50)\ndef test_a(score):\n    pass\n";
    assert_eq!(examples(source, &phase_imports()), None);
}

#[test]
fn changing_only_settings_phases_toggles_example_rows() {
    let base = "@given(st.integers(0, 100))\n@example(50)\ndef test_a(score):\n    pass\n";
    let disabled = format!("@settings(phases=[Phase.generate])\n{base}");
    let enabled = format!("@settings(phases=[Phase.explicit, Phase.generate])\n{base}");
    let imports = phase_imports();
    assert_eq!(examples(&disabled, &imports), None);
    assert_eq!(
        examples(&enabled, &imports),
        Some(vec![vec![("score".to_string(), "50".to_string())]])
    );
}
