//! A related test that already puts the changed boundary input through an
//! uncredited truthiness assertion (#17344).
//!
//! `self.assertFalse(exactly_n([], -1))`, `self.assertTrue(f(2))`,
//! `assert f(2)` and `assert not f(2)` stay smoke oracles unless #13620's
//! narrow bool-owner exception credits them (a provably `bool` owner, literal
//! arguments, no patching): static evidence cannot tell whether the
//! truthiness of the result moves with the edit. When such an assertion's
//! own owner call binds inputs for which the old and the new changed
//! comparison evaluate differently, the test may already catch the edit, so a
//! repair card that asks for that boundary assertion is not established. The
//! finding stays `weakly_exposed` with the limitation disclosed and no repair
//! target; the assertion itself is never credited. A test that patches the
//! owner may not run it at all; withholding the card there is the fail-closed
//! direction too, since strengthening a patched assertion would not
//! discriminate the edit either.
//!
//! The rule reads one changed line on each side: `if`/`elif`/`while <cmp>:`
//! or `return <cmp>`, where `<cmp>` is one comparison between a stable owner
//! parameter, `len()` of one, a literal or an unrebound module constant (the
//! operand grammar of `connective_swap.rs`, plus `len`). Inputs come from the
//! owner calls the boundary rule binds (`boundary.rs`); a `len()` input is
//! also read from the assertion's own call when it is a string, bytes, a
//! repeated string (`"a" * 63`) or a list/tuple display.
//!
//! Second trigger (kjd/idna `valid_label_length`): when that call passes a
//! parameter the changed comparison reads an argument static evidence cannot
//! evaluate (`make_label(63)`, `prefix + suffix`) while every other operand is
//! readable, whether the input crosses the boundary is unknown and the test
//! may still catch the edit, so the card is withheld the same way with an
//! `unread_bool_boundary_call:` line. A split reading anywhere wins over an
//! unread one. A parameter the call does not pass, an operand the rule does
//! not read, or a call whose readable inputs agree on both sides leaves the
//! finding to the other rules.

use super::approx_band::parse_expression;
use super::bool_oracle::count_bindings;
use super::boundary::{
    CallRow, owner_call_names, owner_call_rows_for_candidate, static_operand, unrebound_constants,
};
use super::connective_swap::{Token, compare, comparison, simple_operand, spellings};
use super::guard_activation::name_rebound_in_owner;
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use super::sink_alignment::binds_by_walrus;
use super::source_facts::parse_module_result;
use super::{PythonAssertion, PythonOwner, expr_full_name};
use crate::domain::OracleStrength;
use rustpython_parser::Tok;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::{Path, PathBuf};

/// The first uncredited truthiness assertion found to call the owner with an
/// input the edit treats differently or, failing that, with a computed input
/// the changed comparison reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UncreditedBoolBoundaryCall {
    pub(super) test_name: String,
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) assertion: String,
    pub(super) reading: BoundaryCallReading,
}

/// How the assertion's owner call meets the changed comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BoundaryCallReading {
    /// Its literal inputs give the old and the new comparison different
    /// truth values.
    Split,
    /// It passes this owner parameter, which the changed comparison reads
    /// (`n` or `len(n)`), an argument static evidence cannot evaluate
    /// (`"a" * k`, `hebrew + geresh`, a helper call), so whether the input
    /// crosses the changed boundary is unknown.
    Unread { parameter: String },
}

impl UncreditedBoolBoundaryCall {
    pub(super) fn evidence(&self) -> String {
        let prefix = match self.reading {
            BoundaryCallReading::Split => "uncredited_bool_boundary_call",
            BoundaryCallReading::Unread { .. } => "unread_bool_boundary_call",
        };
        format!(
            "{prefix}: {}:{} {} `{}`",
            // Stable slash separators, as `output::path::display_path`
            // writes them; `analysis` does not depend on `output`.
            self.file.to_string_lossy().replace('\\', "/"),
            self.line,
            self.test_name,
            self.assertion
        )
    }

    pub(super) fn missing(&self, owner: &str) -> String {
        if let BoundaryCallReading::Unread { parameter } = &self.reading {
            return format!(
                "Related test `{}` already calls `{owner}` with a computed `{parameter}` that the changed comparison reads, and asserts the result with a truthiness form (`{}`) that static evidence does not credit as an exact pin; static evidence cannot tell whether that input crosses the changed boundary, so the test may already catch this change and no repair target is named. Run that test against the change, or assert the exact result (`assertEqual`/`==`) so static evidence can read it.",
                self.test_name, self.assertion
            );
        }
        format!(
            "Related test `{}` already calls `{owner}` with an input the changed comparison treats differently, but asserts the result with a truthiness form (`{}`) that static evidence does not credit as an exact pin; it may already catch this change, so no repair target is named. Run that test against the change, or assert the exact result (`assertEqual`/`==`) so static evidence can read it.",
            self.test_name, self.assertion
        )
    }
}

pub(super) fn uncredited_bool_boundary_call(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<UncreditedBoolBoundaryCall> {
    let new = changed_comparison(line_text)?;
    let old = changed_comparison(old_line_text?)?;
    if old == new {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let mut unread = None;
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        let Some(rows) = owner_call_rows_for_candidate(owner, &constants, candidate) else {
            continue;
        };
        let names = owner_call_names(owner, test, false);
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| assertion.oracle_strength.rank() < OracleStrength::Strong.rank())
        {
            let Some(call) = truthiness_owner_call(assertion, &names) else {
                continue;
            };
            let last = assertion.line + assertion.text.lines().count().saturating_sub(1);
            let found = |reading| UncreditedBoolBoundaryCall {
                test_name: test.name.clone(),
                file: test.file.clone(),
                line: assertion.line,
                assertion: assertion.text.trim().to_string(),
                reading,
            };
            let context = CallContext {
                call: &call,
                owner,
                owner_source,
                constants: &constants,
            };
            for row in rows
                .iter()
                .filter(|row| row.file == test.file && (assertion.line..=last).contains(&row.line))
            {
                match row_reading(row, &old, &new, &context) {
                    Some(BoundaryCallReading::Split) => {
                        return Some(found(BoundaryCallReading::Split));
                    }
                    Some(reading) if unread.is_none() => unread = Some(found(reading)),
                    _ => {}
                }
            }
        }
    }
    unread
}

/// The single comparison a changed `if`/`elif`/`while` or `return` line
/// tests, as spelled; None for any other line or operand shape.
fn changed_comparison(line: &str) -> Option<String> {
    let tokens = spellings(line)?;
    let body: &[Token] = match tokens.split_first()? {
        ((Tok::If | Tok::Elif | Tok::While, _), rest) => match rest.split_last()? {
            ((Tok::Colon, _), body) => body,
            _ => return None,
        },
        ((Tok::Return, _), rest) => rest,
        _ => return None,
    };
    if !body.iter().any(|(tok, _)| comparison(tok).is_some()) {
        return None;
    }
    simple_operand(body).or_else(|| len_comparison(body))
}

/// `x <cmp> y` where a side is `len(name)` and the other a name or a scalar
/// literal (`len(label) <= 63`), as spelled; None for anything else.
fn len_comparison(tokens: &[Token]) -> Option<String> {
    let at = tokens
        .iter()
        .position(|(tok, _)| comparison(tok).is_some())?;
    let (left, right) = (&tokens[..at], &tokens[at + 1..]);
    if !(len_parameter(left).is_some() || len_parameter(right).is_some()) {
        return None;
    }
    // A plain side is one `simple_operand` accepts on both sides of the
    // same comparison.
    let side = |part: &[Token]| {
        len_parameter(part).is_some()
            || simple_operand(&[part, &tokens[at..=at], part].concat()).is_some()
    };
    (side(left) && side(right)).then(|| {
        let spell = |part: &[Token]| {
            part.iter()
                .map(|(_, text)| text.as_str())
                .collect::<String>()
        };
        format!("{} {} {}", spell(left), tokens[at].1, spell(right))
    })
}

/// The name a `len(name)` side measures.
fn len_parameter(part: &[Token]) -> Option<&str> {
    match part {
        [
            (Tok::Name { .. }, callee),
            (Tok::Lpar, _),
            (Tok::Name { .. }, name),
            (Tok::Rpar, _),
        ] if callee == "len" => Some(name.as_str()),
        _ => None,
    }
}

/// What one assertion's owner call is read against: the call itself (for
/// the arguments it passes) and the owner and constants its row binds.
struct CallContext<'a> {
    call: &'a ast::ExprCall,
    owner: &'a PythonOwner,
    owner_source: Option<&'a str>,
    constants: &'a [PythonModuleConstant],
}

/// How one comparison side reads for one call row.
enum Side {
    Value(String),
    /// An owner parameter the call passes an argument the reader could not
    /// evaluate.
    Unread(String),
    Unknown,
}

/// Whether the old and the new comparison read this call's inputs to
/// different truth values, or could not be read only because the call
/// passes a computed argument the comparison reads. None otherwise.
fn row_reading(
    row: &CallRow,
    old: &str,
    new: &str,
    context: &CallContext<'_>,
) -> Option<BoundaryCallReading> {
    let mut unread = None;
    let mut truths = Vec::new();
    for condition in [old, new] {
        let tokens = spellings(condition)?;
        let at = tokens
            .iter()
            .position(|(tok, _)| comparison(tok).is_some())?;
        let operator = comparison(&tokens[at].0)?;
        let mut values = Vec::new();
        for part in [&tokens[..at], &tokens[at + 1..]] {
            match side_reading(part, row, context) {
                Side::Value(value) => values.push(value),
                Side::Unread(parameter) => {
                    unread.get_or_insert(parameter);
                }
                Side::Unknown => return None,
            }
        }
        if let [left, right] = values.as_slice() {
            truths.push(compare(left, operator, right));
        }
    }
    if let Some(parameter) = unread {
        return Some(BoundaryCallReading::Unread { parameter });
    }
    match truths.as_slice() {
        [Some(before), Some(after)] if before != after => Some(BoundaryCallReading::Split),
        _ => None,
    }
}

/// One comparison side for one call row: a literal, an unrebound module
/// constant, a stable owner parameter's bound value, or `len()` of a stable
/// owner parameter whose argument is a literal display, string or repeated
/// string. A stable parameter the call passes an argument the reader
/// cannot evaluate is `Unread`.
fn side_reading(part: &[Token], row: &CallRow, context: &CallContext<'_>) -> Side {
    let value = |text: Option<String>| text.map_or(Side::Unknown, Side::Value);
    match part {
        [(Tok::Name { .. }, name)] if is_stable_parameter(name, context) => {
            match row.bindings.get(name.as_str()) {
                Some(binding) => Side::Value(binding.value.clone()),
                None => unread_argument(name, context),
            }
        }
        [(Tok::Name { .. }, name)] if is_parameter(name, context.owner) => Side::Unknown,
        _ => match len_parameter(part) {
            Some(name) if is_stable_parameter(name, context) => {
                let measured = call_argument(context.call, context.owner, name)
                    .and_then(literal_len)
                    .or_else(|| {
                        row.bindings
                            .get(name)
                            .and_then(|binding| parse_expression(&binding.value))
                            .as_ref()
                            .and_then(literal_len)
                    });
                match measured {
                    Some(length) => Side::Value(length.to_string()),
                    None => unread_argument(name, context),
                }
            }
            Some(_) => Side::Unknown,
            None => value(static_operand(
                &part
                    .iter()
                    .map(|(_, text)| text.as_str())
                    .collect::<String>(),
                context.constants,
            )),
        },
    }
}

/// `Unread` when the call passes `name` an argument, `Unknown` when it does
/// not (a default the row could not bind, or an unpack).
fn unread_argument(name: &str, context: &CallContext<'_>) -> Side {
    if call_argument(context.call, context.owner, name).is_some() {
        Side::Unread(name.to_string())
    } else {
        Side::Unknown
    }
}

fn is_parameter(name: &str, owner: &PythonOwner) -> bool {
    owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == name)
}

/// An owner parameter the body never rebinds. Only a withheld repair target
/// rides on this reading, so a parameter counts once no binding of it is
/// found in the owner body, even where a loop keeps `term_facts` from
/// calling it stable. The parsed body is read first: the line scan takes a
/// docstring's `:param pos: Index ...` for an annotated rebinding (#17344,
/// idna `valid_contexto`) and is kept only where the owner does not parse on
/// its own.
fn is_stable_parameter(name: &str, context: &CallContext<'_>) -> bool {
    if !is_parameter(name, context.owner) {
        return false;
    }
    if context.owner.term_facts.is_stable_parameter(name) {
        return true;
    }
    let Some(source) = context.owner_source else {
        return false;
    };
    !parsed_owner_rebinds(source, context.owner, name)
        .unwrap_or_else(|| name_rebound_in_owner(source, context.owner, name))
}

/// Whether the owner's parsed body binds `name` anywhere (an assignment,
/// loop or `with` target, `del`, `global`/`nonlocal`, a nested definition or
/// a walrus), or None when the owner's lines do not parse on their own.
fn parsed_owner_rebinds(source: &str, owner: &PythonOwner, name: &str) -> Option<bool> {
    let lines: Vec<&str> = source
        .lines()
        .skip(owner.start_line.checked_sub(1)?)
        .take(owner.end_line.checked_sub(owner.start_line)? + 1)
        .collect();
    let indent = lines
        .first()
        .map(|line| line.len() - line.trim_start().len())?;
    let mut text = String::new();
    for line in &lines {
        // A line indented less than the `def` (a docstring continuation)
        // cannot be dedented safely: leave the reading to the line scan.
        let dedented = match line.get(..indent) {
            Some(prefix) if prefix.trim().is_empty() => line.get(indent..)?,
            _ if line.trim().is_empty() => "",
            _ => return None,
        };
        text.push_str(dedented);
        text.push('\n');
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("owner.py"), &text) else {
        return None;
    };
    let body = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(&function.body),
        Stmt::AsyncFunctionDef(function) if function.name.as_str() == owner.name => {
            Some(&function.body)
        }
        _ => None,
    })?;
    Some(count_bindings(body, name) > 0 || binds_by_walrus(&text, name))
}

/// The argument expression the call passes for one owner parameter, by
/// keyword or by declaration position; None when it passes none or uses an
/// unpack, whose binding is undecidable.
fn call_argument<'c>(call: &'c ast::ExprCall, owner: &PythonOwner, name: &str) -> Option<&'c Expr> {
    if call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
        || call.keywords.iter().any(|keyword| keyword.arg.is_none())
    {
        return None;
    }
    if let Some(keyword) = call
        .keywords
        .iter()
        .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name))
    {
        return Some(&keyword.value);
    }
    let position = owner
        .parameters
        .iter()
        .filter(|parameter| !parameter.keyword_only)
        .position(|parameter| parameter.name == name)?;
    call.args.get(position)
}

/// `len()` of a literal: a string or bytes constant, that constant repeated
/// by an integer literal (`"a" * 63`), or a list/tuple display without an
/// unpack. None for anything else.
fn literal_len(expr: &Expr) -> Option<usize> {
    let constant_len = |expr: &Expr| match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => Some(text.chars().count()),
            ast::Constant::Bytes(bytes) => Some(bytes.len()),
            _ => None,
        },
        _ => None,
    };
    let count = |expr: &Expr| match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(number) => number.to_string().parse::<i64>().ok(),
            _ => None,
        },
        _ => None,
    };
    match expr {
        Expr::List(list) if !list.elts.iter().any(|elt| matches!(elt, Expr::Starred(_))) => {
            Some(list.elts.len())
        }
        Expr::Tuple(tuple) if !tuple.elts.iter().any(|elt| matches!(elt, Expr::Starred(_))) => {
            Some(tuple.elts.len())
        }
        Expr::BinOp(binop) if binop.op == ast::Operator::Mult => {
            let (length, times) = match (constant_len(&binop.left), constant_len(&binop.right)) {
                (Some(length), None) => (length, count(&binop.right)?),
                (None, Some(length)) => (length, count(&binop.left)?),
                _ => return None,
            };
            // A negative count repeats nothing, as Python does.
            length.checked_mul(usize::try_from(times.max(0)).ok()?)
        }
        other => constant_len(other),
    }
}

/// The owner call of `assert owner(..)`, `assert not owner(..)`,
/// `x.assertTrue(owner(..))` or `x.assertFalse(owner(..))`: a truthiness
/// check made directly on an owner call. The receiver is not checked; a
/// project helper with the same name is treated the same, which only
/// withholds a repair card.
fn truthiness_owner_call(assertion: &PythonAssertion, names: &[String]) -> Option<ast::ExprCall> {
    let owner_call = |expr: Expr| match expr {
        Expr::Call(call)
            if expr_full_name(call.func.as_ref()).is_some_and(|name| names.contains(&name)) =>
        {
            Some(call)
        }
        _ => None,
    };
    let text = assertion.text.trim();
    if let Some(rest) = text.strip_prefix("assert")
        && rest.starts_with([' ', '('])
    {
        let gate = assertion.gate_text.trim();
        let expr = gate
            .strip_prefix("assert")
            .and_then(|rest| parse_expression(rest.trim()))?;
        return match expr {
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => owner_call(*unary.operand),
            other => owner_call(other),
        };
    }
    let Some(Expr::Call(call)) = parse_expression(text) else {
        return None;
    };
    let truthiness = matches!(call.func.as_ref(), Expr::Attribute(attribute)
        if matches!(attribute.attr.as_str(), "assertTrue" | "assertFalse"));
    if !truthiness {
        return None;
    }
    call.args.into_iter().next().and_then(owner_call)
}
