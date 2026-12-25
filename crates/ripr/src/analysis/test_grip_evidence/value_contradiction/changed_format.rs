//! Compare the two versions of a changed `format!` at every call the related
//! tests make.
//!
//! `f(0, 0) == "0-0"` cannot tell `format!("{a}-{n}")` from
//! `format!("{n}-{a}")`. The owner is not evaluated, since it returns a
//! string. When its versions differ in one `format!` alone, and that call
//! gives the same text on both for the arguments of every call, the owner
//! returns the same on both versions in every test.
//!
//! Withholding only. Refused: a placeholder with a format specification, an
//! argument of the macro that is no unchanged integer or `&str` parameter, a
//! name that the owner binds again, and a call argument that is not a literal,
//! a local that holds one, or a column of a constant table.

use super::changed_condition::owner_calls;
use super::{
    INTEGER_SUFFIXES, case_row_bindings, code_name_tokens, let_bound_argument,
    owner_name_rebinds_in_test, table_runs,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, AstToken, ast,
    ast::{HasGenericParams, HasName},
};
use std::ops::Range;

/// One call at which the changed `format!` of `owner` gives the same text as
/// in `baseline`, its text on the base side, when it does at every call that
/// `tests` make. `None` when a call separates them or anything is not read.
pub(in crate::analysis) fn format_agrees_at_every_call(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    index: Option<&RustIndex>,
) -> Option<String> {
    // A recursive owner formats again, at arguments of its own.
    if code_name_tokens(owner.body.as_str(), &owner.name) != 1 {
        return None;
    }
    let change = ChangedFormat::read(owner.body.as_str(), baseline)?;
    let mut example = None;
    for test in tests {
        if code_name_tokens(test.body.as_str(), &owner.name) == 0 {
            continue;
        }
        if case_row_bindings(test).is_some() || owner_name_rebinds_in_test(test, owner, index) {
            return None;
        }
        for (call, arguments) in owner_calls(test.body.as_str(), &owner.name)? {
            if !change.agrees_at(test, &arguments)? {
                return None;
            }
            example.get_or_insert(call);
        }
    }
    example
}

/// A piece of the text that a `format!` gives.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    /// The parameter at this position.
    Parameter(usize),
}

struct ChangedFormat {
    current: Vec<Piece>,
    baseline: Vec<Piece>,
    parameters: Vec<Option<Shown>>,
}

/// How a parameter's literal argument is shown by `{}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Integer,
    Text,
}

impl ChangedFormat {
    fn read(current: &str, baseline: &str) -> Option<Self> {
        let (new, old) = sole_changed_formats(current, baseline)?;
        let names = parameters_of(current)?;
        let change = Self {
            current: pieces(current.get(new)?, &names)?,
            baseline: pieces(baseline.get(old)?, &names)?,
            parameters: names.into_iter().map(|(_, shown)| shown).collect(),
        };
        // An equivalent rewrite has no input to ask for.
        (change.current != change.baseline).then_some(change)
    }

    fn agrees_at(&self, test: &TestSummary, arguments: &[String]) -> Option<bool> {
        if arguments.len() != self.parameters.len() {
            return None;
        }
        let arguments =
            let_bound_argument::with_let_bound_literals(test.body.as_str(), arguments.to_vec());
        let mut agrees = true;
        for run in table_runs(test, &arguments)? {
            agrees &= self.text(&self.current, &run)? == self.text(&self.baseline, &run)?;
        }
        Some(agrees)
    }

    /// What `pieces` give for the arguments of one call.
    fn text(&self, pieces: &[Piece], run: &[String]) -> Option<String> {
        pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => Some(text.clone()),
                Piece::Parameter(position) => {
                    shown_literal(run.get(*position)?, (*self.parameters.get(*position)?)?)
                }
            })
            .collect()
    }
}

/// The text that `{}` gives for a literal argument.
fn shown_literal(argument: &str, shown: Shown) -> Option<String> {
    let argument = argument.trim();
    match shown {
        Shown::Integer => {
            let (sign, digits) = argument
                .strip_prefix('-')
                .map_or(("", argument), |digits| ("-", digits));
            let digits = INTEGER_SUFFIXES
                .iter()
                .find_map(|suffix| digits.strip_suffix(suffix))
                .unwrap_or(digits)
                .replace('_', "");
            let value = digits.parse::<u128>().ok()?;
            Some(if value == 0 {
                "0".to_string()
            } else {
                format!("{sign}{value}")
            })
        }
        Shown::Text => {
            let text = argument.strip_prefix('"')?.strip_suffix('"')?;
            (!text.contains(['"', '\\'])).then(|| text.to_string())
        }
    }
}

/// The parameters of `function` with how each is shown, `None` for one that is
/// not read. A name bound twice is not read either.
fn parameters_of(function: &str) -> Option<Vec<(String, Option<Shown>)>> {
    let parse = parse_clean_source_file_memoized(function)?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let list = owner.param_list()?;
    if owner.generic_param_list().is_some() || list.self_param().is_some() {
        return None;
    }
    let bindings = owner
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .map(|name| name.text().to_string())
        .collect::<Vec<_>>();
    list.params()
        .map(|parameter| {
            let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
                return None;
            };
            let name = pattern.name()?.text().to_string();
            let ty = parameter.ty()?.syntax().text().to_string();
            let shown = if INTEGER_SUFFIXES.contains(&ty.as_str()) {
                Some(Shown::Integer)
            } else {
                (ty == "&str").then_some(Shown::Text)
            };
            let once = pattern.mut_token().is_none()
                && bindings.iter().filter(|bound| **bound == name).count() == 1;
            Some((name, shown.filter(|_| once)))
        })
        .collect()
}

/// The pieces of `format!("..", a, b)`, whose arguments are parameters.
fn pieces(call: &str, parameters: &[(String, Option<Shown>)]) -> Option<Vec<Piece>> {
    let source = format!("fn f() {{ ({}) }}", arguments_of(call)?);
    let parse = parse_clean_source_file_memoized(&source)?;
    let tree = parse.tree();
    let body = tree
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?;
    let arguments = match body.tail_expr()? {
        ast::Expr::ParenExpr(one) => vec![one.expr()?],
        ast::Expr::TupleExpr(several) => several.fields().collect(),
        _ => return None,
    };
    let (ast::Expr::Literal(template), rest) = arguments.split_first()? else {
        return None;
    };
    let ast::LiteralKind::String(template) = template.kind() else {
        return None;
    };
    let template = template
        .text()
        .strip_prefix('"')?
        .strip_suffix('"')?
        .to_string();
    if template.contains('\\') {
        return None;
    }
    let positional = rest
        .iter()
        .map(|argument| argument.syntax().text().to_string())
        .collect::<Vec<_>>();
    let parameter = |name: &str| {
        let at = parameters.iter().position(|(own, _)| own == name)?;
        parameters.get(at)?.1.map(|_| Piece::Parameter(at))
    };
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut next = 0;
    let mut left = template.as_str();
    while let Some(at) = left.find(['{', '}']) {
        text.push_str(left.get(..at)?);
        let from = left.get(at..)?;
        if let Some(escaped) = ["{{", "}}"].iter().find(|two| from.starts_with(**two)) {
            text.push_str(escaped.get(..1)?);
            left = from.get(2..)?;
            continue;
        }
        let end = from.find('}')?;
        let name = from.get(1..end)?;
        // A `{:>5}` is refused: its name part holds the specification.
        let piece = if name.is_empty() {
            next += 1;
            parameter(positional.get(next - 1)?)?
        } else if let Ok(position) = name.parse::<usize>() {
            parameter(positional.get(position)?)?
        } else {
            parameter(name)?
        };
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut text)));
        }
        pieces.push(piece);
        left = from.get(end + 1..)?;
    }
    text.push_str(left);
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Some(pieces)
}

/// What stands between the parentheses of a macro call.
fn arguments_of(call: &str) -> Option<&str> {
    call.strip_prefix("format!")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')
}

/// Where the one `format!` stands in which `current` differs from `baseline`.
/// `None` when they differ elsewhere.
fn sole_changed_formats(current: &str, baseline: &str) -> Option<(Range<usize>, Range<usize>)> {
    let (new, old) = (formats(current)?, formats(baseline)?);
    if new.len() != old.len() {
        return None;
    }
    new.into_iter().zip(old).find(|(new, old)| {
        current.get(..new.start) == baseline.get(..old.start)
            && current.get(new.end..) == baseline.get(old.end..)
            && current.get(new.clone()) != baseline.get(old.clone())
    })
}

fn formats(function: &str) -> Option<Vec<Range<usize>>> {
    let parse = parse_clean_source_file_memoized(function)?;
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter(|call| {
                call.path()
                    .is_some_and(|path| path.syntax().text() == "format")
            })
            .map(|call| {
                let range = call.syntax().text_range();
                usize::from(range.start())..usize::from(range.end())
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
