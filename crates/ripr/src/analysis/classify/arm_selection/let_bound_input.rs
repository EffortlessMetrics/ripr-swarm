//! #17419 (4b): a projected tuple scrutinee (`match (a.1, b.1)`) whose
//! owner call passes names the test bound with `let` to tuple literals:
//!
//! ```text
//! let a = (3, None);
//! let b = (0, Some(0));
//! assert_eq!(mul(a, b), expected);
//! ```
//!
//! This is the shape `ripr agent stub` prints for such an arm. A name reads
//! as its initializer only when the test binds it exactly once, by a plain
//! immutable `let name = (..);` whose initializer is a tuple literal, and no
//! other pattern anywhere in the test binds that name. An assertion whose
//! exact operand is such an owner call, and whose resolved input selects the
//! arm, joins the lent selections, so it is credited under the same owner
//! defeats as a constant-row table cell (RIPR-SPEC-0229 decision 7).

use super::{ArmSelection, ArmSelector, ScrutineeBinding, owner_calls_in, tuple_scrutinee};
use crate::analysis::rust_index::TestSummary;

impl ArmSelector {
    /// Keeps each related test's assertion that selects this arm through
    /// `let`-bound tuple arguments.
    pub(in crate::analysis) fn with_let_bound_inputs<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
    ) -> Self {
        let ScrutineeBinding::Tuple(positions) = &self.binding else {
            return self;
        };
        if positions.iter().all(|(_, projection)| projection.is_none()) {
            return self;
        }
        let positions = positions.clone();
        for test in tests {
            for assertion in &test.assertions {
                if self.let_bound_selects(test, &assertion.text, &positions) {
                    self.lent_selections.insert((
                        test.file.clone(),
                        test.start_line,
                        test.name.clone(),
                        assertion.line,
                        assertion.text.clone(),
                    ));
                }
            }
        }
        self
    }

    fn let_bound_selects(
        &self,
        test: &TestSummary,
        assertion_text: &str,
        positions: &[(usize, Option<usize>)],
    ) -> bool {
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        operands.iter().any(|operand| {
            let operand = operand.trim();
            owner_calls_in(operand, &self.owner, self.method, &self.local_roots)
                .into_iter()
                .filter(|call| call.span == (0, operand.len()))
                .any(|call| {
                    let mut arguments = call
                        .arguments
                        .iter()
                        .map(|argument| argument.trim().to_string())
                        .collect::<Vec<_>>();
                    let mut resolved = false;
                    for (position, projection) in positions {
                        if projection.is_none() {
                            continue;
                        }
                        let Some(argument) = arguments.get_mut(*position) else {
                            return false;
                        };
                        if let Some(initializer) = let_bound_tuple(&test.body, argument) {
                            *argument = initializer;
                            resolved = true;
                        }
                    }
                    if !resolved {
                        return false;
                    }
                    let arguments = arguments.iter().map(String::as_str).collect::<Vec<_>>();
                    tuple_scrutinee::call_tuple_input(&arguments, positions).is_some_and(|input| {
                        !self.input_import_ambiguous(test, &input)
                            && self.judge(&input) == ArmSelection::Selects
                    })
                })
        })
    }
}

/// The tuple-literal initializer of `name` when the test body binds it
/// exactly once, as `let name = (..);` with a plain immutable pattern.
#[cfg(feature = "lang-rust")]
fn let_bound_tuple(body: &str, name: &str) -> Option<String> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };
    if !super::is_identifier(name) {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let tree = parse.tree();
    let mut bindings = tree
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
    let pattern = bindings.next()?;
    if bindings.next().is_some()
        || pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || pattern.pat().is_some()
    {
        return None;
    }
    let statement = ast::LetStmt::cast(pattern.syntax().parent()?)?;
    if statement.let_else().is_some() {
        return None;
    }
    let ast::Expr::TupleExpr(tuple) = statement.initializer()? else {
        return None;
    };
    Some(tuple.syntax().text().to_string())
}

#[cfg(not(feature = "lang-rust"))]
fn let_bound_tuple(_body: &str, _name: &str) -> Option<String> {
    None
}

#[cfg(all(test, feature = "lang-rust"))]
mod tests {
    use super::let_bound_tuple;

    #[test]
    fn a_name_bound_once_to_a_tuple_literal_reads_as_it() {
        let body = "fn t() {\n    let a = (3, None);\n    let b = (0, Some(0));\n    assert_eq!(mul(a, b), (0, Some(0)));\n}";
        assert_eq!(let_bound_tuple(body, "a").as_deref(), Some("(3, None)"));
        assert_eq!(let_bound_tuple(body, "b").as_deref(), Some("(0, Some(0))"));
    }

    #[test]
    fn a_rebound_mutable_or_computed_name_does_not_resolve() {
        let shadowed = "fn t() {\n    let a = (3, None);\n    let a = (3, Some(1));\n    f(a);\n}";
        assert_eq!(let_bound_tuple(shadowed, "a"), None);
        let pattern = "fn t() {\n    let a = (3, None);\n    if let Some(a) = g() { f(a); }\n}";
        assert_eq!(let_bound_tuple(pattern, "a"), None);
        let closure = "fn t() {\n    let a = (3, None);\n    let h = |a: (u8, u8)| f(a);\n}";
        assert_eq!(let_bound_tuple(closure, "a"), None);
        let mutable = "fn t() {\n    let mut a = (3, None);\n    a.1 = Some(0);\n    f(a);\n}";
        assert_eq!(let_bound_tuple(mutable, "a"), None);
        let computed = "fn t() {\n    let a = make();\n    f(a);\n}";
        assert_eq!(let_bound_tuple(computed, "a"), None);
        let unbound = "fn t() {\n    f(a);\n}";
        assert_eq!(let_bound_tuple(unbound, "a"), None);
    }
}
