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
//!
//! Withholding only. Refused: a condition that reads anything else but unchanged
//! parameters, a name that the owner binds again, a test that names the owner
//! other than in a call, and an argument that is not a literal, a local that
//! holds one, or a column of a constant table.

use super::module_const_inline::{replace_words, screaming_identifiers};
use super::owner_fold::{Folded, OwnerFold};
use super::{
    INTEGER_SUFFIXES, Value, bool_payload_operand_range, case_row_bindings, char_literal,
    code_name_tokens, let_bound_argument, owner_name_rebinds_in_test, read_quoted_literals,
    table_runs, versions_differ_on_small_inputs,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, TextRange, ast,
    ast::{HasGenericParams, HasName},
};

/// One call at which the changed condition of `owner` gives the same answer as
/// in `baseline`, its text on the base side, when it does at every call that
/// `tests` make. `None` when a call separates them or anything is not read.
/// `constant` gives the value a named constant has on both versions.
pub(in crate::analysis) fn condition_agrees_at_every_call(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    index: Option<&RustIndex>,
    constant: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    // A recursive owner reads the condition again, at arguments of its own.
    if code_name_tokens(owner.body.as_str(), &owner.name) != 1 {
        return None;
    }
    let change = ChangedCondition::read(owner.body.as_str(), baseline, constant)?;
    // An equivalent rewrite has no input to ask for.
    if !versions_differ_on_small_inputs(&change.current, &change.baseline) {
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
            if !change.agrees_at(test, &arguments)? {
                return None;
            }
            example.get_or_insert(call);
        }
    }
    example
}

/// Whether the edit of one condition of `owner`, from `before` to `after`,
/// gives another answer for the `arguments` that `test` passes. A test on that
/// call's result then sees the edit, whichever part of the condition moved:
/// `f(1, 5)` separates `a > 0 && n > 5` from `a > 0 && n >= 5`, and `f(0, 5)`
/// does not. `false` when anything is not read.
pub(in crate::analysis) fn condition_edit_separates_at(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    test: &TestSummary,
    arguments: &[String],
    constant: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let current = owner.body.as_str();
    if after.is_empty() || current.matches(after).count() != 1 {
        return false;
    }
    let baseline = current.replacen(after, before, 1);
    ChangedCondition::read(current, &baseline, constant)
        .and_then(|change| change.agrees_at(test, arguments))
        .is_some_and(|agrees| !agrees)
}

struct ChangedCondition {
    current: OwnerFold,
    baseline: OwnerFold,
    /// How many arguments a call passes, a receiver aside.
    parameters: usize,
    /// The positions of the parameters that the condition reads.
    read: Vec<usize>,
}

impl ChangedCondition {
    fn read(
        current: &str,
        baseline: &str,
        constant: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(current)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        if function.generic_param_list().is_some() {
            return None;
        }
        let (new, old) = sole_changed_condition(current, baseline)?;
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
        let new = with_constants_read(new, &constant)?;
        let old = with_constants_read(old, &constant)?;
        let (new, old) = (new.as_str(), old.as_str());
        let names = condition_names(new)?;
        let old_names = condition_names(old)?;
        let mut declared = Vec::new();
        let mut read = Vec::new();
        let list = function.param_list()?;
        for (position, param) in list.params().enumerate() {
            let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                continue;
            };
            let name = pattern.name()?.text().to_string();
            if !names.contains(&name) && !old_names.contains(&name) {
                continue;
            }
            let ty = param.ty()?.syntax().text().to_string();
            if pattern.mut_token().is_some()
                || pattern.ref_token().is_some()
                || !(ty == "char" || INTEGER_SUFFIXES.contains(&ty.as_str()))
            {
                return None;
            }
            declared.push((name, ty));
            read.push(position);
        }
        // Every name is one of those parameters, and is bound only there.
        if !names.iter().chain(&old_names).all(|name| {
            declared.iter().any(|(declared, _)| declared == name)
                && bindings.iter().filter(|bound| *bound == name).count() == 1
        }) {
            return None;
        }
        let signature = declared
            .iter()
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let function_of = |condition: &str| {
            let text = format!("fn condition({signature}) -> bool {{ {condition} }}");
            read_quoted_literals(&text, true).unwrap_or(text)
        };
        let (new_text, old_text) = (function_of(new), function_of(old));
        // Arithmetic must stay inside the one width its operands share.
        let range = bool_payload_operand_range(&new_text);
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

    /// Whether both versions give one answer for `arguments`, in every row
    /// when they are the columns of a table.
    fn agrees_at(&self, test: &TestSummary, arguments: &[String]) -> Option<bool> {
        if arguments.len() != self.parameters {
            return None;
        }
        let arguments = self
            .read
            .iter()
            .map(|position| arguments.get(*position).cloned())
            .collect::<Option<Vec<_>>>()?;
        let arguments = let_bound_argument::with_let_bound_literals(test.body.as_str(), arguments);
        let runs = table_runs(test, &arguments)?;
        let mut agrees = true;
        for run in runs {
            let run = run
                .into_iter()
                .map(|argument| char_literal::read_chars(&argument).unwrap_or(argument))
                .collect::<Vec<_>>();
            let at = |fold: &OwnerFold| match fold.at(None, &fold.call_values(&run)?)? {
                Folded::Scalar(Value::Bool(answer)) => Some(answer),
                _ => None,
            };
            agrees &= at(&self.current)? == at(&self.baseline)?;
        }
        Some(agrees)
    }
}

/// The one `if`, `while` or match-guard condition in which `current` differs
/// from `baseline`, as spelled in each. `None` when they differ elsewhere.
fn sole_changed_condition<'a>(current: &'a str, baseline: &'a str) -> Option<(&'a str, &'a str)> {
    let (new, old) = (conditions(current)?, conditions(baseline)?);
    if new.len() != old.len() {
        return None;
    }
    new.into_iter().zip(old).find_map(|(new, old)| {
        let new = usize::from(new.start())..usize::from(new.end());
        let old = usize::from(old.start())..usize::from(old.end());
        let around = current.get(..new.start)? == baseline.get(..old.start)?
            && current.get(new.end..)? == baseline.get(old.end..)?;
        let (new, old) = (current.get(new)?, baseline.get(old)?);
        (around && new != old).then_some((new, old))
    })
}

fn conditions(function: &str) -> Option<Vec<TextRange>> {
    let parse = parse_clean_source_file_memoized(function)?;
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(|node| {
                ast::IfExpr::cast(node.clone())
                    .and_then(|expression| expression.condition())
                    .or_else(|| ast::WhileExpr::cast(node.clone())?.condition())
                    .or_else(|| ast::MatchGuard::cast(node)?.condition())
            })
            .map(|condition| condition.syntax().text_range())
            .collect(),
    )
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
