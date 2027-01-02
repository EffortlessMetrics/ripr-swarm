//! The argument-independent half of [`super::seam_branch_reached_by_call`]
//! (#11738).
//!
//! Which `if` branch holds a seam's text on its line, the enclosing branches
//! on the path to it, and whether the owner rebinds a parameter depend only
//! on the owner's text, so they are read once per owner text in a run scope.
//! Before, each (seam, oracle) pair parsed the owner and walked every `if` of
//! it, so one owner with many changed branches paid its length squared.

use super::{
    Value, fold_condition, fold_condition_with_bools, normalized_expression,
    parameter_is_rebound_or_mutated,
};
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis::syntax::run_memo::{self, Product};
use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// The owner's branch structure, or `None` when the owner cannot be read
/// (no clean parse, no function or body, a parameter that is not a plain
/// name, an `if` without a then block). Each of those made the per-pair
/// answer `None` whatever the call. A rebound or mutated parameter is
/// recorded per `if` instead, because a `let` in a block that closes before
/// that `if`'s path shadows nothing its fold reads (#14569).
pub(super) fn owner_branch_index(body: &str) -> Rc<Option<BranchIndex>> {
    run_memo::memoize(Product::OwnerBranchIndex, 0, body, || {
        Rc::new(BranchIndex::read(body))
    })
}

pub(super) struct BranchIndex {
    names: Vec<String>,
    /// Whether the body may run a branch with another value than the test
    /// passed: it calls the owner again, or a method on a `mut` parameter.
    /// Only the readings #20682 added ask this. A bare call with integer
    /// arguments, and the changed-line reading, withhold credit without it.
    argument_may_change: bool,
    /// Texts some `if` holds in both its then block and its `else` block.
    both_arms: HashSet<String>,
    /// For a (text, body line), each `if` whose then or `else` block holds
    /// that text starting on that line, with whether the then block does.
    at_line: HashMap<(String, usize), Vec<(usize, bool)>>,
    ifs: Vec<IndexedIf>,
}

struct IndexedIf {
    condition: Option<String>,
    /// Whether the owner rebinds or mutates a parameter in scope for this
    /// `if`'s condition or any condition on its path.
    rebound: bool,
    /// Every `if` above this one, innermost first.
    enclosing: Vec<Enclosing>,
    /// #16524: the body lines the condition, the then block and the `else`
    /// branch (a block or an `else if`) span, first and last inclusive.
    condition_lines: Option<(usize, usize)>,
    then_lines: (usize, usize),
    else_lines: Option<(usize, usize)>,
}

struct Enclosing {
    in_then: bool,
    in_else: bool,
    condition: Option<String>,
}

/// Whether `block` calls a method on the local `name`, also as `(name)`.
fn calls_a_method_on(block: &ast::BlockExpr, name: &str) -> bool {
    block
        .syntax()
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
        .filter_map(|call| call.receiver())
        .any(|receiver| {
            let text = receiver.syntax().text().to_string();
            text.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')')) == name
        })
}

/// Whether the body of `function` runs `function` again (`cut(p + 100)`,
/// `self::cut(..)`, `self.cut(..)`, `.map(cut)`), also inside a macro. Only a
/// call or path use of the name counts: a record field, a field access or a
/// method on another receiver names something else. A local or parameter that
/// shares the name is told apart by the call.
pub(super) fn calls_itself(function: &ast::Fn, block: &ast::BlockExpr, name: &str) -> bool {
    let names_a_local = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|binding| binding.name().is_some_and(|bound| bound.text() == name));
    let tokens: Vec<_> = block
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let text = |at: Option<usize>| at.and_then(|at| tokens.get(at)).map(|token| token.text());
    tokens.iter().enumerate().any(|(at, token)| {
        if token.kind() != SyntaxKind::IDENT || token.text() != name {
            return false;
        }
        let next = text(at.checked_add(1));
        // A macro's tokens may hold `::` as two `:`.
        let turbofish =
            next == Some("::") || next == Some(":") && text(at.checked_add(2)) == Some(":");
        let called = next == Some("(") || turbofish;
        if text(at.checked_sub(1)) == Some(".") && text(at.checked_sub(2)) != Some(".") {
            return called && text(at.checked_sub(2)) == Some("self");
        }
        let in_macro = token
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::TOKEN_TREE);
        let named = if in_macro {
            next != Some(":") || turbofish
        } else {
            // The last segment of a path expression, not a field label.
            token
                .parent_ancestors()
                .find_map(ast::Path::cast)
                .is_some_and(|path| {
                    path.segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|last| last.syntax().text_range() == token.text_range())
                        && path
                            .syntax()
                            .parent()
                            .is_some_and(|parent| parent.kind() == SyntaxKind::PATH_EXPR)
                })
        };
        let qualified = matches!(text(at.checked_sub(1)), Some("::" | ":"));
        named && (!names_a_local || called || qualified)
    })
}

impl BranchIndex {
    fn read(body: &str) -> Option<Self> {
        #[cfg(test)]
        BRANCH_INDEX_READS.with(|reads| reads.set(reads.get() + 1));
        let parse = parse_clean_source_file(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let block = function.body()?;
        // The test's argument is not the one a recursive call folds.
        let mut argument_may_change = calls_itself(&function, &block, function.name()?.text());
        let mut names = Vec::new();
        for param in function.param_list()?.params() {
            let ast::Pat::IdentPat(ident) = param.pat()? else {
                return None;
            };
            let name = ident.name()?.text().to_string();
            // `flag.flip()` may take a `mut` parameter by `&mut self` and leave
            // it another value than the test passed.
            argument_may_change |= ident.mut_token().is_some() && calls_a_method_on(&block, &name);
            names.push(name);
        }
        // The scoped check only relaxes the unscoped one, so an owner that
        // rebinds nothing anywhere skips the per-`if` walk.
        let any_rebound = parameter_is_rebound_or_mutated(&block, &names, None);
        let newlines: Vec<usize> = body
            .bytes()
            .enumerate()
            .filter_map(|(at, byte)| (byte == b'\n').then_some(at))
            .collect();
        let line_of = |node: &ra_ap_syntax::SyntaxNode| {
            let offset = usize::from(node.text_range().start());
            newlines.partition_point(|newline| *newline < offset) + 1
        };
        let lines_of = |node: &ra_ap_syntax::SyntaxNode| {
            let end = usize::from(node.text_range().end()).saturating_sub(1);
            (
                line_of(node),
                newlines.partition_point(|newline| *newline < end) + 1,
            )
        };
        let mut both_arms = HashSet::new();
        let mut at_line: HashMap<(String, usize), Vec<(usize, bool)>> = HashMap::new();
        let mut ifs = Vec::new();
        for if_expr in block.syntax().descendants().filter_map(ast::IfExpr::cast) {
            let then_block = if_expr.then_branch()?;
            let else_block = match if_expr.else_branch() {
                Some(ast::ElseBranch::Block(else_block)) => Some(else_block),
                _ => None,
            };
            let then_entries = block_entries(&then_block, &line_of);
            let else_entries = else_block
                .as_ref()
                .map(|else_block| block_entries(else_block, &line_of))
                .unwrap_or_default();
            let then_texts: HashSet<&str> =
                then_entries.iter().map(|(text, _)| text.as_str()).collect();
            for (text, _) in &else_entries {
                if then_texts.contains(text.as_str()) {
                    both_arms.insert(text.clone());
                }
            }
            let then_keys: HashSet<&(String, usize)> = then_entries.iter().collect();
            let mut keys: Vec<&(String, usize)> = then_entries.iter().collect();
            keys.extend(else_entries.iter());
            let mut seen = HashSet::new();
            let position = ifs.len();
            for key in keys {
                if seen.insert(key) {
                    at_line
                        .entry(key.clone())
                        .or_default()
                        .push((position, then_keys.contains(key)));
                }
            }
            ifs.push(IndexedIf {
                condition: if_expr
                    .condition()
                    .map(|condition| condition.syntax().text().to_string()),
                rebound: any_rebound
                    && parameter_is_rebound_or_mutated(&block, &names, Some(&if_expr)),
                enclosing: enclosing_ifs(&if_expr),
                condition_lines: if_expr
                    .condition()
                    .map(|condition| lines_of(condition.syntax())),
                then_lines: lines_of(then_block.syntax()),
                else_lines: if_expr.else_branch().map(|branch| match branch {
                    ast::ElseBranch::Block(block) => lines_of(block.syntax()),
                    ast::ElseBranch::IfExpr(inner) => lines_of(inner.syntax()),
                }),
            });
        }
        Some(Self {
            names,
            argument_may_change,
            both_arms,
            at_line,
            ifs,
        })
    }

    /// Whether exactly one `if` arm holds the seam's text on its line, so
    /// [`Self::reached`] can answer for some call, and that call's arguments
    /// are the ones every branch reads.
    pub(super) fn holds(&self, seam_expression: &str, line: usize) -> bool {
        !self.argument_may_change && self.arm_at(seam_expression, line).is_some()
    }

    /// The per-call half: `values` bound to the parameters, `target` the
    /// seam's normalized text and `line` its body-relative line.
    pub(super) fn reached(
        &self,
        values: Vec<Value>,
        seam_expression: &str,
        line: usize,
    ) -> Option<bool> {
        if self.names.len() != values.len() {
            return None;
        }
        let mut ints = BTreeMap::new();
        let mut bools = BTreeMap::new();
        for (name, value) in self.names.iter().cloned().zip(values) {
            match value {
                Value::Int(value) => {
                    ints.insert(name, value);
                }
                Value::Bool(_) if self.argument_may_change => return None,
                Value::Bool(value) => {
                    bools.insert(name, value);
                }
            }
        }
        let fold = |condition: &str| fold_condition_with_bools(condition, &ints, Some(&bools));
        let (indexed, in_then) = self.arm_at(seam_expression, line)?;
        let condition = fold(indexed.condition.as_ref()?)?;
        let reached = if in_then { condition } else { !condition };
        if !reached {
            return Some(false);
        }
        for enclosing in &indexed.enclosing {
            if !enclosing.in_then && !enclosing.in_else {
                return None;
            }
            let condition = fold(enclosing.condition.as_ref()?)?;
            let reached = if enclosing.in_then {
                condition
            } else {
                !condition
            };
            if !reached {
                return Some(false);
            }
        }
        Some(true)
    }

    /// #16524: [`Self::reached`] for a body line instead of a seam's text.
    /// The line must sit in exactly one arm of every `if` whose arms hold
    /// it, after that `if`'s condition and on no line its other arm
    /// shares; the innermost such `if` carries the path.
    pub(super) fn line_reached(&self, values: Vec<i128>, line: usize) -> Option<bool> {
        if self.names.len() != values.len() {
            return None;
        }
        let holds = |(first, last): (usize, usize)| (first..=last).contains(&line);
        let mut innermost: Option<(&IndexedIf, bool)> = None;
        for indexed in &self.ifs {
            let in_then = holds(indexed.then_lines);
            let in_else = indexed.else_lines.is_some_and(holds);
            if !in_then && !in_else {
                continue;
            }
            if in_then == in_else
                || indexed.condition_lines.is_none_or(|(_, last)| line <= last)
                || indexed.rebound
            {
                return None;
            }
            if innermost
                .is_none_or(|(current, _)| indexed.enclosing.len() > current.enclosing.len())
            {
                innermost = Some((indexed, in_then));
            }
        }
        let (indexed, in_then) = innermost?;
        let environment: BTreeMap<String, i128> = self.names.iter().cloned().zip(values).collect();
        let condition = fold_condition(indexed.condition.as_ref()?, &environment)?;
        if condition != in_then {
            return Some(false);
        }
        for enclosing in &indexed.enclosing {
            if !enclosing.in_then && !enclosing.in_else {
                return None;
            }
            let condition = fold_condition(enclosing.condition.as_ref()?, &environment)?;
            if condition != enclosing.in_then {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The edited side of a single outer guard with this exact condition.
    pub(super) fn outer_arm(&self, expression: &str, line: usize, condition: &str) -> Option<bool> {
        let (guard, in_then) = self.arm_at(expression, line)?;
        (guard.enclosing.is_empty() && guard.condition.as_deref() == Some(condition))
            .then_some(in_then)
    }

    fn arm_at(&self, seam_expression: &str, line: usize) -> Option<(&IndexedIf, bool)> {
        let target = normalized_expression(seam_expression);
        if self.both_arms.contains(&target) {
            return None;
        }
        let matches = self
            .at_line
            .get(&(target, line))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let [(position, in_then)] = matches else {
            return None;
        };
        let indexed = self.ifs.get(*position)?;
        if indexed.rebound {
            return None;
        }
        Some((indexed, *in_then))
    }
}

/// The normalized text and start line of `block`'s tail expression and of
/// each of its statements.
fn block_entries(
    block: &ast::BlockExpr,
    line_of: &impl Fn(&ra_ap_syntax::SyntaxNode) -> usize,
) -> Vec<(String, usize)> {
    let mut entries = Vec::new();
    if let Some(tail) = block.tail_expr() {
        entries.push((
            normalized_expression(&tail.syntax().text().to_string()),
            line_of(tail.syntax()),
        ));
    }
    for statement in block.statements() {
        entries.push((
            normalized_expression(&statement.syntax().text().to_string()),
            line_of(statement.syntax()),
        ));
    }
    entries
}

fn enclosing_ifs(if_expr: &ast::IfExpr) -> Vec<Enclosing> {
    let range = if_expr.syntax().text_range();
    let mut enclosing = Vec::new();
    let mut current = if_expr.syntax().parent();
    while let Some(node) = current {
        if let Some(ancestor) = ast::IfExpr::cast(node.clone()) {
            let in_then = ancestor
                .then_branch()
                .is_some_and(|block| block.syntax().text_range().contains_range(range));
            let in_else = match ancestor.else_branch() {
                Some(ast::ElseBranch::Block(block)) => {
                    block.syntax().text_range().contains_range(range)
                }
                Some(ast::ElseBranch::IfExpr(inner)) => {
                    inner.syntax().text_range().contains_range(range)
                }
                None => false,
            };
            enclosing.push(Enclosing {
                in_then,
                in_else,
                condition: ancestor
                    .condition()
                    .map(|condition| condition.syntax().text().to_string()),
            });
        }
        current = node.parent();
    }
    enclosing
}

#[cfg(test)]
thread_local! {
    /// How many owner texts this thread has indexed.
    pub(super) static BRANCH_INDEX_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
