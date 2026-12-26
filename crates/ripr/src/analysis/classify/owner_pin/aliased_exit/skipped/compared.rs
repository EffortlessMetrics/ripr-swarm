//! The call of an owner that a test's assertion compares with an error
//! variant, and the literal values its arguments take there. Results, expected
//! values and arguments are followed through the test's own `let`s, a `const`
//! of its file and a `for` over an array of literals.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ra_ap_syntax::ast::{self, HasLoopBody, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

use super::super::super::{matching_close, whole_word_offsets};
use super::super::constant_value;
use super::{Input, evaluate};
use crate::analysis::classify::owner_value_sink::parse_expression;
use crate::analysis::classify::reveal::split_top_level_arguments;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;

/// How many bindings a name is followed through.
const MAX_HOPS: usize = 4;

pub(super) struct TestReader {
    root: SyntaxNode,
    source: Option<Arc<str>>,
}

impl TestReader {
    pub(super) fn read(test: &TestSummary, index: &RustIndex) -> Option<Self> {
        Some(Self {
            root: parse_clean_source_file_memoized(&test.body)?
                .tree()
                .syntax()
                .clone(),
            source: index
                .files()
                .get(&test.file)
                .map(|facts| Arc::clone(&facts.source)),
        })
    }

    /// The argument values of the one call of `owner` that `assertion` compares
    /// with `qualifier::variant`: one list for each element of a loop around
    /// it, with `None` for a value that is not read. Empty when the assertion
    /// has another shape or names another variant.
    pub(super) fn argument_values(
        &self,
        owner: &str,
        qualifier: &str,
        variant: &str,
        assertion: &str,
    ) -> Vec<Vec<Option<Input>>> {
        let Some((left, right)) = compared_sides(assertion) else {
            return Vec::new();
        };
        let (left_calls, right_calls) = (self.calls(owner, &left), self.calls(owner, &right));
        let (call, expected) = match (left_calls.as_slice(), right_calls.as_slice()) {
            ([call], []) => (call, right),
            ([], [call]) => (call, left),
            _ => return Vec::new(),
        };
        if !self.names_variant(&expected, qualifier, variant, MAX_HOPS) {
            return Vec::new();
        }
        let Some(arguments) = split_top_level_arguments(call) else {
            return Vec::new();
        };
        let arguments: Vec<Option<ast::Expr>> = arguments
            .into_iter()
            .map(|argument| parse_expression(argument.trim()))
            .collect();
        let names = arguments.iter().flatten().flat_map(names_in).collect();
        self.environments(&names, MAX_HOPS)
            .iter()
            .map(|environment| {
                arguments
                    .iter()
                    .map(|argument| evaluate(argument.as_ref()?, environment))
                    .collect()
            })
            .collect()
    }

    /// The argument lists of the calls of `owner` in `text` and in what the
    /// names of `text` are bound to.
    fn calls(&self, owner: &str, text: &str) -> Vec<String> {
        let mut calls = Vec::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![text.to_string()];
        while let Some(text) = pending.pop() {
            let masked = mask_comments_and_strings(&text);
            for at in whole_word_offsets(&masked, owner) {
                let open = at + owner.len();
                if let Some(close) = matching_close(&masked, open, b'(', b')') {
                    calls.push(text[open + 1..close].to_string());
                }
            }
            for word in words(&masked) {
                if seen.insert(word.to_string())
                    && let Some(value) = self.result_source(word)
                {
                    pending.push(value.text().to_string());
                }
            }
        }
        calls
    }

    /// Whether `text`, or what one of its names is bound to, names the variant
    /// as a whole path segment of its enum: `E::Minus`, never `E::MinusTwo` or
    /// a message that spells it.
    fn names_variant(&self, text: &str, qualifier: &str, variant: &str, hops: usize) -> bool {
        let masked = mask_comments_and_strings(text);
        // `Err(E::Minus) | Err(E::Short)` and `Err(e) if e != E::Minus` also
        // accept another error.
        if masked.contains('|') || masked.contains("!=") {
            return false;
        }
        let named = whole_word_offsets(&masked, variant).into_iter().any(|at| {
            match masked[..at].trim_end().strip_suffix("::") {
                Some(path) => {
                    let path = path.trim_end();
                    whole_word_offsets(path, qualifier)
                        .last()
                        .is_some_and(|start| start + qualifier.len() == path.len())
                }
                None => true,
            }
        });
        named
            || hops > 0
                && words(&masked).any(|word| {
                    self.result_source(word).is_some_and(|value| {
                        self.names_variant(&value.text().to_string(), qualifier, variant, hops - 1)
                    })
                })
    }

    /// The one pattern of the test that binds `name`.
    fn binding(&self, name: &str) -> Option<ast::IdentPat> {
        let mut patterns = self
            .root
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
        match (patterns.next(), patterns.next()) {
            (Some(pattern), None) if pattern.mut_token().is_none() => Some(pattern),
            _ => None,
        }
    }

    /// What `name` is taken from: a `let`, with or without `else`, an `if let`
    /// or a `match`.
    fn result_source(&self, name: &str) -> Option<SyntaxNode> {
        self.binding(name)?.syntax().ancestors().find_map(|node| {
            if let Some(binding) = ast::LetStmt::cast(node.clone()) {
                return Some(binding.initializer()?.syntax().clone());
            }
            if let Some(binding) = ast::LetExpr::cast(node.clone()) {
                return Some(binding.expr()?.syntax().clone());
            }
            let arm = ast::MatchArm::cast(node)?;
            let choice = arm.syntax().ancestors().find_map(ast::MatchExpr::cast)?;
            Some(choice.expr()?.syntax().clone())
        })
    }

    /// Each set of values that `names` take together. A name whose value is not
    /// read is left out, and so is a second one that takes several values,
    /// since the two may depend on each other.
    fn environments(&self, names: &BTreeSet<String>, hops: usize) -> Vec<BTreeMap<String, Input>> {
        let mut single = BTreeMap::new();
        let mut several = Vec::new();
        for name in names {
            let mut values = self.values(name, hops);
            if values.len() > 1 {
                several.push((name.clone(), values));
            } else if let Some(value) = values.pop() {
                single.insert(name.clone(), value);
            }
        }
        match (several.pop(), several.pop()) {
            (Some((name, values)), None) => values
                .into_iter()
                .map(|value| {
                    let mut environment = single.clone();
                    environment.insert(name.clone(), value);
                    environment
                })
                .collect(),
            _ => vec![single],
        }
    }

    /// The values `name` takes: one for a `let` or a `const`, one for each
    /// element of the array a `for` runs over.
    fn values(&self, name: &str, hops: usize) -> Vec<Input> {
        let Some(hops) = hops.checked_sub(1) else {
            return Vec::new();
        };
        let Some(pattern) = self.binding(name) else {
            let is_bound = self
                .root
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
            return match self
                .source
                .as_deref()
                .and_then(|source| constant_value(source, name))
            {
                Some(value) if !is_bound => self.values_of(&value, hops),
                _ => Vec::new(),
            };
        };
        let Some(holder) = pattern.syntax().parent() else {
            return Vec::new();
        };
        if let Some(value) = ast::LetStmt::cast(holder.clone()).and_then(|held| held.initializer())
        {
            return self.values_of(&value, hops);
        }
        ast::ForExpr::cast(holder)
            .filter(runs_every_element)
            .and_then(|each| elements(each.iterable()?))
            .unwrap_or_default()
            .iter()
            .flat_map(|element| self.values_of(element, hops))
            .collect()
    }

    fn values_of(&self, expression: &ast::Expr, hops: usize) -> Vec<Input> {
        self.environments(&names_in(expression), hops)
            .iter()
            .filter_map(|environment| evaluate(expression, environment))
            .collect()
    }
}

/// The two texts an assertion compares: the operands of an `assert_eq!`, of
/// `==` in an `assert!`, or a value and its pattern. A message is neither.
fn compared_sides(assertion: &str) -> Option<(String, String)> {
    let masked = mask_comments_and_strings(assertion);
    let bang = masked.find('!')?;
    let name = masked[..bang].trim().rsplit("::").next()?.trim();
    let open = bang + 1 + masked[bang + 1..].find(['(', '[', '{'])?;
    let closing = match masked.as_bytes()[open] {
        b'(' => b')',
        b'[' => b']',
        _ => b'}',
    };
    let close = matching_close(&masked, open, masked.as_bytes()[open], closing)?;
    let arguments = split_top_level_arguments(&assertion[open + 1..close])?;
    let first = arguments.first()?.trim();
    match name {
        "assert_eq" | "debug_assert_eq" | "assert_matches" | "debug_assert_matches" | "matches" => {
            Some((first.to_string(), arguments.get(1)?.trim().to_string()))
        }
        "assert" | "debug_assert" if first.starts_with("matches!") => compared_sides(first),
        "assert" | "debug_assert" => {
            let ast::Expr::BinExpr(binary) = parse_expression(first)? else {
                return None;
            };
            matches!(
                binary.op_kind()?,
                ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated: false })
            )
            .then_some((
                binary.lhs()?.syntax().text().to_string(),
                binary.rhs()?.syntax().text().to_string(),
            ))
        }
        _ => None,
    }
}

/// Whether nothing in the loop's body leaves an element out.
fn runs_every_element(each: &ast::ForExpr) -> bool {
    each.loop_body().is_some_and(|body| {
        !body.syntax().descendants().any(|node| {
            ast::IfExpr::can_cast(node.kind())
                || ast::MatchExpr::can_cast(node.kind())
                || ast::ContinueExpr::can_cast(node.kind())
                || ast::BreakExpr::can_cast(node.kind())
                || ast::ReturnExpr::can_cast(node.kind())
        })
    })
}

/// The elements of an array written in place: `["a", "b"]`, `&[..]` or
/// `[..].iter()`.
fn elements(iterable: ast::Expr) -> Option<Vec<ast::Expr>> {
    match iterable {
        ast::Expr::RefExpr(inner) => elements(inner.expr()?),
        ast::Expr::MethodCallExpr(call)
            if matches!(call.name_ref()?.text(), "iter" | "into_iter") =>
        {
            elements(call.receiver()?)
        }
        ast::Expr::ArrayExpr(array) => match array.kind() {
            ast::ArrayExprKind::ElementList(list) => Some(list.collect()),
            ast::ArrayExprKind::Repeat { .. } => None,
        },
        _ => None,
    }
}

/// The plain names `expression` reads.
fn names_in(expression: &ast::Expr) -> BTreeSet<String> {
    expression
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .map(|path| path.syntax().text().to_string())
        .filter(|path| !path.contains("::"))
        .collect()
}

fn words(masked: &str) -> impl Iterator<Item = &str> {
    masked
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| word.starts_with(|ch: char| ch.is_alphabetic() || ch == '_'))
}
