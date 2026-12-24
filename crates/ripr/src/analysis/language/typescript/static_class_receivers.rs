//! Stability of a named class receiver in its declaring or importing file.

use super::*;
use oxc_ast::ast::{
    Argument, BinaryExpression, CallExpression, IdentifierReference, NewExpression,
    StaticMemberExpression, TSType, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::{BTreeMap, BTreeSet};

/// A computed access, write, escape, or dynamic evaluation can replace the
/// called method. Count each runtime reference at its AST position, accepting
/// only construction, a class identity check, and reads/calls of fixed members.
pub(super) fn stable_classes<'n>(
    statements: &[Statement<'_>],
    roots: impl IntoIterator<Item = &'n str>,
) -> BTreeSet<&'n str> {
    let mut reader = ReceiverUses {
        uses: roots.into_iter().map(|root| (root, (0, 0))).collect(),
        dynamic: false,
    };
    if !reader.uses.is_empty() {
        for stmt in statements {
            reader.visit_statement(stmt);
        }
    }
    reader
        .uses
        .into_iter()
        .filter_map(|(name, (refs, safe))| (!reader.dynamic && refs == safe).then_some(name))
        .collect()
}

struct ReceiverUses<'n> {
    uses: BTreeMap<&'n str, (usize, usize)>,
    dynamic: bool,
}

impl ReceiverUses<'_> {
    fn accept(&mut self, id: &IdentifierReference<'_>) {
        if let Some((_, safe)) = self.uses.get_mut(id.name.as_str()) {
            *safe += 1;
        }
    }

    fn accept_member(&mut self, member: &StaticMemberExpression<'_>) {
        if let Expression::Identifier(id) = member.object.get_inner_expression()
            && !matches!(
                member.property.name.as_str(),
                "prototype"
                    | "constructor"
                    | "valueOf"
                    | "__proto__"
                    | "__defineGetter__"
                    | "__defineSetter__"
            )
        {
            self.accept(id);
        }
    }
}

impl<'a> Visit<'a> for ReceiverUses<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.dynamic |= matches!(id.name.as_str(), "eval" | "Function");
        if let Some((refs, _)) = self.uses.get_mut(id.name.as_str()) {
            *refs += 1;
        }
    }
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() {
            self.accept_member(member);
            if member.property.name == "toBeInstanceOf"
                && let Expression::CallExpression(expect) = member.object.get_inner_expression()
                && matches!(expect.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "expect")
                && let [Argument::Identifier(id)] = call.arguments.as_slice()
            {
                self.accept(id);
            }
        }
        for arg in &call.arguments {
            if let Argument::StaticMemberExpression(member) = arg {
                self.accept_member(member);
            }
        }
        walk::walk_call_expression(self, call);
    }
    fn visit_new_expression(&mut self, expr: &NewExpression<'a>) {
        if let Expression::Identifier(id) = expr.callee.get_inner_expression() {
            self.accept(id);
        }
        walk::walk_new_expression(self, expr);
    }
    fn visit_binary_expression(&mut self, expr: &BinaryExpression<'a>) {
        if expr.operator == oxc_syntax::operator::BinaryOperator::Instanceof
            && let Expression::Identifier(id) = expr.right.get_inner_expression()
        {
            self.accept(id);
        }
        walk::walk_binary_expression(self, expr);
    }
    fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
        if let Some(Expression::StaticMemberExpression(member)) = &decl.init {
            self.accept_member(member);
        }
        walk::walk_variable_declarator(self, decl);
    }
}
