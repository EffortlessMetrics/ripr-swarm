#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::super::source_utils::SourceText;
use super::LaterBindings;
use rustpython_parser::ast::{Mod, Stmt};
use rustpython_parser::{Mode, parse};

fn body(source: &str) -> Result<Vec<Stmt>, String> {
    match parse(source, Mode::Module, "m.py").map_err(|error| error.to_string())? {
        Mod::Module(module) => Ok(module.body),
        _ => Err("expected a module".to_string()),
    }
}

/// Which of the first definitions a later statement rebinds. The lookup
/// asserts every answer against the scan over all later statements.
fn rebound(source: &str, name: &str) -> Result<bool, String> {
    let statements = body(source)?;
    let text = SourceText::new(source);
    let index = statements
        .iter()
        .position(|stmt| matches!(stmt, Stmt::FunctionDef(def) if def.name.as_str() == name))
        .ok_or_else(|| format!("no def {name}"))?;
    Ok(LaterBindings::of(&statements).rebound_later(&statements, index, name, &text))
}

#[test]
fn a_later_binding_of_the_name_rebinds_it() -> Result<(), String> {
    for later in [
        "def test_a(): pass",
        "test_a = None",
        "import test_a",
        "import x as test_a",
        "from m import test_a",
        "del test_a",
        "for test_a in range(2): pass",
        "(test_b, test_a) = (1, 2)",
    ] {
        let source = format!("def test_a(): pass\ndef test_other(): pass\n{later}\n");
        assert!(rebound(&source, "test_a")?, "{later}");
    }
    Ok(())
}

#[test]
fn a_binding_that_reads_the_earlier_definition_or_only_precedes_it_does_not() -> Result<(), String>
{
    for source in [
        "def test_a(): pass\ntest_a = mark(test_a)\n",
        "test_a = None\ndef test_a(): pass\n",
        "def test_a(): pass\ndef test_b(): pass\n",
        "def test_a(): pass\nx = 'test_a'\n",
    ] {
        assert!(!rebound(source, "test_a")?, "{source}");
    }
    Ok(())
}
