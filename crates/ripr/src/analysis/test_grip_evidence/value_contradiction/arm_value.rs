//! #20467, #21796: the value a changed line returns, when it is one closed
//! value in both versions (`"silver"`, `'b'`, `0.5`, `Tier::Silver`) that the
//! integer fold of [`super::tail_reach`] cannot carry.
//!
//! The fold is needed only for the conditions on the way there. A pin of such
//! a value observes the change when the test's own literal arguments run the
//! owner onto the changed line and the expected operand is the value one of
//! the two versions returns there: the other version returns another one.

use super::{
    FunctionSummary, SeamTail, TestSummary, assertion_operands, call_reaches_tail,
    equality_assertion_shape, owner_call_arguments, single_compared_owner_call_in,
    spell_owner_bare,
};
use crate::analysis::classify::{FloatWidth, declared_variants_compare_by_value, float_literal};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, ast};
use std::cmp::Ordering;

/// One value read from its own text at the owner's declared return type.
#[derive(Clone, Debug, PartialEq, PartialOrd)]
enum ClosedValue {
    /// A plain character or string literal: its text is its value.
    Text(String),
    Float(f64),
    /// The variant's name, in the one enum the owner returns.
    Variant(String),
}

/// The old and new value of the one line the diff changes in an owner.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct ReturnedValueChange {
    return_type: String,
    before: ClosedValue,
    after: ClosedValue,
    /// The new value's text, as the owner spells it on `line`.
    text: String,
    line: usize,
}

impl ReturnedValueChange {
    /// `None` unless `old_line` and the changed line are each one closed
    /// value of the owner's declared return type, or its `return`, and the
    /// two values differ. An enum must be declared once, named by the
    /// owner's file as itself, and compare through a derived `==`.
    pub(in crate::analysis) fn read(
        owner: &FunctionSummary,
        expression: &str,
        line: usize,
        old_line: &str,
        index: &RustIndex,
    ) -> Option<Self> {
        let parse = parse_clean_source_file(owner.body.as_str())?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let return_type = function.ret_type()?.ty()?.syntax().text().to_string();
        let new_line = owner
            .body
            .as_str()
            .lines()
            .nth(line.checked_sub(owner.start_line)?)?;
        let text = returned_text(new_line);
        if text != returned_text(expression)
            || new_line.trim_start().starts_with("return ")
                != old_line.trim_start().starts_with("return ")
        {
            return None;
        }
        let before = closed_value(returned_text(old_line), &return_type)?;
        let after = closed_value(text, &return_type)?;
        if same_value(&before, &after) {
            return None;
        }
        if let (ClosedValue::Variant(old), ClosedValue::Variant(new)) = (&before, &after)
            && !declared_variants_compare_by_value(&return_type, old, new, owner, index)
        {
            return None;
        }
        Some(Self {
            before,
            after,
            text: text.to_string(),
            line,
            return_type,
        })
    }

    /// Whether `oracle_text` is an equality of one bare owner call, whose
    /// literal arguments statically run the owner onto the changed line,
    /// with the value one of the two versions returns there. The caller
    /// settles what the call names and that the assertion runs.
    pub(in crate::analysis) fn pinned_by(
        &self,
        owner: &FunctionSummary,
        oracle_text: &str,
        qualified_owner_path: Option<&str>,
        test: &TestSummary,
        constant: &dyn Fn(&str) -> Option<(String, String)>,
    ) -> bool {
        // `assert_ne!` excludes one value; `debug_assert!` is compiled out of
        // a release test run.
        if equality_assertion_shape(oracle_text).is_some_and(|(inequality, _)| inequality)
            || oracle_text
                .trim_start()
                .trim_start_matches("::")
                .starts_with("debug_")
        {
            return false;
        }
        let spelled = spell_owner_bare(owner, oracle_text, qualified_owner_path, test);
        let (oracle, body) = match &spelled {
            Some((oracle, body)) => (oracle.as_str(), body.as_str()),
            None => (oracle_text, test.body.as_str()),
        };
        let expected: Vec<_> = assertion_operands(oracle, body)
            .into_iter()
            .filter(|operand| owner_call_arguments(operand.text.trim(), &owner.name).is_none())
            .collect();
        let [expected] = expected.as_slice() else {
            return false;
        };
        closed_value(expected.text.trim(), &self.return_type).is_some_and(|expected| {
            same_value(&expected, &self.before) || same_value(&expected, &self.after)
        }) && self.reached_by(owner, oracle, body, constant) == Some(true)
    }

    /// Whether the one owner call `oracle_text` compares provably returns
    /// elsewhere than on the changed line, so both versions give it the same
    /// value. A name the assertion shares with that line (the enum's own, in
    /// `Tier::Silver`) then says nothing about the change.
    pub(in crate::analysis) fn missed_by(
        &self,
        owner: &FunctionSummary,
        oracle_text: &str,
        qualified_owner_path: Option<&str>,
        test: &TestSummary,
        constant: &dyn Fn(&str) -> Option<(String, String)>,
    ) -> bool {
        let spelled = spell_owner_bare(owner, oracle_text, qualified_owner_path, test);
        let (oracle, body) = match &spelled {
            Some((oracle, body)) => (oracle.as_str(), body.as_str()),
            None => (oracle_text, test.body.as_str()),
        };
        self.reached_by(owner, oracle, body, constant) == Some(false)
    }

    fn reached_by(
        &self,
        owner: &FunctionSummary,
        oracle: &str,
        body: &str,
        constant: &dyn Fn(&str) -> Option<(String, String)>,
    ) -> Option<bool> {
        let arguments = single_compared_owner_call_in(owner, oracle, body, false)?;
        call_reaches_tail(
            owner,
            SeamTail::Value(&self.text),
            self.line,
            &arguments,
            constant,
        )
    }
}

/// The value of the one `return` that is all a guard's block does.
pub(super) fn sole_returned_value(guard: &ast::IfExpr) -> Option<ast::Expr> {
    let then = guard.then_branch()?;
    let mut statements = then.statements();
    let returned = match (statements.next(), then.tail_expr()) {
        (None, Some(tail)) => tail,
        (Some(ast::Stmt::ExprStmt(only)), None) if statements.next().is_none() => only.expr()?,
        _ => return None,
    };
    let ast::Expr::ReturnExpr(returned) = returned else {
        return None;
    };
    returned.expr()
}

/// A line's value without the `return`, `;` or `,` around it.
fn returned_text(line: &str) -> &str {
    let line = line.trim();
    let line = line.strip_prefix("return ").unwrap_or(line);
    line.trim_end_matches([';', ',']).trim()
}

fn same_value(left: &ClosedValue, right: &ClosedValue) -> bool {
    left.partial_cmp(right) == Some(Ordering::Equal)
}

fn closed_value(text: &str, return_type: &str) -> Option<ClosedValue> {
    match return_type {
        "f32" => float_literal(text, FloatWidth::F32).map(ClosedValue::Float),
        "f64" => float_literal(text, FloatWidth::F64).map(ClosedValue::Float),
        "char" => plain_quoted(text, '\'').map(ClosedValue::Text),
        "&str" | "&'static str" => plain_quoted(text, '"').map(ClosedValue::Text),
        _ => {
            let (path, variant) = text.rsplit_once("::")?;
            let named = path == return_type || path.ends_with(&format!("::{return_type}"));
            let word = |part: &str| {
                part.starts_with(|first: char| first.is_ascii_alphabetic())
                    && part
                        .chars()
                        .all(|each| each.is_ascii_alphanumeric() || each == '_')
            };
            (named && word(return_type) && text.split("::").all(word))
                .then(|| ClosedValue::Variant(variant.to_string()))
        }
    }
}

/// The content of one literal in `quote`s with no escape, so that two texts
/// are two values.
fn plain_quoted(text: &str, quote: char) -> Option<String> {
    let inside = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inside.contains([quote, '\\', '\n', '\r'])).then(|| inside.to_string())
}

#[cfg(test)]
mod tests;
