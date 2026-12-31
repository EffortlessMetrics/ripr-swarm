#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which functions of a test file nothing runs, and what they no longer hide.

use super::unrun_functions;
use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::domain::ExposureClass;
use rustpython_parser::ast::Mod;
use std::path::Path;

const TEST: &str = "def test_total():\n    assert total(2) == 4\n";
const CHECK: &str = "def check():\n    assert total(3) == 6\n\n\n";

fn unrun(source: &str) -> Result<Vec<String>, String> {
    let Mod::Module(module) = parse_module_result(Path::new("test_m.py"), source)? else {
        return Err("expected a module".to_string());
    };
    Ok(unrun_functions(source, &module.body).into_iter().collect())
}

#[test]
fn only_a_function_nothing_names_is_unrun() -> Result<(), String> {
    assert_eq!(unrun(&format!("{CHECK}{TEST}"))?, ["check"]);
    assert_eq!(
        unrun(&format!(
            "class Helper:\n    def check(self):\n        pass\n\n\n{TEST}"
        ))?,
        ["check"]
    );
    for source in [
        format!("{CHECK}{TEST}    check()\n"),
        format!("{CHECK}{TEST}\n\nCHECKS = [check]\n"),
        format!("{CHECK}NAME = 'check'\n\n\n{TEST}"),
        format!("{CHECK}{TEST}    globals()['che' + 'ck']()\n"),
        format!("@run\n{CHECK}{TEST}"),
        CHECK.replace("check", "setup_module") + TEST,
        CHECK.replace("check", "pytest_runtest_setup") + TEST,
        format!("class T(Base):\n    def check(self):\n        pass\n\n\n{TEST}"),
        format!("class T:\n    def __call__(self):\n        pass\n\n\n{TEST}"),
    ] {
        assert_eq!(unrun(&source)?, Vec::<String>::new(), "{source}");
    }
    Ok(())
}

/// `total(2)` is 4 with `size * 2` and with `size + 2`, and `total(3)` is not
/// the same: it counts only when a test asks for it.
#[test]
fn an_assertion_that_no_test_runs_is_no_input() -> Result<(), String> {
    let classify = |tests: &str| {
        let (file, new) = (Path::new("src/m.py"), "    return size + 2");
        let source = format!("def total(size):\n{new}\n");
        classify_change_with_context(
            file,
            2,
            new,
            Some("    return size * 2"),
            &extract_owners(file, &source),
            &extract_tests(
                Path::new("tests/test_m.py"),
                &format!("from src.m import total\n\n\n{tests}"),
            ),
            PythonNoBehaviorContext {
                sole_line_replacement: true,
                ..Default::default()
            },
            Some(&source),
        )
        .map(|finding| finding.class)
        .ok_or("the edit must produce a finding")
    };
    let method = "class Helper:\n    def check(self):\n        assert total(3) == 6\n\n\n";
    let inner = "def test_total():\n    def check():\n        assert total(3) == 6\n\n    assert total(2) == 4\n";
    for tests in [
        format!("{CHECK}{TEST}"),
        format!("{method}{TEST}"),
        inner.to_string(),
    ] {
        assert_eq!(classify(&tests)?, ExposureClass::WeaklyExposed, "{tests}");
    }
    for tests in [
        format!("{CHECK}{TEST}    check()\n"),
        format!("{method}{TEST}    Helper().check()\n"),
        format!("{CHECK}{TEST}    assert total(3) == 6\n"),
        format!("{inner}    check()\n"),
        format!("{inner}    locals()['check']()\n"),
    ] {
        assert_eq!(classify(&tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn a_def_is_no_call_of_the_function_it_names() {
    let calls = |body| {
        crate::analysis::language::python::no_behavior::call_arglists_with_offsets(
            body, "check", false,
        )
        .into_iter()
        .map(|(_, arguments)| arguments)
        .collect::<Vec<_>>()
    };
    assert_eq!(calls("def check():\n    pass\ncheck(1)\n"), ["1"]);
    assert_eq!(calls("undef = check(2)\n"), ["2"]);
    assert!(calls("async def  check(n):\n    pass\n").is_empty());
}
