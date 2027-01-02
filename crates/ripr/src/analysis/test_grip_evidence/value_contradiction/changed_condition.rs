//! #21311: compare the two versions of a changed condition at every call the
//! related tests make.
//!
//! The both-versions fold evaluates the whole owner, so it stops at an owner
//! that returns a string, an `Option`, a `Result` or an enum, or that calls
//! anything, and at an assertion on more than the bare call. The change is
//! one condition, though. When that condition reads only the owner's integer
//! and `char` parameters, and gives one answer on both versions for the
//! arguments of every call, the owner runs the same way on both versions in
//! every test, whatever it returns and however the test looks at it.
//!
//! A named integer constant in the condition is read as its value (#21321).
//! A field of a record parameter, an enum parameter compared with variants,
//! the length of a string or list and the presence of an `Option` are read as
//! the integers they stand for; see [`operands`].
//!
//! A condition over the elements of a list argument is judged at each of them;
//! see [`list_elements`].
//!
//! Refused: a condition that reads anything else but unchanged
//! parameters, a name that the owner binds again, a test that names the owner
//! other than in a call, and an argument that is not a literal, a local that
//! holds one, or a column of a constant table.

mod expected_value;
mod list_elements;
mod operands;

use self::expected_value::{
    expected_of_runs, literal_branches, one_expected_value, other_value, same_value,
};
pub(in crate::analysis) use self::list_elements::list_result_of_condition;
use self::operands::{FIELD_PREFIX, Operand, ReadOperands, read_operands};
use super::module_const_inline::{replace_words, screaming_identifiers};
use super::operand_change::{an_asserted_operand_shows_change, rebinds_a_read_name};
use super::owner_fold::{Folded, OwnerFold};
use super::{
    INTEGER_SUFFIXES, Value, bool_payload_operand_range, case_row_bindings, char_literal,
    code_name_tokens, let_bound_argument, owner_name_rebinds_in_test, read_quoted_literals,
    table_runs, versions_differ_from,
};
use crate::analysis::classify::custom_eq::compares_by_hand;
use crate::analysis::classify::disjunction_boundary::calls_may_be_unseen;
use crate::analysis::classify::qualified_owner_calls_resolve;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{
    FunctionContainer, FunctionImplContext, FunctionSummary, TestFact as TestSummary,
};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize, ast,
    ast::{HasGenericParams, HasName},
};
use std::ops::Range;

/// What no call of the related tests shows of a changed condition, with one
/// such call.
pub(in crate::analysis) enum UnseenCondition {
    /// The condition gives one answer on both versions at every call.
    SameAnswer(String),
    /// The answers differ at this call, but the test passes on both versions.
    SameResult(String),
}

/// Whether the edit of the changed condition of `owner`, from its text in
/// `baseline`, stays unseen at every call that `tests` make. `None` when a call
/// shows it ([`call_shows_the_edit`]) or anything is not read.
/// `constant` gives the value a named constant has on both versions.
pub(in crate::analysis) fn condition_agrees_at_every_call(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<UnseenCondition> {
    // A recursive owner reads the condition again, at arguments of its own.
    if code_name_tokens(owner.body.as_str(), &owner.name) != 1
        || integer_name_is_rebound(owner, index)
    {
        return None;
    }
    let change = ChangedCondition::read(owner.body.as_str(), baseline, index, constant)?;
    // An equivalent rewrite has no input to ask for.
    if !change.differs_somewhere() {
        return None;
    }
    let mut example = None;
    for test in tests {
        let named = code_name_tokens(test.body.as_str(), &owner.name);
        if named == 0 {
            continue;
        }
        if case_row_bindings(test).is_some() || owner_name_rebinds_in_test(test, owner, index) {
            return None;
        }
        let calls = owner_calls(test.body.as_str(), &owner.name)?;
        for call in calls {
            if change.agrees_at(test, &call.arguments)? {
                example.get_or_insert(UnseenCondition::SameAnswer(call.text));
                continue;
            }
            let versions = (owner.body.as_str(), baseline);
            if call_shows_the_edit(owner, versions, test, &call.arguments, index, constant)? {
                return None;
            }
            example = Some(UnseenCondition::SameResult(call.text));
        }
    }
    // #20206: a guard on a `bool` parameter keeps its credit when another call
    // may be out of sight.
    let reads_a_bool = change
        .read
        .iter()
        .any(|(_, operand)| matches!(operand, Operand::Truth));
    if reads_a_bool && index.is_some_and(|index| calls_may_be_unseen(owner, index)) {
        return None;
    }
    example
}

/// Whether the edit of one condition of `owner`, from `before` to `after`,
/// gives another answer for the `arguments` that `test` passes. A test on that
/// call's result then sees the edit, whichever part of the condition moved:
/// `f(1, 5)` separates `a > 0 && n > 5` from `a > 0 && n >= 5`, and `f(0, 5)`
/// does not. Nor does a call that an earlier `return` or an outer `if` keeps
/// from the condition, or one that returns the same value on both versions.
/// Where the result is not evaluated, the literals that the branches return are
/// compared with the value that the test expects: a call whose old branch
/// returns it shows the edit only when the new branch is known to return another.
/// `Some(false)` when the test passes on both versions for all it shows of
/// that call. `None` when anything is not read: a branch whose value is not
/// evaluated (`fee(n)`), a result that the test masks, or a method whose name
/// another type defines too.
pub(in crate::analysis) fn condition_edit_separates_at(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let current = owner.body.as_str();
    if after.is_empty()
        || current.matches(after).count() != 1
        || integer_name_is_rebound(owner, index)
    {
        return None;
    }
    if index.is_some_and(|index| another_type_defines(owner, index))
        && !paths_name_the_owner(owner, test, arguments, index)
    {
        return None;
    }
    let before = old_condition(current, before, after)?;
    let baseline = current.replacen(after, before, 1);
    call_shows_the_edit(
        owner,
        (current, &baseline),
        test,
        arguments,
        index,
        constant,
    )
}

/// [`condition_edit_separates_at`] for the two texts of the owner. Where the
/// literals of the branches do not tell, the compared operand is evaluated on
/// both versions: `f(1, 50).1` is 1 in `(4, 1)` and 2 in `(4, 2)`.
fn call_shows_the_edit(
    owner: &FunctionSummary,
    versions: (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let by_branches = branches_show_the_edit(owner, versions, test, arguments, index, constant);
    if by_branches.is_some() {
        return by_branches;
    }
    let rebinds = |returned_values: bool| {
        [&test.file, &owner.file].into_iter().any(|file| {
            index
                .and_then(|index| index.files().get(file))
                .is_none_or(|facts| {
                    rebinds_a_read_name(facts.data().source.as_ref(), returned_values)
                })
        })
    };
    let call = (
        arguments,
        paths_name_the_owner(owner, test, arguments, index),
    );
    if an_asserted_operand_shows_change(owner, versions.1, test, call, &rebinds) {
        return Some(true);
    }
    // A condition over the elements of a list has no parameter to read.
    list_elements::separates_at(&owner.name, versions, test, call, &rebinds, index, constant)
}

/// What the results of the branches say of the call, where each is a literal
/// or folds.
fn branches_show_the_edit(
    owner: &FunctionSummary,
    (current, baseline): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    if let Some(agrees) = result_agrees(current, baseline, test, arguments, constant) {
        return Some(!agrees);
    }
    let (new, old) = sole_changed_ranges(current, baseline)?;
    let changed = new.start;
    let reached = reaching_conditions(current, changed)?;
    let (new, old) = (current.get(new)?, baseline.get(old)?);
    let whole = |condition: &str| {
        // The text that the other readings have parsed already.
        if reached.is_empty() {
            return condition.to_string();
        }
        let mut parts = reached.clone();
        parts.push(format!("({condition})"));
        parts.join(" && ")
    };
    let change = ChangedCondition::over(current, (&whole(new), &whole(old)), index, constant)?;
    let answers = change.answers_at(test, arguments)?;
    if answers.iter().all(Answer::agrees) {
        return Some(false);
    }
    let branches = literal_branches(current, changed)?;
    let expected = expected_of_runs(test, &owner.name, arguments, answers.len())?;
    let returned = |taken: bool| {
        if taken {
            branches.taken.as_deref()
        } else {
            branches.passed.as_deref()
        }
    };
    // Whether each version returns the expected value. A branch that computes
    // it (`n - 50`) is evaluated with the arguments of the call.
    let holds = |run: usize, taken: bool, expected: &str| {
        let value = returned(taken)?;
        if same_value(value, expected) {
            return Some(true);
        }
        if other_value(value, expected) {
            return Some(false);
        }
        let check = format!("({value}) == ({expected})");
        let check = ChangedCondition::over(current, (&check, &check), index, constant)?;
        Some(check.answers_at(test, arguments)?.get(run)?.old)
    };
    let mut unread = false;
    for (run, (answer, expected)) in answers.iter().zip(&expected).enumerate() {
        if answer.agrees() {
            continue;
        }
        match holds(run, answer.old, expected) {
            Some(false) => return Some(true),
            Some(true) if holds(run, answer.new, expected) == Some(false) => return Some(true),
            Some(true) => {}
            None => unread = true,
        }
    }
    (!unread).then_some(false)
}

/// Whether the file of `owner` gives an integer type's name that the owner
/// spells to another type: after `type u32 = u8;`, `n + 100` wraps or panics
/// where the name says that it does not.
fn integer_name_is_rebound(owner: &FunctionSummary, index: Option<&RustIndex>) -> bool {
    let Some(facts) = index.and_then(|index| index.files().get(&owner.file)) else {
        return false;
    };
    let source: &str = facts.data().source.as_ref();
    // Most files hold none of these, and are not walked.
    let may_rebind = INTEGER_SUFFIXES.iter().any(|name| {
        code_name_tokens(owner.body.as_str(), name) > 0
            && [
                "type ", "struct ", "enum ", "union ", "::", "r#", "as ", "{", ", ",
            ]
            .iter()
            .any(|before| {
                source
                    .match_indices(&format!("{before}{name}"))
                    .any(|(at, _)| {
                        source
                            .get(at + before.len() + name.len()..)
                            .is_some_and(|rest| {
                                rest.trim_start()
                                    .starts_with([';', ',', '}', '=', '{', '('])
                            })
                    })
            })
    });
    may_rebind && rebinds_a_read_name(source, false)
}

/// Whether `owner` is a method and the workspace defines another function of
/// its name: `Z.g(50)` in a test may then be the other one.
fn another_type_defines(owner: &FunctionSummary, index: &RustIndex) -> bool {
    owner.impl_context != FunctionImplContext::Free
        && index
            .functions()
            .iter()
            .any(|other| other.name == owner.name && other.item.has_body && other.id != owner.id)
}

/// The old condition that `before` holds. When an edit adds or drops an operand
/// (`if a > 0 {` to `if a > 0 && n > 5 {`), `before` is the whole old line. It
/// is read when nothing else on that line changed.
fn old_condition<'a>(current: &str, before: &'a str, after: &str) -> Option<&'a str> {
    let Some(at) = ["if ", "} else if ", "while "]
        .iter()
        .find(|head| before.starts_with(**head))
        .map(|head| head.len())
    else {
        return Some(before);
    };
    let masked = mask_comments_and_strings(before);
    let end = at + masked.get(at..)?.find('{')?;
    let condition = before.get(at..end)?.trim();
    let line = current.lines().find(|line| line.contains(after))?;
    (line.trim().replacen(after, condition, 1) == before).then_some(condition)
}

/// What must hold for `function` to evaluate the `if` condition at `start`:
/// the condition of each `if` around it, and that no earlier `if c { return }`
/// is taken. `None` when something else decides it, as a loop, a match arm or
/// a `?` does.
fn reaching_conditions(function: &str, start: usize) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(function)?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let branch = owner
        .syntax()
        .descendants()
        .filter_map(ast::IfExpr::cast)
        .find(|branch| {
            branch
                .condition()
                .is_some_and(|own| usize::from(own.syntax().text_range().start()) == start)
        });
    let mut holds = Vec::new();
    let mut inside = match branch {
        Some(branch) => branch.syntax().clone(),
        None => returned_condition(&owner)
            .filter(|tail| usize::from(tail.syntax().text_range().start()) == start)?
            .syntax()
            .clone(),
    };
    while let Some(parent) = inside.parent() {
        if parent == *owner.syntax() {
            return Some(holds);
        }
        if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
            let outer = branch.condition()?;
            if outer
                .syntax()
                .text_range()
                .contains_range(inside.text_range())
            {
                return None;
            }
            let then = branch.then_branch()?;
            let negation = if then.syntax().text_range() == inside.text_range() {
                ""
            } else {
                "!"
            };
            holds.push(format!("{negation}({})", outer.syntax().text()));
        } else if let Some(block) = ast::StmtList::cast(parent.clone()) {
            for statement in block
                .statements()
                .take_while(|statement| *statement.syntax() != inside)
                .filter(|statement| {
                    statement.syntax().text_range().end() <= inside.text_range().start()
                })
            {
                if let Some(exit) = conditional_exit(&statement) {
                    holds.push(format!("!({exit})"));
                } else if may_leave(&statement) {
                    return None;
                }
            }
        } else if !(ast::BlockExpr::can_cast(parent.kind())
            || ast::ExprStmt::can_cast(parent.kind())
            || ast::LetStmt::can_cast(parent.kind())
            || ast::ReturnExpr::can_cast(parent.kind())
            || ast::ParenExpr::can_cast(parent.kind()))
        {
            return None;
        }
        inside = parent;
    }
    None
}

/// The condition of `if c { ..; return x; }` without an `else`.
fn conditional_exit(statement: &ast::Stmt) -> Option<String> {
    let ast::Stmt::ExprStmt(statement) = statement else {
        return None;
    };
    let ast::Expr::IfExpr(branch) = statement.expr()? else {
        return None;
    };
    let block = branch.then_branch()?.stmt_list()?;
    let last = block
        .tail_expr()
        .or_else(|| match block.statements().last()? {
            ast::Stmt::ExprStmt(last) => last.expr(),
            _ => None,
        })?;
    (branch.else_branch().is_none() && matches!(last, ast::Expr::ReturnExpr(_)))
        .then(|| Some(branch.condition()?.syntax().text().to_string()))?
}

/// The macros that end no function unless their arguments do.
const STAYS: [&str; 10] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "println",
    "vec",
];

/// Whether `statement` may end the function: a `return`, a `?`, a `break`, or
/// a macro that is not known to hold none (`bail!`).
fn may_leave(statement: &ast::Stmt) -> bool {
    statement.syntax().descendants().any(|node| {
        ast::ReturnExpr::can_cast(node.kind())
            || ast::TryExpr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::MacroCall::cast(node).is_some_and(|call| {
                call.path()
                    .is_none_or(|path| !STAYS.contains(&path.syntax().text().to_string().as_str()))
                    || call
                        .token_tree()
                        .is_some_and(|held| arguments_may_leave(&held))
            })
    })
}

/// Whether the arguments of a macro hold a `return`, a `?`, a `break`, or
/// another macro that is not known to hold none. The parser leaves them as
/// tokens, so no expression node shows it.
fn arguments_may_leave(arguments: &ast::TokenTree) -> bool {
    let mut before = [String::new(), String::new()];
    arguments
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .any(|token| {
            let [name, bang] = &before;
            let leaves = matches!(
                token.kind(),
                SyntaxKind::RETURN_KW | SyntaxKind::BREAK_KW | SyntaxKind::QUESTION
            ) || (bang == "!"
                && matches!(token.text(), "(" | "[" | "{")
                && name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                && !STAYS.contains(&name.as_str()));
            before = [std::mem::take(&mut before[1]), token.text().to_string()];
            leaves
        })
}

/// Whether the whole owner gives one result for `arguments` on both versions,
/// in every row of a table. `None` when a result is not read.
fn result_agrees(
    current: &str,
    baseline: &str,
    test: &TestSummary,
    arguments: &[String],
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let read = |version: &str| {
        let version = with_early_returns_joined(version)?;
        let read = with_constants_read(&version, constant);
        OwnerFold::read(read.as_deref().unwrap_or(&version))
    };
    let (current, baseline) = (read(current)?, read(baseline)?);
    let arguments =
        let_bound_argument::with_let_bound_literals(test.body.as_str(), arguments.to_vec());
    for run in table_runs(test, &arguments)? {
        let result = |fold: &OwnerFold| fold.at(None, &fold.call_values(&run)?);
        if result(&current)? != result(&baseline)? {
            return Some(false);
        }
    }
    Some(true)
}

/// `function` with each leading `if c { return x; }` joined to the statements
/// after it as `if c { x } else { .. }`, the form that the fold evaluates.
fn with_early_returns_joined(function: &str) -> Option<String> {
    let parse = parse_clean_source_file_memoized(function)?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = owner.body()?.stmt_list()?;
    let mut joined = String::new();
    let mut closing = String::new();
    // Between the braces, each one byte long.
    let braces = body.syntax().text_range();
    let start = usize::from(braces.start()) + 1;
    let end = usize::from(braces.end()).checked_sub(1)?;
    let mut rest = start;
    for statement in body.statements() {
        let Some((condition, value)) = early_return(&statement) else {
            break;
        };
        joined.push_str(&format!("if {condition} {{ {value} }} else {{ "));
        closing.push_str(" }");
        rest = usize::from(statement.syntax().text_range().end());
    }
    Some(format!(
        "{}{joined}{}{closing}{}",
        function.get(..start)?,
        function.get(rest..end)?,
        function.get(end..)?
    ))
}

/// The condition and the value of `if c { return x; }` without an `else`.
fn early_return(statement: &ast::Stmt) -> Option<(String, String)> {
    let ast::Stmt::ExprStmt(statement) = statement else {
        return None;
    };
    let ast::Expr::IfExpr(branch) = statement.expr()? else {
        return None;
    };
    if branch.else_branch().is_some() {
        return None;
    }
    let block = branch.then_branch()?.stmt_list()?;
    let mut statements = block.statements();
    let returned = match (statements.next(), statements.next(), block.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(only)), None, None) => only.expr()?,
        (None, None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::ReturnExpr(returned) = returned else {
        return None;
    };
    Some((
        branch.condition()?.syntax().text().to_string(),
        returned.expr()?.syntax().text().to_string(),
    ))
}

/// The first call in `tests` at which that edit gives another answer
/// ([`condition_edit_separates_at`]), as the test spells it. `None` when the
/// tests take both branches and expect one value of all of them, unless the
/// two results are known to differ (#19477).
pub(in crate::analysis) fn call_that_separates_the_edit(
    owner: &FunctionSummary,
    edit: (&str, &str),
    tests: &[&TestSummary],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let (test, call, arguments) = tests
        .iter()
        .filter(|test| !owner_name_rebinds_in_test(test, owner, index))
        .find_map(|test| {
            let calls = owner_calls(test.body.as_str(), &owner.name)?;
            // `other::f(f(1, 50), 1)`: what the test checks is the answer of
            // another function of the name.
            let inside_a_namesake = |call: &OwnerCall| {
                calls.iter().any(|outer| {
                    outer.start < call.start
                        && call.start < outer.end
                        && !names_the_owner(outer, owner, test, index)
                })
            };
            calls
                .iter()
                .find(|call| {
                    condition_edit_separates_at(owner, edit, test, &call.arguments, index, constant)
                        == Some(true)
                        && names_the_owner(call, owner, test, index)
                        && !inside_a_namesake(call)
                        && runs_in_the_test(test.body.as_str(), call.start) == Some(true)
                })
                .map(|call| (test, call.text.clone(), call.arguments.clone()))
        })?;
    let (before, after) = edit;
    let current = owner.body.as_str();
    let baseline = current.replacen(after, before, 1);
    let one_value = || {
        let condition = sole_changed_condition(current, &baseline)?;
        let change = ChangedCondition::over(current, condition, index, constant)?;
        let mut taken = Vec::new();
        let mut expected = Vec::new();
        for test in tests {
            if code_name_tokens(test.body.as_str(), &owner.name) == 0 {
                continue;
            }
            for call in owner_calls(test.body.as_str(), &owner.name)? {
                let answers = change.answers_at(test, &call.arguments)?;
                expected.extend(expected_of_runs(
                    test,
                    &owner.name,
                    &call.arguments,
                    answers.len(),
                )?);
                taken.extend(answers.into_iter().map(|answer| answer.new));
            }
        }
        Some(taken.contains(&true) && taken.contains(&false) && one_expected_value(&expected))
    };
    let differs = result_agrees(current, &baseline, test, &arguments, constant) == Some(false);
    (differs || one_value() != Some(true)).then_some(call)
}

/// What the changed condition answers in one run of a call.
struct Answer {
    new: bool,
    old: bool,
}

impl Answer {
    fn agrees(&self) -> bool {
        self.new == self.old
    }
}

/// Whether every call in `test` with `arguments` stands behind a path to
/// `owner` (`S::f(1, 5)`), so no other function of its name can be meant.
fn paths_name_the_owner(
    owner: &FunctionSummary,
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
) -> bool {
    let Some(calls) = owner_calls(test.body.as_str(), &owner.name) else {
        return false;
    };
    let mut same = calls.iter().filter(|call| call.arguments == arguments);
    same.clone().next().is_some()
        && same.all(|call| !call.path.is_empty() && names_the_owner(call, owner, test, index))
}

/// Whether `call` can name `owner` rather than another function of its name:
/// `other::f(1, 50)` and `x.f(1, 50)` say nothing about a free `f`. A method
/// on a receiver is left to the receiver's own reading.
fn names_the_owner(
    call: &OwnerCall,
    owner: &FunctionSummary,
    test: &TestSummary,
    index: Option<&RustIndex>,
) -> bool {
    let is_free = match &owner.item.container {
        FunctionContainer::Free => true,
        FunctionContainer::Unknown => call.path.is_empty(),
        _ => false,
    };
    if call.on_a_receiver {
        return !is_free && takes_self(owner.body.as_str());
    }
    let Some(qualifier) = call.path.last() else {
        return is_free;
    };
    match &owner.item.container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            let ty = self_ty.split('<').next().unwrap_or_default();
            ty.rsplit("::").next().map(str::trim) == Some(qualifier.as_str())
        }
        FunctionContainer::Free => {
            let above = test.body.get(..call.start).unwrap_or_default();
            let line = test.start_line + above.matches('\n').count();
            let spelled = format!("{}::{}", call.path.join("::"), call.text);
            !qualifier.starts_with(|ch: char| ch.is_ascii_uppercase())
                && index.is_some_and(|index| {
                    qualified_owner_calls_resolve(index, owner, test, &spelled, line)
                })
        }
        _ => false,
    }
}

fn takes_self(function: &str) -> bool {
    parse_clean_source_file_memoized(function)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|function| function.param_list()?.self_param())
        .is_some()
}

/// The closures, `async` blocks and functions of `test`'s body, by name, that
/// `test` calls or hands to a call: `name()`, `retry(name)` and
/// `assert!(name())` do, `let _ = &name;` and `drop(name)` do not. A call
/// counts only where it runs itself: `let second = || first();` does not call
/// `first` as long as nothing calls `second` (#22671). A name joins once a call
/// of it runs, so names that only call each other never join.
fn names_that_run(test: &ast::Fn) -> Vec<String> {
    let mut waiting = test
        .syntax()
        .descendants()
        .skip(1)
        .filter_map(|node| {
            let name = match ast::Fn::cast(node.clone()) {
                Some(function) => function.name()?,
                None => match ast::LetStmt::cast(node)?.pat()? {
                    ast::Pat::IdentPat(pattern) => pattern.name()?,
                    _ => return None,
                },
            };
            Some(name.text().to_string())
        })
        .collect::<Vec<_>>();
    let calls = test
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| waiting.iter().any(|name| name == token.text()) && hands_on(test, token))
        .collect::<Vec<_>>();
    let mut running = Vec::new();
    loop {
        let (joined, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|name| {
            calls
                .iter()
                .filter(|token| token.text() == name)
                .any(|token| code_runs(test, token, &running) != Some(false))
        });
        if joined.is_empty() {
            return running;
        }
        running.extend(joined);
        waiting = rest;
    }
}

/// Whether the name at `token` is called or is an argument of a call other
/// than `drop`.
fn hands_on(test: &ast::Fn, token: &SyntaxToken) -> bool {
    token
        .parent_ancestors()
        .take_while(|node| {
            node != test.syntax()
                && !ast::LetStmt::can_cast(node.kind())
                && !ast::ExprStmt::can_cast(node.kind())
        })
        .any(|node| match ast::CallExpr::cast(node.clone()) {
            Some(call) => call
                .expr()
                .is_none_or(|callee| !matches!(callee.syntax().text(), text if text == "drop")),
            None => {
                ast::MethodCallExpr::can_cast(node.kind()) || ast::MacroCall::can_cast(node.kind())
            }
        })
}

/// Whether the code at `at` in a test's `body` runs with the test. `None` when
/// the body is not read.
fn runs_in_the_test(body: &str, at: usize) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(body)?;
    let tree = parse.tree();
    let test = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let token = tree
        .syntax()
        .token_at_offset(TextSize::try_from(at).ok()?)
        .right_biased()?;
    code_runs(&test, &token, &names_that_run(&test))
}

/// Whether the code at `token` runs with `test`. A closure, an `async` block or
/// a function in the body runs only when something calls it or passes it on:
/// `let unused = || f(5);` calls nothing. `running` holds the names that do.
fn code_runs(test: &ast::Fn, token: &SyntaxToken, running: &[String]) -> Option<bool> {
    let used = |name: ast::Name| running.iter().any(|run| run == name.text());
    let held = token
        .parent_ancestors()
        .take_while(|node| node != test.syntax());
    for node in held {
        if ast::MacroRules::can_cast(node.kind()) {
            return Some(false);
        }
        if let Some(function) = ast::Fn::cast(node.clone()) {
            if !used(function.name()?) {
                return Some(false);
            }
            continue;
        }
        let deferred = ast::ClosureExpr::can_cast(node.kind())
            || ast::BlockExpr::cast(node.clone())
                .is_some_and(|block| block.async_token().is_some());
        if !deferred {
            continue;
        }
        let around = node
            .ancestors()
            .skip(1)
            .find(|around| !ast::ParenExpr::can_cast(around.kind()))?;
        if ast::ExprStmt::can_cast(around.kind()) {
            return Some(false);
        }
        if let Some(binding) = ast::LetStmt::cast(around) {
            let called = match binding.pat()? {
                ast::Pat::IdentPat(pattern) => used(pattern.name()?),
                _ => false,
            };
            if !called {
                return Some(false);
            }
        }
    }
    Some(true)
}

struct ChangedCondition {
    current: OwnerFold,
    baseline: OwnerFold,
    /// How many arguments a call passes, a receiver aside.
    parameters: usize,
    /// The positions of the parameters that the condition reads, and what it
    /// reads of each.
    read: Vec<(usize, Operand)>,
}

impl ChangedCondition {
    fn read(
        current: &str,
        baseline: &str,
        index: Option<&RustIndex>,
        constant: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        Self::over(
            current,
            sole_changed_condition(current, baseline)?,
            index,
            constant,
        )
    }

    /// The two versions of a condition over the parameters of `owner`.
    fn over(
        owner: &str,
        (new, old): (&str, &str),
        index: Option<&RustIndex>,
        constant: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(owner)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        if function.generic_param_list().is_some() || owner.contains(FIELD_PREFIX) {
            return None;
        }
        let bindings = function
            .syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .map(|name| name.text().to_string())
            .collect::<Vec<_>>();
        // An import anywhere in the body may shadow a parameter without binding
        // a name here, and two spellings of one accented name are one name.
        let imports = function
            .syntax()
            .descendants()
            .any(|node| ast::Use::can_cast(node.kind()));
        if imports || !bindings.iter().all(|name| name.is_ascii()) {
            return None;
        }
        let constant = |name: &str| {
            let bound_here = bindings.iter().any(|bound| bound == name);
            (!bound_here).then(|| constant(name)).flatten()
        };
        let mut new = with_constants_read(new, &constant)?;
        let mut old = with_constants_read(old, &constant)?;
        let mut declared = Vec::new();
        let mut read = Vec::new();
        let list = function.param_list()?;
        for (position, param) in list.params().enumerate() {
            let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                continue;
            };
            let name = pattern.name()?.text().to_string();
            if code_name_tokens(&new, &name) + code_name_tokens(&old, &name) == 0 {
                continue;
            }
            // A value called `char` would be read as the type.
            if name == "char" || pattern.mut_token().is_some() || pattern.ref_token().is_some() {
                return None;
            }
            // Every read of the name is of the parameter.
            if bindings.iter().filter(|bound| **bound == name).count() != 1 {
                return None;
            }
            let ty = param.ty()?.syntax().text().to_string();
            if ty == "char" || INTEGER_SUFFIXES.contains(&ty.as_str()) {
                declared.push((name, ty));
                read.push((position, Operand::AsWritten));
                continue;
            }
            let by_hand = index.is_some_and(|index| compares_by_hand(&ty, index));
            let ReadOperands {
                conditions,
                operands,
            } = read_operands(&name, &ty, (&new, &old))?;
            (new, old) = conditions;
            for (integer, ty, operand) in operands {
                // A comparison that the author wrote may join variants.
                if matches!(operand, Operand::Variant(_)) && by_hand {
                    return None;
                }
                declared.push((integer, ty.to_string()));
                read.push((position, operand));
            }
        }
        let (new, old) = (new.as_str(), old.as_str());
        let names = condition_names(new)?;
        let old_names = condition_names(old)?;
        // Every name is one of those parameters.
        if !names
            .iter()
            .chain(&old_names)
            .all(|name| declared.iter().any(|(declared, _)| declared == name))
        {
            return None;
        }
        let signature = declared
            .iter()
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let function_of = |condition: &str| {
            // A `char` is read as its code point with a `u32` suffix, and the
            // fold evaluates no arithmetic beside a suffixed literal.
            let condition = match char_literal::read_chars(condition) {
                Some(read) if !condition.contains("u32") => read.replace("u32", ""),
                _ => condition.to_string(),
            };
            let text = format!("fn condition({signature}) -> bool {{ {condition} }}");
            read_quoted_literals(&text, true).unwrap_or(text)
        };
        let (new_text, old_text) = (function_of(new), function_of(old));
        // Arithmetic must stay inside the one width its operands share. A part
        // that only compares, as `a == 'k'`, may have another.
        let range = bool_payload_operand_range(&new_text).or_else(|| {
            let computed = [new, old]
                .into_iter()
                .map(computed_names)
                .collect::<Option<Vec<_>>>()?
                .concat();
            if computed.is_empty() {
                return None;
            }
            let operands = declared
                .iter()
                .filter(|(name, _)| computed.contains(name))
                .map(|(name, ty)| format!("{name}: {ty}"))
                .collect::<Vec<_>>()
                .join(", ");
            bool_payload_operand_range(&format!("fn operands({operands}) -> bool {{ true }}"))
        });
        if range.is_none() && [new, old].into_iter().any(computes) {
            return None;
        }
        let current = OwnerFold::read(&new_text)?.with_operand_range(range);
        let baseline = OwnerFold::read(&old_text)?.with_operand_range(range);
        Some(Self {
            current,
            baseline,
            parameters: list.params().count(),
            read,
        })
    }

    /// Whether some input separates the versions. The type of a record's field
    /// is not read here, so an input below zero does not count for one.
    fn differs_somewhere(&self) -> bool {
        let reads_a_field = self
            .read
            .iter()
            .any(|(_, operand)| matches!(operand, Operand::Field { .. }));
        let least = if reads_a_field { 0 } else { i128::MIN };
        versions_differ_from(&self.current, &self.baseline, least)
    }

    /// Whether both versions give one answer for `arguments`, in every row
    /// when they are the columns of a table.
    fn agrees_at(&self, test: &TestSummary, arguments: &[String]) -> Option<bool> {
        Some(self.answers_at(test, arguments)?.iter().all(Answer::agrees))
    }

    /// Both answers for `arguments`, once for each row of a table.
    fn answers_at(&self, test: &TestSummary, arguments: &[String]) -> Option<Vec<Answer>> {
        if arguments.len() != self.parameters {
            return None;
        }
        let arguments = self
            .read
            .iter()
            .map(|(position, _)| arguments.get(*position).cloned())
            .collect::<Option<Vec<_>>>()?;
        let mut answers = Vec::new();
        for run in runs_of(test, &arguments)? {
            let (new, old) = self.answers_to(run)?;
            answers.push(Answer { new, old });
        }
        Some(answers)
    }

    /// The new and the old answer for `arguments`, one for each parameter, each
    /// spelled in the call.
    fn answers(&self, arguments: &[String]) -> Option<(bool, bool)> {
        self.answers_to(
            self.read
                .iter()
                .map(|(position, _)| arguments.get(*position).cloned())
                .collect::<Option<Vec<_>>>()?,
        )
    }

    /// [`Self::answers`] for the arguments of the parameters that are read.
    fn answers_to(&self, read: Vec<String>) -> Option<(bool, bool)> {
        let read = read
            .into_iter()
            .zip(&self.read)
            .map(|(argument, (_, operand))| {
                let argument = char_literal::read_chars(&argument).unwrap_or(argument);
                operand.of(&argument)
            })
            .collect::<Option<Vec<_>>>()?;
        let at = |fold: &OwnerFold| match fold.at(None, &fold.call_values(&read)?)? {
            Folded::Scalar(Value::Bool(answer)) => Some(answer),
            _ => None,
        };
        Some((at(&self.current)?, at(&self.baseline)?))
    }
}

/// The arguments of each call that `arguments` stands for in `test`: with the
/// literals that locals hold, one for each row of a table.
fn runs_of(test: &TestSummary, arguments: &[String]) -> Option<Vec<Vec<String>>> {
    let arguments =
        let_bound_argument::with_let_bound_literals(test.body.as_str(), arguments.to_vec());
    table_runs(test, &arguments)
}

/// The one `if`, `while`, match-guard or returned condition in which `current` differs
/// from `baseline`, as spelled in each. `None` when they differ elsewhere.
fn sole_changed_condition<'a>(current: &'a str, baseline: &'a str) -> Option<(&'a str, &'a str)> {
    let (new, old) = sole_changed_ranges(current, baseline)?;
    Some((current.get(new)?, baseline.get(old)?))
}

/// Where [`sole_changed_condition`] stands in each version.
fn sole_changed_ranges(current: &str, baseline: &str) -> Option<(Range<usize>, Range<usize>)> {
    let (new, old) = (conditions(current)?, conditions(baseline)?);
    if new.len() != old.len() {
        return None;
    }
    new.into_iter().zip(old).find_map(|(new, old)| {
        let new = usize::from(new.start())..usize::from(new.end());
        let old = usize::from(old.start())..usize::from(old.end());
        let around = current.get(..new.start)? == baseline.get(..old.start)?
            && current.get(new.end..)? == baseline.get(old.end..)?;
        let differs = current.get(new.clone())? != baseline.get(old.clone())?;
        (around && differs).then_some((new, old))
    })
}

fn conditions(function: &str) -> Option<Vec<TextRange>> {
    let parse = parse_clean_source_file_memoized(function)?;
    let tree = parse.tree();
    let returned = tree
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|owner| returned_condition(&owner));
    Some(
        tree.syntax()
            .descendants()
            .filter_map(|node| {
                ast::IfExpr::cast(node.clone())
                    .and_then(|expression| expression.condition())
                    .or_else(|| ast::WhileExpr::cast(node.clone())?.condition())
                    .or_else(|| ast::MatchGuard::cast(node)?.condition())
            })
            .chain(returned)
            .map(|condition| condition.syntax().text_range())
            .collect(),
    )
}

/// The last expression of a function that returns a `bool`, when it compares
/// or asks: `v.len() > 3`, `!name.starts_with("_")`.
fn returned_condition(owner: &ast::Fn) -> Option<ast::Expr> {
    if owner.ret_type()?.ty()?.syntax().text() != "bool" {
        return None;
    }
    owner.body()?.tail_expr().filter(|tail| {
        matches!(
            tail,
            ast::Expr::BinExpr(_)
                | ast::Expr::MethodCallExpr(_)
                | ast::Expr::ParenExpr(_)
                | ast::Expr::PrefixExpr(_)
        )
    })
}

/// `condition` with the value of each constant it names in place of the name.
fn with_constants_read(
    condition: &str,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut read = condition.to_string();
    for name in screaming_identifiers(&mask_comments_and_strings(condition)) {
        read = replace_words(&read, &name, &constant(&name)?)?;
    }
    Some(read)
}

/// The names that `condition` reads, when it is made only of comparisons,
/// connectives, integer arithmetic, literals and names.
fn condition_names(condition: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(&format!("fn f() -> bool {{ {condition} }}"))?;
    let tree = parse.tree();
    let tail = tree
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .tail_expr()?;
    let mut names = Vec::new();
    for expression in tail.syntax().descendants().filter_map(ast::Expr::cast) {
        match expression {
            ast::Expr::BinExpr(_)
            | ast::Expr::ParenExpr(_)
            | ast::Expr::PrefixExpr(_)
            | ast::Expr::Literal(_) => {}
            ast::Expr::PathExpr(path) => {
                names.push(path.path()?.as_single_name_ref()?.text().to_string());
            }
            _ => return None,
        }
    }
    (!names.is_empty()).then_some(names)
}

/// Whether `condition` holds arithmetic, not only comparisons.
fn computes(condition: &str) -> bool {
    let masked = mask_comments_and_strings(condition);
    masked.contains(['+', '-', '*', '/', '%', '^'])
        || masked.contains("<<")
        || masked.contains(">>")
        || masked.replace("&&", "").contains('&')
        || masked.replace("||", "").contains('|')
}

/// The names that `condition` reads anywhere under arithmetic, a sign or a
/// method call.
fn computed_names(condition: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(&format!("fn f() -> bool {{ {condition} }}"))?;
    let computes = |node: &SyntaxNode| {
        ast::MethodCallExpr::can_cast(node.kind())
            || ast::PrefixExpr::cast(node.clone())
                .is_some_and(|prefix| prefix.op_kind() != Some(ast::UnaryOp::Not))
            || ast::BinExpr::cast(node.clone())
                .is_some_and(|binary| matches!(binary.op_kind(), Some(ast::BinaryOp::ArithOp(_))))
    };
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .filter(|path| path.syntax().ancestors().any(|node| computes(&node)))
            .map(|path| path.syntax().text().to_string())
            .collect(),
    )
}

/// One call of an owner's name in a test body.
struct OwnerCall {
    /// The name and its arguments, as the test spells them.
    text: String,
    arguments: Vec<String>,
    /// Where the name stands in the body.
    start: usize,
    /// Where its closing parenthesis stands.
    end: usize,
    /// The names of the path before it: `["other"]` for `other::f(1)`.
    path: Vec<String>,
    /// Whether it is `x.f(1)`.
    on_a_receiver: bool,
}

/// Every call of `name` in the code of `body` with its arguments. `None` when
/// the body names it other than in a call.
fn owner_calls(body: &str, name: &str) -> Option<Vec<OwnerCall>> {
    let masked = mask_comments_and_strings(body);
    let word =
        |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    let mut calls = Vec::new();
    for (start, _) in masked.match_indices(name) {
        let end = start + name.len();
        let bytes = masked.as_bytes();
        if word(start.checked_sub(1).and_then(|before| bytes.get(before))) || word(bytes.get(end)) {
            continue;
        }
        if bytes.get(end) != Some(&b'(') {
            return None;
        }
        // Measured in the masked text: `'('` opens nothing.
        let length = super::super::delimited_contents_at(&masked, end)?.len();
        let inside = body.get(end + 1..end + 1 + length)?;
        let read = read_quoted_literals(inside, true);
        let mut path = Vec::new();
        let mut before = masked.get(..start)?.trim_end();
        while let Some(rest) = before.strip_suffix("::") {
            let rest = rest.trim_end();
            let head = rest.trim_end_matches(|ch: char| ch.is_ascii_alphanumeric() || ch == '_');
            path.insert(0, rest.get(head.len()..)?.to_string());
            before = head.trim_end();
        }
        calls.push(OwnerCall {
            text: format!("{name}({})", inside.trim()),
            arguments: split_arguments(read.as_deref().unwrap_or(inside)),
            start,
            end: end + 1 + length,
            on_a_receiver: path.is_empty() && before.ends_with('.') && !before.ends_with(".."),
            path,
        });
    }
    (!calls.is_empty()).then_some(calls)
}

/// The call of `name` in `tests` that `call` was read from, as the test spells
/// it: `f(',')` for `f(44u32)`. A path before the name is kept.
pub(super) fn call_as_written(call: &str, name: &str, tests: &[&TestSummary]) -> Option<String> {
    let at = call.find(&format!("{name}("))?;
    let (path, read) = call.split_at_checked(at)?;
    tests
        .iter()
        .filter_map(|test| owner_calls(test.body.as_str(), name))
        .flatten()
        .map(|written| written.text)
        .find(|written| char_literal::read_chars(written).as_deref() == Some(read))
        .map(|written| format!("{path}{written}"))
}

/// The arguments in `inside`, a call's text between its parentheses. A comma
/// or a bracket in a string separates nothing.
fn split_arguments(inside: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(inside);
    let mut depth = 0usize;
    let mut ends = Vec::new();
    for (at, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => ends.push(at),
            _ => {}
        }
    }
    ends.push(inside.len());
    let mut start = 0;
    let mut arguments = Vec::new();
    for end in ends {
        let argument = inside.get(start..end).unwrap_or_default().trim();
        start = end + 1;
        if !argument.is_empty() {
            arguments.push(argument.to_string());
        }
    }
    arguments
}

#[cfg(test)]
mod tests;
