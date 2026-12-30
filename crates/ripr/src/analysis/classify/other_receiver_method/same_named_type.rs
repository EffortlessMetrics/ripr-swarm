//! An assertion on a type of another file that has the owner's type name.
//!
//! `door.rs` and `lamp.rs` each declare `enum State` with a method `step`.
//! `door::State::step` changed. The test in `lamp.rs` asserts
//! `State::Busy(1).step() == State::Busy(2)`: it runs `lamp::State::step` and
//! passes whichever way the changed method goes, although both the type name
//! and the method name match.
//!
//! The answer is `true` only when all of these are read:
//!
//! - the owner's type and the other type are each declared beside their own
//!   `impl`, in two files, and the name in the test means the other one;
//! - every mention of the owner's name in the assertion is a method call on a
//!   value written there from that type: a variant, a record, a constructor
//!   that returns the type, or a chain of its methods that return it;
//! - none of those methods may run the owner, no trait gives the name to a
//!   type, and every local in the assertion is bound once, by a plain `let`
//!   whose initializer is read the same way.

use super::super::call_identity::{test_names_type_beside, type_declared_beside};
use super::super::helper_transfer::impl_self_type;
use super::super::transitive_reach::indexed_declaration;
use super::{SoleLets, assertion_is_written_in_test, method_may_run_owner};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasName},
};

/// How many locals one operand is followed through.
const MAX_LOCALS: usize = 4;

struct OtherType<'a> {
    index: &'a RustIndex,
    name: &'a str,
    /// The type's own method of the owner's name.
    method: &'a FunctionSummary,
    declared: ast::Adt,
    owner_name: &'a str,
    reaches_owner: &'a dyn Fn(&str) -> bool,
    /// The test's plain locals, when the assertion is written in the test.
    lets: Option<SoleLets>,
}

pub(super) fn assertion_reads_it(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    type_name: &str,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    if !owner.item.has_self_param || !test.body.contains(type_name) {
        return false;
    }
    let functions = index.functions();
    let named: Vec<&FunctionSummary> = index
        .call_identity_memos
        .function_positions_named(index, &owner.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|function| function.id != owner.id)
        .collect();
    let mut others = named.iter().filter(|function| {
        function.file != owner.file
            && function.item.has_self_param
            && matches!(function.item.container, FunctionContainer::Inherent { .. })
            && impl_self_type(function).as_deref() == Some(type_name)
            && !method_may_run_owner(function, &owner.name, reaches_owner)
            && test_names_type_beside(index, test, function, type_name)
    });
    let (Some(method), None) = (others.next(), others.next()) else {
        return false;
    };
    // A trait method taken by value is found before an inherent `&self` one.
    if named.iter().any(|function| {
        !matches!(
            function.item.container,
            FunctionContainer::Inherent { .. } | FunctionContainer::Free
        )
    }) || type_declared_beside(index, owner, type_name).is_none()
    {
        return false;
    }
    let Some(declared) = type_declared_beside(index, method, type_name) else {
        return false;
    };
    let other = OtherType {
        index,
        name: type_name,
        method,
        declared,
        owner_name: &owner.name,
        reaches_owner,
        lets: assertion_is_written_in_test(test, assertion).then(|| SoleLets::of_test(test)),
    };
    other.is_read_by(&assertion.text)
}

impl OtherType<'_> {
    fn is_read_by(&self, assertion_text: &str) -> bool {
        // The operands of `assert_eq!(a, b)`, read as those of a call.
        let Some((head, operands)) = assertion_text.trim().trim_end_matches(';').split_once('!')
        else {
            return false;
        };
        // `let s = ..; assert_eq!(..)` on one line is read as one text.
        let head = head.rsplit(';').next().unwrap_or(head).trim();
        if !super::STANDARD_ASSERTIONS.contains(&head) {
            return false;
        }
        let Some(call) =
            crate::analysis::syntax::parse_clean_expression(&format!("operands{operands}"))
        else {
            return false;
        };
        self.owner_calls_in(&call, 0).is_some_and(|calls| calls > 0)
    }

    /// How many calls of the owner's name `operand` and the locals it reads
    /// hold, when each is a call on a value of the other type and nothing
    /// else there may hold the owner's result.
    fn owner_calls_in(&self, operand: &ast::Expr, depth: usize) -> Option<usize> {
        let mut calls = 0usize;
        for token in operand
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT)
        {
            let word = token.text().trim_start_matches("r#");
            if word == self.owner_name {
                let receiver = token
                    .parent()
                    .and_then(|name| name.parent())
                    .and_then(ast::MethodCallExpr::cast)
                    .and_then(|method| method.receiver())?;
                if !self.is_a_value(&receiver, depth) {
                    return None;
                }
                calls += 1;
            } else if (self.reaches_owner)(word) {
                return None;
            }
        }
        for local in operand
            .syntax()
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .map(|expression| expression.syntax().text().to_string())
            .filter(|text| {
                text != "operands"
                    && !text.contains("::")
                    && text.starts_with(|first: char| first.is_lowercase() || first == '_')
            })
        {
            calls += self.owner_calls_in(&self.initializer(&local, depth)?, depth + 1)?;
        }
        Some(calls)
    }

    /// What the one plain `let` of `local` binds it to.
    fn initializer(&self, local: &str, depth: usize) -> Option<ast::Expr> {
        if depth >= MAX_LOCALS {
            return None;
        }
        let (_, initializer) = self.lets.as_ref()?.get(local)?;
        crate::analysis::syntax::parse_clean_expression(initializer)
    }

    /// Whether `expression` is a value of the other type.
    fn is_a_value(&self, expression: &ast::Expr, depth: usize) -> bool {
        match expression {
            ast::Expr::ParenExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_a_value(&inner, depth)),
            ast::Expr::RefExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_a_value(&inner, depth)),
            ast::Expr::PathExpr(path) => match path.path().and_then(|path| self.member(&path)) {
                Some(member) => self.is_variant(&member),
                None => self
                    .initializer(&path.syntax().text().to_string(), depth)
                    .is_some_and(|value| self.is_a_value(&value, depth + 1)),
            },
            ast::Expr::RecordExpr(record) => record.path().is_some_and(|path| {
                path.syntax().text() == self.name
                    || self
                        .member(&path)
                        .is_some_and(|member| self.is_variant(&member))
            }),
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return false;
                };
                callee
                    .path()
                    .and_then(|path| self.member(&path))
                    .is_some_and(|member| self.is_variant(&member) || self.returns_it(&member))
            }
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref()
                    .is_some_and(|name| name.text() == "clone" || self.returns_it(&name.text()))
                    && call
                        .receiver()
                        .is_some_and(|receiver| self.is_a_value(&receiver, depth))
            }
            _ => false,
        }
    }

    /// `Busy` of `State::Busy`.
    fn member(&self, path: &ast::Path) -> Option<String> {
        let text = path.syntax().text().to_string();
        let member = text.strip_prefix(self.name)?.strip_prefix("::")?;
        super::super::helper_transfer::is_identifier(member).then(|| member.to_string())
    }

    fn is_variant(&self, member: &str) -> bool {
        matches!(&self.declared, ast::Adt::Enum(declared) if declared
            .variant_list()
            .is_some_and(|list| list
                .variants()
                .any(|variant| variant.name().is_some_and(|name| name.text() == member))))
    }

    /// Whether the type's own function `name` returns the type and cannot
    /// run the owner.
    fn returns_it(&self, name: &str) -> bool {
        let functions = self.index.functions();
        let mut found = self
            .index
            .call_identity_memos
            .function_positions_named(self.index, name)
            .iter()
            .filter_map(|&position| functions.get(position))
            .filter(|function| {
                function.file == self.method.file
                    && impl_self_type(function).as_deref() == Some(self.name)
            });
        let (Some(function), None) = (found.next(), found.next()) else {
            return false;
        };
        matches!(function.item.container, FunctionContainer::Inherent { .. })
            && !method_may_run_owner(function, self.owner_name, self.reaches_owner)
            && indexed_declaration(self.index, function)
                .and_then(|declaration| declaration.ret_type()?.ty())
                .is_some_and(|returned| {
                    let text = returned.syntax().text().to_string();
                    let text = text.trim_start_matches('&').trim_start();
                    let text = text.strip_prefix("mut ").unwrap_or(text).trim();
                    text == "Self" || text == self.name
                })
    }
}
