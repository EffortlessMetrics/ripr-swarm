//! Control-flow readings behind the environment rule (#18640, follow-up to
//! #17987): where a test body can return early on an environment condition,
//! and whether an arm of an environment branch asserts on every path.
//!
//! Both walk statements only. A `return` inside a callback or a nested
//! function belongs to that function and is never reached here.

use super::super::oracle::{constant_condition_value, statement_completes_abruptly};
use super::outside::decides_from_outside;
use super::{if_reads_environment, is_empty_array_literal, switch_reads_environment};
use oxc_ast::ast::{Expression, Statement};
use oxc_span::GetSpan;

/// The statements nested directly in `stmt`, in source order.
fn child_statements<'b, 'a>(stmt: &'b Statement<'a>) -> Vec<&'b Statement<'a>> {
    match stmt {
        Statement::BlockStatement(block) => block.body.iter().collect(),
        Statement::IfStatement(if_stmt) => std::iter::once(&if_stmt.consequent)
            .chain(if_stmt.alternate.as_ref())
            .collect(),
        Statement::WhileStatement(loop_stmt) => vec![&loop_stmt.body],
        Statement::DoWhileStatement(loop_stmt) => vec![&loop_stmt.body],
        Statement::ForStatement(loop_stmt) => vec![&loop_stmt.body],
        Statement::ForInStatement(loop_stmt) => vec![&loop_stmt.body],
        Statement::ForOfStatement(loop_stmt) => vec![&loop_stmt.body],
        Statement::LabeledStatement(labeled) => vec![&labeled.body],
        Statement::WithStatement(with_stmt) => vec![&with_stmt.body],
        Statement::SwitchStatement(switch) => switch
            .cases
            .iter()
            .flat_map(|case| case.consequent.iter())
            .collect(),
        Statement::TryStatement(try_stmt) => try_stmt
            .block
            .body
            .iter()
            .chain(
                try_stmt
                    .handler
                    .iter()
                    .flat_map(|handler| handler.body.body.iter()),
            )
            .chain(
                try_stmt
                    .finalizer
                    .iter()
                    .flat_map(|finalizer| finalizer.body.iter()),
            )
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether `stmt` holds a `return` at any statement depth.
fn can_return(stmt: &Statement<'_>) -> bool {
    #[cfg(test)]
    super::RETURN_READS.set(super::RETURN_READS.get() + 1);
    matches!(stmt, Statement::ReturnStatement(_))
        || child_statements(stmt).into_iter().any(can_return)
}

/// Whether `stmt` holds a jump that can skip the statements after it: a
/// `return` at any statement depth, or a `break` or `continue` that leaves
/// `stmt` itself. An unlabeled `break` inside a loop or `switch` nested in
/// `stmt`, and an unlabeled `continue` inside a nested loop, only leave that
/// construct; a labeled jump is counted wherever it sits. A `throw` is left
/// out because it fails the test instead of skipping the assertion.
fn can_jump_past(stmt: &Statement<'_>) -> bool {
    can_escape(stmt, false, false)
}

/// `in_loop` and `in_breakable` say whether a loop (for `continue`) or a
/// loop or `switch` (for `break`) inside the statement under test encloses
/// `stmt`.
fn can_escape(stmt: &Statement<'_>, in_loop: bool, in_breakable: bool) -> bool {
    let (in_loop, in_breakable) = match stmt {
        Statement::ReturnStatement(_) => return true,
        Statement::BreakStatement(jump) => return jump.label.is_some() || !in_breakable,
        Statement::ContinueStatement(jump) => return jump.label.is_some() || !in_loop,
        Statement::ForStatement(_)
        | Statement::ForInStatement(_)
        | Statement::ForOfStatement(_)
        | Statement::WhileStatement(_)
        | Statement::DoWhileStatement(_) => (true, true),
        Statement::SwitchStatement(_) => (in_loop, true),
        _ => (in_loop, in_breakable),
    };
    child_statements(stmt)
        .into_iter()
        .any(|child| can_escape(child, in_loop, in_breakable))
}

/// Where a test body can return early on a condition from outside the test.
pub(crate) struct Exit<'b, 'a> {
    /// Where the `if` or `switch` starts.
    pub(crate) start: u32,
    pub(crate) condition: &'b Expression<'a>,
}

impl<'b, 'a> Exit<'b, 'a> {
    fn of(stmt: &'b Statement<'a>, condition: &'b Expression<'a>) -> Option<Self> {
        Some(Self {
            start: stmt.span().start,
            condition,
        })
    }
}

/// The `if` or `switch` on the environment, or on nothing the test file made
/// (#23010), under which `stmt` can return from the test body:
/// `if (process.env.CI) return;` itself, or one nested in a block, an `if`
/// arm, a loop body, a `switch` arm or a `try`/`catch`/`finally`. The
/// statements after `stmt` then run only when the environment allows it.
/// Branches a constant condition never runs are not searched.
pub(crate) fn environment_exit<'b, 'a>(
    mut stmt: &'b Statement<'a>,
    source: &str,
) -> Option<Exit<'b, 'a>> {
    // One-armed links and their sole consequent contain exactly the same
    // returns. Look once, lazily, and share the answer down that chain
    // (#22866). A two-armed link cannot pass it on to either arm.
    let mut returns = None;
    let mut outside_names = std::collections::BTreeMap::new();
    while let Statement::IfStatement(if_stmt) = stmt {
        let link =
            if_stmt.alternate.is_none() && matches!(if_stmt.consequent, Statement::IfStatement(_));
        match constant_condition_value(&if_stmt.test) {
            Some(true) if !link => return environment_exit(&if_stmt.consequent, source),
            Some(true) => {}
            Some(false) => {
                return if_stmt
                    .alternate
                    .as_ref()
                    .and_then(|alternate| environment_exit(alternate, source));
            }
            None => {
                let mut leaves = || *returns.get_or_insert_with(|| can_return(stmt));
                if if_reads_environment(if_stmt, source) && leaves()
                    || decides_from_outside(&if_stmt.test, source, &mut outside_names, leaves)
                {
                    return Exit::of(stmt, &if_stmt.test);
                }
                // A condition on the test's own data may never ask. Only an
                // actual negative answer rules out a nested environment exit.
                if returns == Some(false) {
                    return None;
                }
                if !link {
                    return first_environment_exit(child_statements(stmt), source);
                }
            }
        }
        stmt = &if_stmt.consequent;
    }
    match stmt {
        Statement::SwitchStatement(switch)
            if switch_reads_environment(switch, source) && can_return(stmt)
                || decides_from_outside(
                    &switch.discriminant,
                    source,
                    &mut outside_names,
                    || can_return(stmt),
                ) =>
        {
            Exit::of(stmt, &switch.discriminant)
        }
        Statement::WhileStatement(loop_stmt)
            if constant_condition_value(&loop_stmt.test) == Some(false) =>
        {
            None
        }
        Statement::ForStatement(loop_stmt)
            if loop_stmt.test.as_ref().and_then(constant_condition_value) == Some(false) =>
        {
            None
        }
        Statement::ForOfStatement(loop_stmt) if is_empty_array_literal(&loop_stmt.right) => None,
        _ => first_environment_exit(child_statements(stmt), source),
    }
}

/// The first environment exit in a statement list, not looking past an
/// unconditional exit (what follows it is dead).
fn first_environment_exit<'b, 'a>(
    statements: Vec<&'b Statement<'a>>,
    source: &str,
) -> Option<Exit<'b, 'a>> {
    for stmt in statements {
        if let Some(exit) = environment_exit(stmt, source) {
            return Some(exit);
        }
        if statement_completes_abruptly(stmt) {
            return None;
        }
    }
    None
}

/// Whether every path through `arm` runs an assertion. `holds` answers
/// whether one statement holds an assertion the collector would credit.
///
/// A one-armed `if`, a loop that can run zero times, a `switch` and a `try`
/// body with a `catch` are not certain: ripr does not evaluate their conditions, so the
/// arm may run no assertion at all. An `if` with an `else` is certain when
/// both of its arms are.
pub(crate) fn arm_certainly_asserts(
    arm: &Statement<'_>,
    holds: &mut impl FnMut(&Statement<'_>) -> bool,
) -> bool {
    match arm {
        Statement::BlockStatement(block) => statements_certainly_assert(&block.body, holds),
        Statement::IfStatement(if_stmt) => match constant_condition_value(&if_stmt.test) {
            Some(true) => arm_certainly_asserts(&if_stmt.consequent, holds),
            Some(false) => if_stmt
                .alternate
                .as_ref()
                .is_some_and(|alternate| arm_certainly_asserts(alternate, holds)),
            None => if_stmt.alternate.as_ref().is_some_and(|alternate| {
                arm_certainly_asserts(&if_stmt.consequent, holds)
                    && arm_certainly_asserts(alternate, holds)
            }),
        },
        Statement::DoWhileStatement(loop_stmt) => arm_certainly_asserts(&loop_stmt.body, holds),
        Statement::LabeledStatement(labeled) => arm_certainly_asserts(&labeled.body, holds),
        Statement::WithStatement(with_stmt) => arm_certainly_asserts(&with_stmt.body, holds),
        // A table written in place has rows, so its body runs.
        Statement::ForOfStatement(loop_stmt) => {
            matches!(&loop_stmt.right, Expression::ArrayExpression(rows) if !rows.elements.is_empty())
                && holds(arm)
                && arm_certainly_asserts(&loop_stmt.body, holds)
        }
        Statement::WhileStatement(_)
        | Statement::ForStatement(_)
        | Statement::ForInStatement(_)
        | Statement::SwitchStatement(_) => false,
        // The finalizer runs whatever the block and handler do. Without a
        // handler the block is as certain as a plain block, provided the
        // collector credits the `try` at all (a finalizer that replaces the
        // completion discards the block's failure).
        Statement::TryStatement(try_stmt) => {
            try_stmt
                .finalizer
                .as_ref()
                .is_some_and(|finalizer| statements_certainly_assert(&finalizer.body, holds))
                || (try_stmt.handler.is_none()
                    && holds(arm)
                    && statements_certainly_assert(&try_stmt.block.body, holds))
        }
        _ => holds(arm),
    }
}

/// [`arm_certainly_asserts`] for a statement list: some statement certainly
/// asserts, and nothing before it can jump past it.
pub(crate) fn statements_certainly_assert(
    statements: &[Statement<'_>],
    holds: &mut impl FnMut(&Statement<'_>) -> bool,
) -> bool {
    for stmt in statements {
        if arm_certainly_asserts(stmt, holds) {
            return true;
        }
        if can_jump_past(stmt) {
            return false;
        }
    }
    false
}
