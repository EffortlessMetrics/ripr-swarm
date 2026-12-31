//! Whether a test uses what its file imports from the changed class's module
//! (#23007).
//!
//! ```python
//! import m                    # the module of the changed `Seq.stream`
//! from graph import Graph
//!
//! def test_a():
//!     app = Graph()
//!     assert app.stream({"mode": 0}) == [{"mode": 0}]
//! ```
//!
//! The import belongs to another test of the file. It ties `test_a` to `Seq`
//! only when `test_a` names it, or names something this reader cannot explain:
//! a fixture, `self`, a helper or a value of the file.

use super::super::admission::{bound_names, mentions_word};
use super::super::call_failure::builtin;
use super::super::module_constants::visit_exprs_in_statements;
use super::super::related_tests::{import_source_module_matches_owner, imports_owner_module};
use super::super::{PythonImport, PythonOwner, PythonTest};
use rustpython_parser::ast::{Expr, ExprContext};
use std::collections::BTreeSet;

/// Builtins that may take a name of the file by its text.
const LOOKUPS: [&str; 5] = ["eval", "exec", "globals", "vars", "__import__"];

/// `false` when every name the test reads is its own, a builtin, or imported
/// from a module other than `owner`'s, so an import of `owner`'s module above
/// it serves another test.
pub(super) fn may_use_the_owner_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    let Some((parameters, body)) = super::parse_test_function_scope(&test.body_text) else {
        return true;
    };
    // A parameter that no table fills is a fixture.
    if !parameters
        .iter()
        .all(|name| test.direct_parametrized.contains(name))
    {
        return true;
    }
    let of_owner = |import: &PythonImport| {
        imports_owner_module(import, owner)
            || import_source_module_matches_owner(import, owner, &test.file)
    };
    let decorated = |import: &PythonImport| {
        test.decorators
            .iter()
            .any(|text| mentions_word(text, &import.alias))
    };
    if test
        .decorators
        .iter()
        .any(|text| text.contains("usefixtures"))
        || test
            .imports
            .iter()
            .any(|import| of_owner(import) && decorated(import))
    {
        return true;
    }
    let mut own: BTreeSet<String> = parameters.into_iter().collect();
    bound_names(&body, &mut own);
    let mut reads: BTreeSet<String> = BTreeSet::new();
    visit_exprs_in_statements(&body, &mut |expr| {
        if let Expr::Name(name) = expr {
            match name.ctx {
                ExprContext::Load => reads.insert(name.id.to_string()),
                _ => own.insert(name.id.to_string()),
            };
        }
    });
    reads.iter().any(|name| {
        let mut imports = test
            .imports
            .iter()
            .filter(|import| import.alias == *name)
            .peekable();
        if imports.peek().is_some() {
            imports.any(of_owner)
        } else {
            LOOKUPS.contains(&name.as_str()) || !own.contains(name) && !builtin(name)
        }
    })
}
