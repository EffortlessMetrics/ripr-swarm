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
use oxc_ast::ast::{FormalParameters, FunctionBody};
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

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

    /// Both sources, when one line more or one line less is all that sets the
    /// versions apart.
    pub(crate) fn one_line_apart(&self) -> Option<(&str, &str)> {
        let (old, new) = (self.old.split('\n').count(), self.new.split('\n').count());
        let (shorter, longer) = if old + 1 == new {
            (&self.old, &self.new)
        } else if new + 1 == old {
            (&self.new, &self.old)
        } else {
            return None;
        };
        let same = shorter
            .split('\n')
            .zip(longer.split('\n'))
            .take_while(|(left, right)| left == right)
            .count();
        shorter
            .split('\n')
            .skip(same)
            .eq(longer.split('\n').skip(same + 1))
            .then_some((&*self.old, &*self.new))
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

/// What the changed lines of one owner share: the asserted calls, each once,
/// and whether each version of the module can give their expected texts.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    calls: Vec<pieces::AssertedCall>,
    /// The first candidate that asserts each call.
    candidates: Vec<usize>,
    old: Vec<Option<bool>>,
    new: Vec<Option<bool>>,
}

impl Reading {
    fn of(
        owner: &TypeScriptOwner,
        versions: &Versions,
        candidates: &[TypeScriptRelatedCandidate<'_>],
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Self {
        let mut known = BTreeSet::new();
        let mut reading = Self::default();
        for (index, candidate) in candidates.iter().enumerate() {
            for call in asserted_calls(candidate, owner, alias_map, workspace_root) {
                if known.insert(call.clone()) {
                    reading.calls.push(call);
                    reading.candidates.push(index);
                }
            }
        }
        if !reading.calls.is_empty() {
            let can_give = |source: &str, lines| {
                pieces::can_give(&owner.file, source, (&owner.name, lines), &reading.calls)
            };
            let old = can_give(&versions.old, None);
            let new = can_give(&versions.new, Some(owner.start_line..=owner.end_line));
            reading.old = old;
            reading.new = new;
        }
        reading
    }
}

/// The index in `candidates` of the first test with an exact assertion that
/// passes on one version and fails on the other because of `row`.
pub(super) fn observer(
    owner: &TypeScriptOwner,
    (versions, reading): (&Versions, &OnceLock<Reading>),
    row: Row,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    checks: Option<TsReturnsExpected<'_>>,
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
    let reading =
        reading.get_or_init(|| Reading::of(owner, versions, candidates, alias_map, workspace_root));
    if reading.calls.is_empty() {
        return None;
    }
    let differ = |index: usize, one: &[Option<bool>], other: &[Option<bool>]| {
        matches!(
            (one.get(index), other.get(index)),
            (Some(Some(one)), Some(Some(other))) if one != other
        )
    };
    let row = without.map(|without| {
        let whole = if matches!(row, Row::Deleted(_)) {
            &reading.old
        } else {
            &reading.new
        };
        let without = pieces::can_give(&owner.file, &without, (&owner.name, None), &reading.calls);
        (whole, without)
    });
    reading
        .calls
        .iter()
        .enumerate()
        .find(|(index, call)| {
            differ(*index, &reading.old, &reading.new)
                && row
                    .as_ref()
                    .is_none_or(|(whole, without)| differ(*index, whole, without))
                // #22431: the text can occur in just one version and still
                // belong to an arm this particular call never takes.
                && !checks.is_some_and(|checks| {
                    checks.rejects(&call.arguments, &call.expected, call.settles_subject, call.result)
                })
        })
        .and_then(|(index, _)| reading.candidates.get(index).copied())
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
    let mut plain: Option<Vec<String>> = None;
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
            let (arguments, result) =
                ts_observed_owner_call(test, assertion, &names, owner, &receivers)?;
            let observed = assertion.observed_expression.as_deref()?.trim();
            plain
                .get_or_insert_with(|| assertions_that_run(test))
                .iter()
                .any(|text| text.contains(observed) && text.contains(expected.trim()))
                .then_some(pieces::AssertedCall {
                    arguments,
                    expected,
                    settles_subject: assertion.settles_subject,
                    result,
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

/// The assertions the test always gets to, as written: statements of the test
/// callback itself, when no statement there branches, leaves early, assigns or
/// may skip the test.
fn assertions_that_run(test: &TypeScriptTest) -> Vec<String> {
    parse_on_worker(&test.file, &test.body_text, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let [Statement::ExpressionStatement(registration)] = parsed.program.body.as_slice() else {
            return None;
        };
        let Expression::CallExpression(registration) =
            registration.expression.get_inner_expression()
        else {
            return None;
        };
        // `test.fails` passes when the assertion does not.
        let callee = registration.callee.span();
        if !parsed.errors.is_empty()
            || source[callee.start as usize..callee.end as usize].contains(".fail")
        {
            return None;
        }
        let (params, body) = registration.arguments.iter().find_map(|argument| {
            match argument.as_expression()? {
                Expression::ArrowFunctionExpression(arrow) => Some((&arrow.params, &arrow.body)),
                Expression::FunctionExpression(function) => {
                    Some((&function.params, function.body.as_ref()?))
                }
                _ => None,
            }
        })?;
        if Skips::may_skip(params, body, source) {
            return None;
        }
        plain_assertions(&body.statements, source)
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

fn plain_assertions(statements: &[Statement<'_>], source: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    for statement in statements {
        match statement {
            Statement::ExpressionStatement(statement) => {
                if matches!(statement.expression, Expression::AssignmentExpression(_)) {
                    return None;
                }
                let span = statement.span;
                let text = &source[span.start as usize..span.end as usize];
                let call = text.strip_prefix("await ").unwrap_or(text).trim_start();
                if ["expect", "assert"]
                    .iter()
                    .any(|name| call.starts_with(name))
                {
                    found.push(text.to_string());
                }
            }
            Statement::VariableDeclaration(_)
            | Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_) => {}
            _ => return None,
        }
    }
    Some(found)
}

/// A test callback that may skip its own test: it calls `skip()`, `this.skip()`
/// or `context.skip()`, or hands its context to other code.
struct Skips<'a> {
    /// The callback's first parameter, when it is one name.
    context: Option<&'a str>,
    /// Where that name stands as the object of a member or as the callee.
    plain_uses: BTreeSet<u32>,
    uses: BTreeSet<u32>,
    calls_skip: bool,
}

impl<'a> Skips<'a> {
    fn may_skip(
        params: &'a FormalParameters<'a>,
        body: &'a FunctionBody<'a>,
        source: &str,
    ) -> bool {
        let written = params.span;
        // `({ skip }) =>` or `({ skip: leave }) =>`
        if source[written.start as usize..written.end as usize].contains("skip")
            || params.rest.is_some()
        {
            return true;
        }
        let mut reader = Self {
            context: params
                .items
                .first()
                .and_then(|first| first.pattern.get_identifier_name())
                .map(|name| name.as_str()),
            plain_uses: BTreeSet::new(),
            uses: BTreeSet::new(),
            calls_skip: false,
        };
        reader.visit_function_body(body);
        reader.calls_skip || reader.uses != reader.plain_uses
    }

    fn plain(&mut self, value: &Expression<'a>) {
        if let Expression::Identifier(name) = value.get_inner_expression()
            && self.context == Some(name.name.as_str())
        {
            self.plain_uses.insert(name.span.start);
        }
    }
}

impl<'a> Visit<'a> for Skips<'a> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::IdentifierReference(name) => {
                self.calls_skip |= name.name == "skip";
                if self.context == Some(name.name.as_str()) {
                    self.uses.insert(name.span.start);
                }
            }
            AstKind::StaticMemberExpression(member) => {
                self.calls_skip |= member.property.name == "skip";
                self.plain(&member.object);
            }
            AstKind::CallExpression(call) => self.plain(&call.callee),
            _ => {}
        }
    }
}
