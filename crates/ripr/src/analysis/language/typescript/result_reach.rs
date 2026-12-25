//! RIPR-SPEC-0243, changed-line shapes: an exact assertion that only one
//! version of the changed line can satisfy (#21009, #21141).
//!
//! ```js
//! if (opts.path) {
//!   str += "; Path=" + opts.path; // changed to "; path="
//! }
//! ```
//!
//! `expect(serialize("a", "b", { path: "/x" })).toBe("a=b; Path=/x")` passes
//! on one version. The other one builds its result from `=`, `; path=` and
//! the texts of the call's arguments, and no run of those spells the expected
//! value. So the assertion fails there.
//!
//! [`pieces`] reads what a version can build its result from. It follows only
//! values that reach a `return`, ignores conditions and order, and gives up on
//! anything it does not know: an import, an unlisted function or method, an
//! argument that is not a literal written in the assertion. Both versions are
//! read. When neither can give the expected value the reading is wrong
//! somewhere, and when both can, the assertion shows nothing.

mod pieces;

use super::returned_value_witness::strict_primitive_equality;
use super::*;
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;
use std::sync::Arc;

/// The module before and after the edit under one changed line.
#[derive(Clone, Debug)]
pub(crate) struct Versions {
    old: Arc<str>,
    new: Arc<str>,
}

impl Versions {
    pub(crate) fn new(old: Arc<str>, new: Arc<str>) -> Self {
        Self { old, new }
    }

    pub(super) fn old_source(&self) -> &str {
        &self.old
    }

    pub(super) fn new_source(&self) -> &str {
        &self.new
    }
}

/// The changed line under classification.
#[derive(Clone, Copy, Debug)]
pub(super) enum Row {
    /// The edit replaced one line and nothing else.
    Replaced,
    /// One added line of a larger edit, by its number in the new module.
    Added(usize),
    /// One deleted line of a larger edit, by its number in the old module.
    Deleted(usize),
}

/// The index in `candidates` of the first test with an exact assertion that
/// passes on one version and fails on the other because of `row`.
pub(super) fn observer(
    owner: &TypeScriptOwner,
    versions: &Versions,
    row: Row,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    if owner.class_name.is_some() || versions.old == versions.new {
        return None;
    }
    // The version without the row, for one row of a larger edit. The edit as
    // a whole must be seen as well: it may have only moved the text.
    let without = match row {
        Row::Replaced => None,
        Row::Added(line) => Some(without_row(&owner.file, &versions.new, line)?),
        Row::Deleted(line) => Some(without_row(&owner.file, &versions.old, line)?),
    };
    let calls: Vec<(usize, pieces::AssertedCall)> = candidates
        .iter()
        .enumerate()
        .flat_map(|(index, candidate)| {
            asserted_calls(candidate, owner, alias_map, workspace_root)
                .into_iter()
                .map(move |call| (index, call))
        })
        .collect();
    if calls.is_empty() {
        return None;
    }
    let asserted: Vec<pieces::AssertedCall> = calls.iter().map(|(_, call)| call.clone()).collect();
    let lines = owner.start_line..=owner.end_line;
    let can_give = |source: &str, lines| {
        pieces::can_give(&owner.file, source, (&owner.name, lines), &asserted)
    };
    let old = can_give(&versions.old, None);
    let new = can_give(&versions.new, Some(lines));
    let differ = |index: usize, one: &[Option<bool>], other: &[Option<bool>]| {
        matches!(
            (one.get(index), other.get(index)),
            (Some(Some(one)), Some(Some(other))) if one != other
        )
    };
    let row = without.map(|without| {
        let whole = if matches!(row, Row::Deleted(_)) {
            &old
        } else {
            &new
        };
        (whole, can_give(&without, None))
    });
    calls
        .iter()
        .enumerate()
        .find(|(index, _)| {
            differ(*index, &old, &new)
                && row
                    .as_ref()
                    .is_none_or(|(whole, without)| differ(*index, whole, without))
        })
        .map(|(_, (candidate, _))| *candidate)
}

/// The owner calls whose whole result a test always compares with a text.
fn asserted_calls(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<pieces::AssertedCall> {
    let test = candidate.test;
    if !candidate.relation.uses_oracle()
        || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        || ["spyOn", "stubGlobal", "mock"]
            .iter()
            .any(|replaces| test.body_text.contains(replaces))
    {
        return Vec::new();
    }
    let receivers = unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
    let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
    test.assertions
        .iter()
        .filter(|assertion| {
            assertion.oracle_kind == OracleKind::ExactValue
                && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && strict_primitive_equality(assertion)
                && assertion.mock_payload.is_none()
                && assertion.error_payload.is_none()
                && assertion
                    .rendered_call
                    .as_deref()
                    .is_none_or(|call| !call.contains(".rejects") && !call.contains(".not"))
        })
        .filter_map(|assertion| {
            let expected = assertion.expected_value_or_variant.clone()?;
            if !expected.trim_start().starts_with(['"', '\'']) {
                return None;
            }
            let arguments =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)?;
            always_runs(test, assertion, &expected).then_some(pieces::AssertedCall {
                arguments,
                expected,
            })
        })
        .collect()
}

/// `source` with the row blanked, when the row is a whole statement that
/// decides nothing: with `if (x) return "one";` or `x ? "one" : ""` one test
/// shows only one way.
fn without_row(file: &Path, source: &str, line: usize) -> Option<String> {
    struct Decisions {
        row: std::ops::Range<usize>,
        found: bool,
    }
    impl<'a> Visit<'a> for Decisions {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            self.found |= matches!(
                kind,
                AstKind::ConditionalExpression(_)
                    | AstKind::LogicalExpression(_)
                    | AstKind::IfStatement(_)
                    | AstKind::SwitchStatement(_)
                    | AstKind::SwitchCase(_)
                    | AstKind::ForStatement(_)
                    | AstKind::ForInStatement(_)
                    | AstKind::ForOfStatement(_)
                    | AstKind::WhileStatement(_)
                    | AstKind::DoWhileStatement(_)
                    | AstKind::Function(_)
                    | AstKind::ArrowFunctionExpression(_)
            ) && self.row.contains(&(kind.span().start as usize));
        }
    }
    let start = match line.checked_sub(1)? {
        0 => 0,
        before => source.match_indices('\n').nth(before - 1)?.0 + 1,
    };
    let row = start..start + source.get(start..)?.lines().next()?.len();
    let decides = parse_on_worker(file, source, {
        let row = row.clone();
        move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let mut decisions = Decisions {
                row,
                found: parsed.panicked || !parsed.errors.is_empty(),
            };
            decisions.visit_program(&parsed.program);
            decisions.found
        }
    })
    .ok()?;
    (!decides).then(|| format!("{}{}", &source[..row.start], &source[row.end..]))
}

/// Whether the test always gets to the assertion: it is a statement of the
/// test callback itself, and no statement there branches, leaves early or
/// assigns.
fn always_runs(test: &TypeScriptTest, assertion: &TypeScriptAssertion, expected: &str) -> bool {
    let Some(observed) = assertion.observed_expression.clone() else {
        return false;
    };
    let expected = expected.to_string();
    parse_on_worker(
        &test.file,
        &test.body_text,
        move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let [Statement::ExpressionStatement(registration)] = parsed.program.body.as_slice()
            else {
                return false;
            };
            let Expression::CallExpression(registration) =
                registration.expression.get_inner_expression()
            else {
                return false;
            };
            // `test.fails` passes when the assertion does not.
            let callee = registration.callee.span();
            if !parsed.errors.is_empty()
                || source[callee.start as usize..callee.end as usize].contains(".fail")
            {
                return false;
            }
            registration
                .arguments
                .iter()
                .find_map(|argument| match argument.as_expression()? {
                    Expression::ArrowFunctionExpression(arrow) => Some(&arrow.body),
                    Expression::FunctionExpression(function) => function.body.as_ref(),
                    _ => None,
                })
                .is_some_and(|body| asserts_plainly(&body.statements, source, &observed, &expected))
        },
    )
    .unwrap_or(false)
}

fn asserts_plainly(
    statements: &[Statement<'_>],
    source: &str,
    observed: &str,
    expected: &str,
) -> bool {
    let mut found = false;
    for statement in statements {
        match statement {
            Statement::ExpressionStatement(statement) => {
                if matches!(statement.expression, Expression::AssignmentExpression(_)) {
                    return false;
                }
                let span = statement.span;
                let text = &source[span.start as usize..span.end as usize];
                let call = text.strip_prefix("await ").unwrap_or(text).trim_start();
                found |= ["expect", "assert"]
                    .iter()
                    .any(|name| call.starts_with(name))
                    && text.contains(observed.trim())
                    && text.contains(expected.trim());
            }
            Statement::VariableDeclaration(_)
            | Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_) => {}
            _ => return false,
        }
    }
    found
}
