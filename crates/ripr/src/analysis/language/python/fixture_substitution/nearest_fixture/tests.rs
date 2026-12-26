#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use rustpython_parser::{Parse, ast::Suite};

fn redefined(source: &str) -> Result<Vec<bool>, String> {
    let suite = Suite::parse(source, "<test>").map_err(|error| error.to_string())?;
    Ok(redefined_later(&suite))
}

/// #21939: every statement is answered in one pass over the suite.
#[test]
fn only_a_later_def_takes_a_name_away() -> Result<(), String> {
    // A `def`, an `async def` or a class whose name a later `def` takes.
    let source = "def a(): pass\nasync def b(): pass\nclass c: pass\nx = 1\n\
                  async def a(): pass\ndef b(): pass\ndef c(): pass\n";
    assert_eq!(
        redefined(source)?,
        [true, true, true, false, false, false, false]
    );
    // The last of three stands; the first two do not.
    assert_eq!(
        redefined("def a(): pass\ndef a(): pass\ndef a(): pass\n")?,
        [true, true, false]
    );
    // An earlier `def`, a later class, a later assignment and a `def` under an
    // `if` take nothing.
    let source = "def a(): pass\nclass a: pass\na = 1\nif flag:\n    def a(): pass\n";
    assert_eq!(redefined(source)?, [false, false, false, false]);
    assert_eq!(redefined("")?, [false; 0]);
    Ok(())
}
