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

use self::expected_value::{expected_of_runs, literal_branches, one_expected_value, same_value};
pub(in crate::analysis) use self::list_elements::list_result_of_condition;
use self::operands::{FIELD_PREFIX, Operand, ReadOperands, read_operands};
use super::module_const_inline::{replace_words, screaming_identifiers};
use super::owner_fold::{Folded, OwnerFold};
use super::{
    INTEGER_SUFFIXES, Value, bool_payload_operand_range, case_row_bindings, char_literal,
    code_name_tokens, let_bound_argument, owner_name_rebinds_in_test, read_quoted_literals,
    table_runs, versions_differ_from,
};
use crate::analysis::classify::custom_eq::compares_by_hand;
use crate::analysis::classify::disjunction_boundary::calls_may_be_unseen;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, ast,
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
    if code_name_tokens(owner.body.as_str(), &owner.name) != 1 {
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
        for (call, arguments) in calls {
            if change.agrees_at(test, &arguments)? {
                example.get_or_insert(UnseenCondition::SameAnswer(call));
                continue;
            }
            let versions = (owner.body.as_str(), baseline);
            if call_shows_the_edit(owner, versions, test, &arguments, index, constant)? {
                return None;
            }
            example = Some(UnseenCondition::SameResult(call));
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
/// Where the result is not evaluated, a call that takes a branch with one
/// literal on the old side is compared with the value that the test expects.
/// `Some(false)` when the test passes on both versions for all it shows of
/// that call, and `None` when anything is not read.
pub(in crate::analysis) fn condition_edit_separates_at(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let current = owner.body.as_str();
    if after.is_empty() || current.matches(after).count() != 1 {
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

/// [`condition_edit_separates_at`] for the two texts of the owner.
fn call_shows_the_edit(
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
    let versions = (current, baseline);
    condition_separates_at(owner, versions, test, arguments, index, constant)
        .or_else(|| list_elements::separates_at(versions, test, arguments, index, constant))
}

/// [`condition_edit_separates_at`] by the answers of the condition itself.
fn condition_separates_at(
    owner: &FunctionSummary,
    (current, baseline): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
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
    let old_result_is_expected = || {
        let branches = literal_branches(current, changed)?;
        let expected = expected_of_runs(test, &owner.name, arguments, answers.len())?;
        Some(answers.iter().zip(&expected).all(|(answer, expected)| {
            let is_expected = |holds: bool| {
                let returned = if holds {
                    &branches.taken
                } else {
                    &branches.passed
                };
                returned
                    .as_ref()
                    .map(|returned| same_value(returned, expected))
            };
            // A test that expects the old value and not the new one fails on
            // the new version, so it does show the edit.
            answer.agrees()
                || (is_expected(answer.old) == Some(true) && is_expected(answer.new) != Some(false))
        }))
    };
    let separated = answers.iter().any(|answer| !answer.agrees());
    Some(separated && old_result_is_expected() != Some(true))
}

/// Whether [`condition_edit_separates_at`] can judge the edit at a call that
/// spells its arguments.
pub(in crate::analysis) fn condition_edit_is_read(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
) -> bool {
    let current = owner.body.as_str();
    old_condition(current, before, after)
        .and_then(|before| ChangedCondition::over(current, (after, before), None, &|_: &str| None))
        .is_some_and(|change| change.differs_somewhere())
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

/// Whether `statement` may end the function: a `return`, a `?`, a `break`, or
/// a macro that is not known to hold none (`bail!`).
fn may_leave(statement: &ast::Stmt) -> bool {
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
    statement.syntax().descendants().any(|node| {
        ast::ReturnExpr::can_cast(node.kind())
            || ast::TryExpr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::MacroCall::cast(node).is_some_and(|call| {
                call.path()
                    .is_none_or(|path| !STAYS.contains(&path.syntax().text().to_string().as_str()))
            })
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
            owner_calls(test.body.as_str(), &owner.name)?
                .into_iter()
                .find(|(_, arguments)| {
                    condition_edit_separates_at(owner, edit, test, arguments, index, constant)
                        == Some(true)
                })
                .map(|(call, arguments)| (test, call, arguments))
        })?;
    let (before, after) = edit;
    let current = owner.body.as_str();
    let before = old_condition(current, before, after)?;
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
            for (_, arguments) in owner_calls(test.body.as_str(), &owner.name)? {
                let answers = change.answers_at(test, &arguments)?;
                expected.extend(expected_of_runs(
                    test,
                    &owner.name,
                    &arguments,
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
            if pattern.mut_token().is_some() || pattern.ref_token().is_some() {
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

/// Every call of `name` in the code of `body` with its arguments. `None` when
/// the body names it other than in a call.
fn owner_calls(body: &str, name: &str) -> Option<Vec<(String, Vec<String>)>> {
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
        let arguments = split_arguments(read.as_deref().unwrap_or(inside));
        calls.push((format!("{name}({})", inside.trim()), arguments));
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
        .map(|(written, _)| written)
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
