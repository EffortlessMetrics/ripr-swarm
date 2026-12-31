//! #21796: when an assertion on an owner's result reads the variant the
//! changed line returns, although the integer fold of [`super::tail_reach`]
//! cannot follow the way there.
//!
//! An earlier exit (`if let Some(_) = .. { return Tier::Gold; }`, a loop, a
//! `match`) may answer the test before the changed line does, and then both
//! versions pass. So the expected variant has to be one that no other exit of
//! the owner gives: a call that returns it came from the changed line.

use super::{FunctionSummary, TestSummary, assertion_operands, resolve_operands};
use crate::analysis::classify::declared_variants_compare_by_value;
use crate::analysis::extract::outer_assertion_condition;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{parse_clean_expression, parse_clean_source_file};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};

/// Macros that never leave the function that calls them with a value.
const PLAIN_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "println",
    "vec",
    "write",
    "writeln",
];
const DIVERGING_MACROS: &[&str] = &["panic", "todo", "unimplemented", "unreachable"];

/// The variants only the changed line of an owner gives, or gave.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis) struct SoleVariantExit {
    enum_name: String,
    variants: Vec<String>,
}

impl SoleVariantExit {
    /// `line` holds the variant `after`, which the owner returns there;
    /// `before` is what the old version held. `None` when another exit of the
    /// owner may give either of them, or cannot be read.
    pub(in crate::analysis) fn read(
        owner: &FunctionSummary,
        self_type: Option<&str>,
        line: usize,
        before: Option<&str>,
        after: &str,
        index: &RustIndex,
    ) -> Option<Self> {
        let function = parse_clean_source_file(owner.body.as_str())?
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let returned = function.ret_type()?.ty()?.syntax().text().to_string();
        let enum_name = match returned.rsplit("::").next()?.trim() {
            "Self" => self_type?.to_string(),
            name => name.to_string(),
        };
        let mut exits = Vec::new();
        push_values(ast::Expr::BlockExpr(function.body()?), &mut exits)?;
        push_returns(function.body()?.syntax(), &mut exits)?;
        let mut others = Vec::new();
        let mut changed = None;
        for exit in exits {
            let start = usize::from(exit.syntax().text_range().start());
            let at = owner.start_line + owner.body.get(..start)?.matches('\n').count();
            let variant = variant_of(&exit, &enum_name)?;
            if at != line {
                others.push(variant);
            } else if changed.replace(variant).is_some() {
                return None;
            }
        }
        let changed = changed?;
        if changed != after.rsplit("::").next()?.trim() {
            return None;
        }
        let before = before
            .and_then(|text| parse_clean_expression(text.trim().trim_end_matches(',')))
            .and_then(|value| variant_of(&value, &enum_name));
        if before.as_ref() == Some(&changed) {
            return None;
        }
        let read: Vec<&String> = others.iter().chain(&before).chain([&changed]).collect();
        let std_ordering = enum_name == "Ordering"
            && read
                .iter()
                .all(|name| matches!(name.as_str(), "Less" | "Equal" | "Greater"));
        if !std_ordering
            && !read.iter().all(|name| {
                declared_variants_compare_by_value(&enum_name, &changed, name, owner, index)
            })
        {
            return None;
        }
        let variants: Vec<String> = [Some(changed.clone()), before.clone()]
            .into_iter()
            .flatten()
            .filter(|variant| !others.contains(variant))
            .collect();
        (!variants.is_empty()).then_some(Self {
            enum_name,
            variants,
        })
    }

    /// Whether `oracle_text` asserts that one call of the owner, itself or
    /// through the `let` the assertion reads, is one of those variants. What
    /// the call names, and that the assertion runs, is settled by the caller.
    pub(in crate::analysis) fn pinned_by(
        &self,
        owner_name: &str,
        oracle_text: &str,
        test: &TestSummary,
    ) -> bool {
        let trimmed = oracle_text.trim_start().trim_start_matches("::");
        if trimmed.starts_with("debug_") || trimmed.starts_with("assert_ne!") {
            return false;
        }
        let mut operands = assertion_operands(oracle_text, test.body.as_str());
        if operands.is_empty()
            && let Some(pair) = matched_path(oracle_text)
        {
            operands = resolve_operands(pair, oracle_text, test.body.as_str());
        }
        let [left, right] = operands.as_slice() else {
            return false;
        };
        let expected = |text: &str| {
            parse_clean_expression(text.trim().trim_start_matches('&'))
                .and_then(|value| variant_of(&value, &self.enum_name))
                .is_some_and(|variant| self.variants.contains(&variant))
        };
        (calls(&left.text, owner_name) && expected(&right.text))
            || (calls(&right.text, owner_name) && expected(&left.text))
    }
}

/// `call` and `Enum::Variant` of `assert!(matches!(call, Enum::Variant))`.
fn matched_path(oracle_text: &str) -> Option<Vec<String>> {
    let condition = outer_assertion_condition(oracle_text)?;
    let ast::Expr::MacroExpr(matches) = parse_clean_expression(condition.trim())? else {
        return None;
    };
    let call = matches.macro_call()?;
    if call.path()?.syntax().text() != "matches" {
        return None;
    }
    let tree = call.token_tree()?.syntax().text().to_string();
    let inside = tree.get(1..tree.len().checked_sub(1)?)?;
    let (scrutinee, pattern) = inside.trim().trim_end_matches(',').rsplit_once(',')?;
    // A guard, a second pattern or a payload is no plain path.
    matches!(
        parse_clean_expression(pattern.trim())?,
        ast::Expr::PathExpr(_)
    )
    .then(|| vec![scrutinee.trim().to_string(), pattern.trim().to_string()])
}

/// Whether `text` is one call of a function or method named `owner_name`.
fn calls(text: &str, owner_name: &str) -> bool {
    match parse_clean_expression(text.trim().trim_start_matches('&')) {
        Some(ast::Expr::CallExpr(call)) => match call.expr() {
            Some(ast::Expr::PathExpr(callee)) => callee
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .is_some_and(|name| name.text() == owner_name),
            _ => false,
        },
        Some(ast::Expr::MethodCallExpr(call)) => call
            .name_ref()
            .is_some_and(|name| name.text() == owner_name),
        _ => false,
    }
}

/// The variant of `enum_name` that `value` spells (`Tier::Gold`,
/// `crate::Tier::Gold`, `Self::Gold`).
fn variant_of(value: &ast::Expr, enum_name: &str) -> Option<String> {
    let ast::Expr::PathExpr(path) = value else {
        return None;
    };
    let path = path.path()?;
    let qualifier = path.qualifier()?.segment()?.syntax().text().to_string();
    (qualifier == enum_name || qualifier == "Self")
        .then(|| path.segment()?.name_ref())
        .flatten()
        .map(|name| name.text().to_string())
}

/// Every value `value` may stand for. `None` when one of them is not read.
fn push_values(value: ast::Expr, exits: &mut Vec<ast::Expr>) -> Option<()> {
    match value {
        ast::Expr::BlockExpr(block) if block.modifier().is_none() => match block.tail_expr() {
            Some(tail) => push_values(tail, exits),
            // Without a tail the block has left the function in a statement.
            None => Some(()),
        },
        ast::Expr::ParenExpr(inner) => push_values(inner.expr()?, exits),
        ast::Expr::IfExpr(conditional) => {
            push_values(ast::Expr::BlockExpr(conditional.then_branch()?), exits)?;
            match conditional.else_branch()? {
                ast::ElseBranch::Block(block) => push_values(ast::Expr::BlockExpr(block), exits),
                ast::ElseBranch::IfExpr(next) => push_values(ast::Expr::IfExpr(next), exits),
            }
        }
        ast::Expr::MatchExpr(selection) => {
            for arm in selection.match_arm_list()?.arms() {
                push_values(arm.expr()?, exits)?;
            }
            Some(())
        }
        // [`push_returns`] reads its value.
        ast::Expr::ReturnExpr(_) => Some(()),
        ast::Expr::MacroExpr(call) => {
            let name = call.macro_call()?.path()?.syntax().text().to_string();
            DIVERGING_MACROS.contains(&name.as_str()).then_some(())
        }
        ast::Expr::PathExpr(_) => {
            exits.push(value);
            Some(())
        }
        _ => None,
    }
}

/// The values of every `return` of the function `node` is part of. `None`
/// for a `?` or a macro that may hold a `return` of its own.
fn push_returns(node: &SyntaxNode, exits: &mut Vec<ast::Expr>) -> Option<()> {
    for child in node.children() {
        if ast::Item::can_cast(child.kind()) && ast::MacroCall::cast(child.clone()).is_none()
            || ast::ClosureExpr::can_cast(child.kind())
        {
            continue;
        }
        if let Some(block) = ast::BlockExpr::cast(child.clone())
            && block.async_token().is_some()
        {
            continue;
        }
        if ast::TryExpr::can_cast(child.kind()) {
            return None;
        }
        if let Some(call) = ast::MacroCall::cast(child.clone()) {
            let name = call.path()?.syntax().text().to_string();
            let inside = call.token_tree()?.syntax().text().to_string();
            if !(PLAIN_MACROS.contains(&name.as_str()) || DIVERGING_MACROS.contains(&name.as_str()))
                || inside.contains("return")
                || inside.contains('?')
            {
                return None;
            }
            continue;
        }
        if let Some(returned) = ast::ReturnExpr::cast(child.clone()) {
            push_values(returned.expr()?, exits)?;
        }
        push_returns(&child, exits)?;
    }
    Some(())
}

#[cfg(test)]
mod tests;
