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
//! immutable `let name = (..);` statement of the test's own top-level block
//! that ends before the assertion's line, whose initializer is a tuple
//! literal, and no other pattern, item or `use` anywhere in the test
//! introduces that name. An assertion whose
//! exact operand is such an owner call, and whose resolved input selects the
//! arm, joins the lent selections, so it is credited under the same owner
//! defeats as a constant-row table cell (RIPR-SPEC-0229 decision 7).

use super::reference_scrutinee::ReferenceForm;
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
        if positions
            .iter()
            .all(|(_, projection, _)| projection.is_none())
        {
            return self;
        }
        let positions = positions.clone();
        for test in tests {
            for assertion in &test.assertions {
                if self.let_bound_selects(test, &assertion.text, assertion.line, &positions) {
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
        assertion_line: usize,
        positions: &[(usize, Option<usize>, Option<ReferenceForm>)],
    ) -> bool {
        let Some(before) = line_start_in_body(test, assertion_line) else {
            return false;
        };
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        operands.iter().any(|operand| {
            let operand = operand.trim();
            owner_calls_in(operand, &self.owner, self.method, &self.local_roots, None)
                .into_iter()
                .filter(|call| call.span == (0, operand.len()))
                .any(|call| {
                    let mut arguments = call
                        .arguments
                        .iter()
                        .map(|argument| argument.trim().to_string())
                        .collect::<Vec<_>>();
                    let mut resolved = false;
                    for (position, projection, _) in positions {
                        if projection.is_none() {
                            continue;
                        }
                        let Some(argument) = arguments.get_mut(*position) else {
                            return false;
                        };
                        if let Some(initializer) = let_bound_tuple(&test.body, argument, before) {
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

/// The byte offset in the test body where the assertion's line starts, or
/// `None` for an assertion outside the body (a check helper's) or on the
/// signature line.
fn line_start_in_body(test: &TestSummary, line: usize) -> Option<usize> {
    let relative = line.checked_sub(test.start_line)?;
    if relative == 0 {
        return None;
    }
    let offset = test
        .body
        .split_inclusive('\n')
        .take(relative)
        .map(str::len)
        .sum::<usize>();
    (offset < test.body.len()).then_some(offset)
}

/// The tuple-literal initializer of `name` when the test body binds it
/// exactly once, as `let name = (..);` with a plain immutable pattern, in a
/// statement of the test function's own top-level block that ends at or
/// before `before`, and nothing else in the body introduces `name`: no
/// other pattern, no item named `name` and no `use` that imports or renames
/// to it. A binding in a nested block, or one after the assertion, is out of
/// the call's scope, and a `use .. as name` in the call's block may shadow
/// it, so each refuses.
#[cfg(feature = "lang-rust")]
fn let_bound_tuple(body: &str, name: &str, before: usize) -> Option<String> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };
    if !super::is_identifier(name) {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let tree = parse.tree();
    let top_level = tree
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    let introduces_elsewhere = tree.syntax().descendants().any(|node| {
        if let Some(rename) = ast::Rename::cast(node.clone()) {
            return rename.name().is_some_and(|bound| bound.text() == name);
        }
        if let Some(tree) = ast::UseTree::cast(node.clone()) {
            return tree.rename().is_none()
                && tree
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|imported| imported.text() == name);
        }
        ast::Item::cast(node).is_some_and(|item| {
            item.syntax()
                .children()
                .filter_map(ast::Name::cast)
                .any(|bound| bound.text() == name)
        })
    });
    if introduces_elsewhere {
        return None;
    }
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
    if statement.let_else().is_some()
        || statement.syntax().parent().as_ref() != Some(top_level.syntax())
        || usize::from(statement.syntax().text_range().end()) > before
    {
        return None;
    }
    let ast::Expr::TupleExpr(tuple) = statement.initializer()? else {
        return None;
    };
    Some(tuple.syntax().text().to_string())
}

#[cfg(not(feature = "lang-rust"))]
fn let_bound_tuple(_body: &str, _name: &str, _before: usize) -> Option<String> {
    None
}

#[cfg(all(test, feature = "lang-rust"))]
mod tests;
