//! An added owner whose whole body reads a field (#21971): `self.size`,
//! `&self.name`, `self.0`, `self.0 * 2`.
//!
//! Nothing sits between such an expression and the owner's return, so it is
//! the value the owner returns. The word pairing of `propagation_witness`
//! cannot say so (`self` and `0` are not words to it), and the flow producer
//! does not take a bare field read for a returned value. Only the edge to the
//! return is settled here; whether a test tells the change apart stays with
//! the readers of its assertion.

use super::owner_pin::whole_word_offsets;
use super::propagation_witness::normalize_semantic_text;
use super::reveal::matching_parenthesis;
use super::{ChangedLineCounts, is_trait_impl_method};
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary, TestSummary};
use crate::analysis::language::mask_rust_comments_and_strings;
use crate::analysis::rust_index::RustIndex;
use crate::domain::{FlowSinkFact, FlowSinkKind, Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{self, BinaryOp, UnaryOp},
};

/// The owner's tail when its whole body is one field read, or operators over
/// field reads, names and literals.
pub(in crate::analysis) struct FieldReadTail {
    /// Source line of the tail's first token.
    pub(in crate::analysis) line: usize,
    /// The tail as written.
    pub(in crate::analysis) text: String,
}

/// Reads `owner`'s body, and fails closed on a statement, a call, a macro, a
/// block, a cast, an index, `?`, `&&`/`||` (a run may skip an operand), a
/// comparison (one pinned `bool` cannot place its boundary) or an assignment,
/// on an `async` owner, and on an owner that declares no return
/// type.
fn field_read_tail(owner: &FunctionSummary) -> Option<FieldReadTail> {
    if !owner.body.contains('.') {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(&owner.body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    if function.async_token().is_some() || function.ret_type().is_none() {
        return None;
    }
    let list = function.body()?.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    let tail = list.tail_expr()?;
    if !reads_a_field(&tail)? {
        return None;
    }
    let range = tail.syntax().text_range();
    let before = owner.body.get(..usize::from(range.start()))?;
    Some(FieldReadTail {
        line: owner.start_line + before.matches('\n').count(),
        text: tail.syntax().text().to_string(),
    })
}

/// The field-read tail of an owner the diff adds, when `probe` is that whole
/// tail.
///
/// Only an added owner: a changed getter has an old value, and a test whose
/// receiver holds the same value in both fields passes on both versions
/// (`self.cap` to `self.size` at `V { size: 5, cap: 5 }`). That question needs
/// a reading of the receiver, which this module does not do. A new owner has
/// no old value to agree with, unless its name answered the call before, so
/// it is refused when the diff removes a function of that name in any file or
/// when an indexed trait declares or implements one, and when the owner's
/// type implements `Deref`, or the diff removes such an implementation,
/// because the target may have the method. RIPR-SPEC-0197 records the names
/// this does not see.
///
/// A related test must also take the call's whole result: `v.label().len()`
/// pins one property of the field, which another field may share.
pub(in crate::analysis) fn added_field_read_tail(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    counts: Option<&ChangedLineCounts>,
    index: &RustIndex,
    tests: &[&TestSummary],
) -> Option<FieldReadTail> {
    if probe.family != ProbeFamily::ReturnValue || probe.owner.as_ref() != Some(&owner.id) {
        return None;
    }
    let tail = field_read_tail(owner).filter(|tail| {
        tail.line == probe.location.line
            && normalize_semantic_text(&tail.text) == normalize_semantic_text(&probe.expression)
    })?;
    let added = (owner.start_line..=owner.end_line).all(|at| {
        changed
            .added_lines
            .iter()
            .any(|line| line.new_side_line == at)
    });
    let counts = counts?;
    (added
        && !counts.may_remove_function(&owner.name)
        && !counts.may_remove_function("deref")
        && !index.functions().iter().any(|function| {
            (function.name == owner.name && belongs_to_a_trait(function))
                || (function.name == "deref" && may_share_the_type(function, owner))
        })
        && tests
            .iter()
            .any(|test| takes_the_whole_result(&test.body, &owner.name)))
    .then_some(tail)
}

/// Whether `function` is, or may be, a trait's method: a definition in an
/// `impl Trait for Type`, or one whose place the parser does not establish,
/// which a trait's default body is.
fn belongs_to_a_trait(function: &FunctionSummary) -> bool {
    is_trait_impl_method(function) || function.impl_context == FunctionImplContext::Unknown
}

/// Whether `function` is, or may be, a method of the type `owner` belongs to.
fn may_share_the_type(function: &FunctionSummary, owner: &FunctionSummary) -> bool {
    match &owner.impl_context {
        FunctionImplContext::Impl { self_type } => {
            function.impl_context.may_be_target_of_type_path(self_type)
        }
        FunctionImplContext::Free => false,
        FunctionImplContext::Unknown => true,
    }
}

/// Whether some call `name(..)` in a test's text is not followed by a method
/// call, a field or an index on its result.
fn takes_the_whole_result(test: &str, name: &str) -> bool {
    let masked = mask_rust_comments_and_strings(test);
    whole_word_offsets(&masked, name).into_iter().any(|at| {
        let open = at + name.len();
        masked[open..].starts_with('(')
            && !masked[..at].trim_end().ends_with("fn")
            && matching_parenthesis(&masked, open)
                .is_some_and(|close| !masked[close + 1..].trim_start().starts_with(['.', '[']))
    })
}

impl FieldReadTail {
    /// The return sink of the tail.
    pub(in crate::analysis) fn return_sink(&self, owner: &FunctionSummary) -> FlowSinkFact {
        FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: self.text.clone(),
            line: self.line,
            owner: Some(owner.id.clone()),
        }
    }
}

/// Whether `expr` reads a field somewhere, or `None` when it holds anything
/// but field reads, plain names, literals and value operators.
fn reads_a_field(expr: &ast::Expr) -> Option<bool> {
    match expr {
        ast::Expr::Literal(_) => Some(false),
        ast::Expr::PathExpr(path) => {
            let path = path.path()?;
            // `self`, a parameter or a constant: one plain name.
            (path.qualifier().is_none()
                && path.syntax().children().count() == 1
                && path.segment()?.syntax().children().count() <= 1)
                .then_some(false)
        }
        ast::Expr::FieldExpr(field) => reads_a_field(&field.expr()?).map(|_| true),
        ast::Expr::ParenExpr(paren) => reads_a_field(&paren.expr()?),
        ast::Expr::RefExpr(reference) => reads_a_field(&reference.expr()?),
        ast::Expr::PrefixExpr(prefix) => match prefix.op_kind()? {
            UnaryOp::Deref | UnaryOp::Not | UnaryOp::Neg => reads_a_field(&prefix.expr()?),
        },
        ast::Expr::BinExpr(binary) => match binary.op_kind()? {
            BinaryOp::ArithOp(_) => {
                let left = reads_a_field(&binary.lhs()?)?;
                let right = reads_a_field(&binary.rhs()?)?;
                Some(left || right)
            }
            BinaryOp::CmpOp(_) | BinaryOp::LogicOp(_) | BinaryOp::Assignment { .. } => None,
        },
        _ => None,
    }
}
