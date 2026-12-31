//! The functions of a test's own file that a followed test may call.
//!
//! ```python
//! def check(a, want):
//!     assert has_negative(a) == want
//!
//! def test_zero():
//!     check([0, 1], False)
//! ```
//!
//! Each is a plain synchronous `def` at module level, or a method of the
//! test's own class called through `self`. Its name has one meaning: one
//! definition, no decorator and no other binding in its scope
//! (`altered_helpers`), and no import by that name.

use super::super::super::PythonTest;
use super::super::super::source_facts::parse_module_result;
use super::interpreter::{TestHelper, function_of};
use rustpython_parser::ast::{Mod, Stmt, StmtFunctionDef};

/// The helpers `test` calls, directly or through another one.
pub(super) fn test_helpers(test: &PythonTest) -> Vec<TestHelper> {
    let rebinding = &test.constant_rebinding;
    let mut helpers: Vec<TestHelper> = Vec::new();
    for source in &test.replacing_helpers {
        let Some(definition) = definition_in(test, source) else {
            continue;
        };
        let name = definition.name.as_str();
        let method = definition
            .args
            .args
            .first()
            .is_some_and(|first| first.def.arg.as_str() == "self");
        let one_meaning = !rebinding.altered_helpers.iter().any(|known| known == name)
            && !rebinding.rebinds(name)
            && (method
                || (rebinding.module_bound.iter().any(|bound| bound == name)
                    && test.imports.iter().all(|import| import.alias != name)));
        if let Some(function) = function_of(source, &definition).filter(|_| one_meaning) {
            helpers.push(TestHelper {
                name: name.to_string(),
                method,
                function,
                source: source.clone(),
            });
        }
    }
    // A method and a module function may share a first parameter named `self`.
    let written: Vec<(String, bool)> = helpers
        .iter()
        .map(|helper| (helper.name.clone(), helper.method))
        .collect();
    helpers.retain(|helper| {
        let same =
            |(name, method): &&(String, bool)| *name == helper.name && *method == helper.method;
        written.iter().filter(same).count() == 1
    });
    helpers
}

fn definition_in(test: &PythonTest, source: &str) -> Option<StmtFunctionDef> {
    let Mod::Module(module) = parse_module_result(&test.file, source).ok()? else {
        return None;
    };
    match module.body.into_iter().next()? {
        Stmt::FunctionDef(function) => Some(function),
        _ => None,
    }
}
