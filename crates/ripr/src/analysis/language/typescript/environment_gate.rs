//! RIPR-SPEC-0243 rule 11, environment exception (#17987): an assertion that
//! runs only when the process environment has a particular value earns no
//! credit.
//!
//! An unevaluated branch condition normally keeps the credit of the
//! assertions under it and the analysis discloses the caveat (#8714). That is
//! right for a condition on the test's own data (`if (result.ok) { ... }`):
//! the branch is part of what the test checks. A condition on the process
//! environment is different in kind. `if (process.env.RUN_SLOW) { ... }`,
//! `if (process.platform === "win32") { ... }` and
//! `if (!process.env.API_KEY) return;` select whether the assertion runs from
//! outside the test, and the ordinary reason to write them is that it usually
//! does not. Static analysis cannot read the environment, so the assertion is
//! withheld (fail closed) and the analysis names the site with
//! `typescript_conditional_assertion_withheld`.
//!
//! A loop over an empty array literal (`for (const row of []) { ... }`) never
//! runs its body; it is decidable like `while (false)` and withheld the same
//! way, with the same named site.
//!
//! Kept: an environment `if` whose two arms each run an assertion on every
//! path (one of them runs), and an environment `switch` with a `default` arm
//! whose every non-empty arm does. An arm that is itself a one-armed `if`
//! can run none, and an environment-conditioned `return` nested in a block,
//! an `if` arm, a loop, a `switch` arm or a `try` withholds what follows its
//! enclosing statement (#18640, `flow`).
//!
//! A conditional `return` withholds in the same way when its condition reads
//! nothing the test file made (#23010, `outside`): `if (Date.now() > 0) return;`.

use super::oracle::{AssertionContext, collect_expect_assertions_in_statement};
use super::*;
use oxc_ast::ast::{IfStatement, SwitchStatement};

mod flow;
mod outside;
pub(crate) use flow::environment_exit;

// Count statement visits in the return search and file-wide checks of names.
#[cfg(test)]
thread_local! {
    pub(super) static OUTSIDE_NAME_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static RETURN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How a loop over `[]` is named in place of a condition.
pub(crate) const EMPTY_LOOP: &str = "loop over an empty array literal";

/// Environment reads a condition can be made of. `process.version` also
/// covers `process.versions`.
const ENVIRONMENT_READS: [(&str, &str); 7] = [
    ("process", ".env"),
    ("process", ".platform"),
    ("process", ".version"),
    ("process", ".arch"),
    ("os", ".platform("),
    ("os", ".arch("),
    ("os", ".type("),
];

/// Whether the condition text reads the process environment. The root name
/// must start an identifier (`subprocess.env` and `macos.platform()` do not
/// match); optional chaining (`process?.env`) is read like a plain member.
pub(crate) fn reads_environment(condition: &str) -> bool {
    // The tight spelling keeps every root, so text without one is not read.
    if !ENVIRONMENT_READS
        .iter()
        .any(|(root, _)| condition.contains(root))
    {
        return false;
    }
    let compact = compact_member_access(condition);
    ENVIRONMENT_READS.iter().any(|(root, member)| {
        let needle = format!("{root}{member}");
        compact.match_indices(&needle).any(|(at, _)| {
            compact[..at].chars().next_back().is_none_or(|before| {
                !(crate::analysis::is_name_letter(before) || before == '_' || before == '$')
            })
        })
    })
}

/// `condition` with member access and call parentheses written tight
/// (`process . env`, `process?.env` and `os.platform ()` read as
/// `process.env` and `os.platform(`) while every other whitespace run
/// stays one space, so a keyword operator before the root (`'CI' in
/// process.env`, `typeof process.env.X`) still ends at a token boundary.
fn compact_member_access(condition: &str) -> String {
    let mut spaced = String::with_capacity(condition.len());
    for ch in condition.chars() {
        if ch.is_whitespace() {
            if !spaced.ends_with(' ') {
                spaced.push(' ');
            }
        } else {
            spaced.push(ch);
        }
    }
    let spaced = spaced.replace("?.", ".");
    let chars: Vec<char> = spaced.chars().collect();
    let mut compact = String::with_capacity(spaced.len());
    for (at, ch) in chars.iter().enumerate() {
        let touches_dot = at.checked_sub(1).and_then(|before| chars.get(before)) == Some(&'.')
            || matches!(chars.get(at + 1), Some('.' | '('));
        if *ch == ' ' && touches_dot {
            continue;
        }
        compact.push(*ch);
    }
    compact.replace("?.", ".")
}

fn expression_text<'s>(expression: &Expression<'_>, source: &'s str) -> &'s str {
    let span = expression.span();
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or_default()
}

/// The condition of `if (<condition>) return;` (or a block ending in
/// `return`) with no `else`: a guard that ends the test body early. `None`
/// for any other statement, including a guard that throws (a throw fails the
/// test, so what follows it still decides the outcome).
pub(crate) fn early_return_guard<'a, 'b>(stmt: &'b Statement<'a>) -> Option<&'b Expression<'a>> {
    let Statement::IfStatement(if_stmt) = stmt else {
        return None;
    };
    if if_stmt.alternate.is_some() {
        return None;
    }
    let returns = match &if_stmt.consequent {
        Statement::ReturnStatement(_) => true,
        Statement::BlockStatement(block) => {
            matches!(block.body.last(), Some(Statement::ReturnStatement(_)))
        }
        _ => false,
    };
    returns.then_some(&if_stmt.test)
}

/// Whether `stmt` can end the test body early on an environment condition,
/// at any statement depth (#18640), so the statements after it are withheld.
pub(crate) fn exits_on_environment(stmt: &Statement<'_>, source: &str) -> bool {
    environment_exit(stmt, source).is_some()
}

/// Whether the `if` condition reads the environment.
pub(crate) fn if_reads_environment(if_stmt: &IfStatement<'_>, source: &str) -> bool {
    reads_environment(expression_text(&if_stmt.test, source))
}

/// Whether the `switch` discriminant reads the environment.
pub(crate) fn switch_reads_environment(switch: &SwitchStatement<'_>, source: &str) -> bool {
    reads_environment(expression_text(&switch.discriminant, source))
}

/// Whether the expression is an array literal with no elements, through
/// parentheses and type-only wrappers (`[] as const`).
pub(crate) fn is_empty_array_literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::ArrayExpression(array) => array.elements.is_empty(),
        Expression::ParenthesizedExpression(paren) => is_empty_array_literal(&paren.expression),
        Expression::TSAsExpression(cast) => is_empty_array_literal(&cast.expression),
        Expression::TSSatisfiesExpression(cast) => is_empty_array_literal(&cast.expression),
        _ => false,
    }
}

/// An environment `if` keeps its assertions only when each arm runs one on
/// every path (#18640): `else if (x) { expect(..) }` and
/// `else { if (x) expect(..) }` can run none. `holds` answers whether one
/// statement holds an assertion.
pub(crate) fn environment_if_keeps_credit(
    if_stmt: &IfStatement<'_>,
    mut holds: impl FnMut(&Statement<'_>) -> bool,
) -> bool {
    if_stmt.alternate.as_ref().is_some_and(|alternate| {
        flow::arm_certainly_asserts(&if_stmt.consequent, &mut holds)
            && flow::arm_certainly_asserts(alternate, &mut holds)
    })
}

/// An environment `switch` keeps its assertions only when it has a `default`
/// arm, every arm with statements runs one on every path, and the last arm
/// has statements: an empty arm falls through into the next one, so an empty
/// last arm (`default:` with nothing after it) runs no assertion at all.
/// `holds` answers whether one statement holds an assertion.
pub(crate) fn environment_switch_keeps_credit(
    switch: &SwitchStatement<'_>,
    mut holds: impl FnMut(&Statement<'_>) -> bool,
) -> bool {
    switch.cases.iter().any(|case| case.test.is_none())
        && switch
            .cases
            .last()
            .is_some_and(|case| !case.consequent.is_empty())
        && switch
            .cases
            .iter()
            .filter(|case| !case.consequent.is_empty())
            .all(|case| flow::statements_certainly_assert(&case.consequent, &mut holds))
}

/// Whether the collector would credit an assertion in `stmt`.
fn statement_holds_assertion(
    stmt: &Statement<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
) -> bool {
    let mut probe = Vec::new();
    collect_expect_assertions_in_statement(stmt, source, context, &mut probe);
    !probe.is_empty()
}

/// Collector side of the `if` rule. Returns `false` when the condition does
/// not read the environment, leaving the statement to the ordinary recursion.
/// Otherwise the statement is handled here: both arms' assertions are kept
/// when each arm certainly runs one, and nothing is collected otherwise.
pub(crate) fn collect_environment_if(
    if_stmt: &IfStatement<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) -> bool {
    if !if_reads_environment(if_stmt, source.text()) {
        return false;
    }
    if environment_if_keeps_credit(if_stmt, |stmt| {
        statement_holds_assertion(stmt, source, context)
    }) {
        collect_expect_assertions_in_statement(&if_stmt.consequent, source, context, out);
        if let Some(alternate) = &if_stmt.alternate {
            collect_expect_assertions_in_statement(alternate, source, context, out);
        }
    }
    true
}

/// Collector side of the `switch` rule; same contract as
/// [`collect_environment_if`].
pub(crate) fn collect_environment_switch(
    switch: &SwitchStatement<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) -> bool {
    if !switch_reads_environment(switch, source.text()) {
        return false;
    }
    if environment_switch_keeps_credit(switch, |stmt| {
        statement_holds_assertion(stmt, source, context)
    }) {
        for stmt in switch.cases.iter().flat_map(|case| case.consequent.iter()) {
            collect_expect_assertions_in_statement(stmt, source, context, out);
        }
    }
    true
}

/// Split file gaps into the sites that keep their credit and the sites the
/// collector withheld, each list keeping only files that have such a site. A
/// gap without recorded sites (unknown sites, fail-closed whole-file
/// disclosure) stays on the credit side unchanged.
pub(crate) fn split_withheld_sites(
    gaps: Vec<TypeScriptConditionalCreditGap>,
) -> (
    Vec<TypeScriptConditionalCreditGap>,
    Vec<TypeScriptConditionalCreditGap>,
) {
    let mut credited = Vec::new();
    let mut withheld = Vec::new();
    for gap in gaps {
        if gap.sites.is_empty() {
            credited.push(gap);
            continue;
        }
        let (held, kept): (Vec<_>, Vec<_>) =
            gap.sites.iter().cloned().partition(|site| site.withheld);
        for (sites, into) in [(kept, &mut credited), (held, &mut withheld)] {
            if let Some(first) = sites.first() {
                into.push(TypeScriptConditionalCreditGap {
                    file: gap.file.clone(),
                    sample_line: first.line,
                    condition: first.condition.clone(),
                    sites,
                });
            }
        }
    }
    (credited, withheld)
}

#[cfg(test)]
mod tests;
