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
//! - every mention of the owner's name in the assertion is a call by path
//!   (`State::step(..)`) or a method call on a value written there from that
//!   type: a variant, a record, a constructor that returns the type, or a
//!   chain of its methods that return it;
//! - none of those methods may run the owner, nor any trait method of the
//!   name, and every local in the assertion is bound once, by a plain `let`
//!   whose initializer is read the same way. A `let mut` counts only when the
//!   whole test is read and none of its calls may run the owner.
//!
//! A changed function without `self` (`State::new`) is called by path only, and
//! is read the same way (#23244).
//!
//! [`test_runs_only_another_type`] and [`test_calls_only_the_owner`] read a
//! whole test the same way, for a type of any name (#22961).

use super::super::call_identity::{
    integration_test_root, test_names_type_beside, type_declared_beside,
};
use super::super::helper_transfer::impl_self_type;
use super::super::transitive_reach::indexed_declaration;
use super::{SoleLets, assertion_is_written_in_test, method_may_run_owner};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasName},
};

/// How many locals one operand is followed through.
const MAX_LOCALS: usize = 4;

/// How many assertions a test may hold to be read as a whole for each.
const MAX_ASSERTIONS: usize = 32;

struct NamedType<'a> {
    index: &'a RustIndex,
    name: &'a str,
    /// The ways the test writes the type: `State`, `lamp::State`.
    spellings: Vec<String>,
    /// The type's own function of the owner's name.
    method: &'a FunctionSummary,
    declared: ast::Adt,
    owner_name: &'a str,
    reaches_owner: &'a dyn Fn(&str) -> bool,
    /// The test's plain locals, when the assertion is written in the test.
    lets: Option<SoleLets>,
    /// Whether a `let mut` local counts as well. Its first value settles its
    /// type for good, not what it holds later, so this is for a test read as
    /// a whole, where nothing may run the owner.
    reads_mutable: bool,
}

pub(super) fn assertion_reads_it(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    type_name: &str,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    NamedType::named_in(index, test, owner, type_name, reaches_owner).is_some_and(|other| {
        let lets = assertion_is_written_in_test(test, assertion).then(|| SoleLets::of_test(test));
        let other = NamedType { lets, ..other };
        other
            .owner_calls_in_assertion(&assertion.text)
            .is_some_and(|calls| calls > 0)
            // `let mut s = State::Busy(1); s = s.step(); assert_eq!(s, ..)`:
            // the assertion need not hold the call (#23219).
            || (test.body.contains("let mut ")
                && test.assertions.len() <= MAX_ASSERTIONS
                && other.runs_in_whole_test(test))
    })
}

/// Whether every call of the owner's name in `test` is a call on a value of
/// one other type of the workspace, whatever that type is named (#22961), so
/// that the test never runs the owner.
///
/// The test must consist of plain `let`s and standard assertions, each read
/// as [`assertion_reads_it`] reads one assertion. No other function of the
/// workspace it names may run the owner: this is asked where the call paths
/// to the owner are not known, so [`may_run`] reads them by name.
pub(in crate::analysis::classify) fn test_runs_only_another_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> bool {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. }) {
        return false;
    }
    let functions = index.functions();
    let types: std::collections::BTreeSet<String> = index
        .call_identity_memos
        .function_positions_named(index, &owner.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|function| function.id != owner.id)
        .filter_map(impl_self_type)
        .collect();
    let reaches_owner = |name: &str| may_run(index, name, &owner.name, MAX_CALLS);
    types.iter().any(|type_name| {
        NamedType::named_in(index, test, owner, type_name, &reaches_owner)
            .is_some_and(|other| other.runs_in_whole_test(test))
    })
}

/// Whether every call of the owner's name in `test` is a call on a value of
/// the owner's own type (#22961). The test is read as
/// [`test_runs_only_another_type`] reads it. What else it names may still run
/// the owner; the caller asks that.
pub(in crate::analysis::classify) fn test_calls_only_the_owner(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> bool {
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    if !test_names_type_beside(index, test, owner, &owner_type) {
        return false;
    }
    let Some(declared) = type_declared_beside(index, owner, &owner_type) else {
        return false;
    };
    let own = NamedType {
        index,
        name: &owner_type,
        spellings: vec![owner_type.clone()],
        method: owner,
        declared,
        owner_name: &owner.name,
        reaches_owner: &|_| false,
        lets: Some(SoleLets::of_test(test)),
        reads_mutable: false,
    };
    own.owner_calls_in_test(test).is_some_and(|calls| calls > 0)
}

/// Whether `function` sits in an `impl` of one type: its own, or a trait's for
/// it. An impl with generic parameters may be one for every type.
pub(super) fn is_of_a_type(function: &FunctionSummary) -> bool {
    match &function.item.container {
        FunctionContainer::Inherent { .. } => true,
        FunctionContainer::TraitImpl { impl_generics, .. } => impl_generics.is_none(),
        _ => false,
    }
}

/// How many calls deep a function named in a test is followed.
const MAX_CALLS: usize = 3;

/// Whether any workspace function named `name` may call a function named
/// `owner_name`, itself or within `depth` further calls. What lies deeper
/// counts as a call.
fn may_run(index: &RustIndex, name: &str, owner_name: &str, depth: usize) -> bool {
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .any(|function| {
            depth == 0
                || method_may_run_owner(index, function, owner_name, &|called| {
                    may_run(index, called, owner_name, depth - 1)
                })
        })
}

impl<'a> NamedType<'a> {
    /// The type other than the owner's that `type_name` means in `test`, when
    /// it has its own closed method of the owner's name. Its `lets` are not read.
    fn named_in(
        index: &'a RustIndex,
        test: &TestSummary,
        owner: &'a FunctionSummary,
        type_name: &'a str,
        reaches_owner: &'a dyn Fn(&str) -> bool,
    ) -> Option<Self> {
        if !test.body.contains(type_name) || !test.body.contains(owner.name.as_str()) {
            return None;
        }
        let functions = index.functions();
        let named: Vec<&FunctionSummary> = index
            .call_identity_memos
            .function_positions_named(index, &owner.name)
            .iter()
            .filter_map(|&position| functions.get(position))
            .filter(|function| function.id != owner.id)
            .collect();
        // A trait's method may be found before the type's own one. Whichever of
        // the name runs on a value of the other type, it must not be able to
        // run the owner: not in another impl, nor as a trait's default body
        // (#23251). A call by path runs the type's own function first.
        let is_method = |function: &FunctionSummary| {
            !matches!(
                function.item.container,
                FunctionContainer::Inherent { .. } | FunctionContainer::Free
            )
        };
        if (owner.item.has_self_param || is_method(owner))
            && named.iter().any(|function| {
                let is_declaration =
                    matches!(function.item.container, FunctionContainer::Trait { .. })
                        && !function.body.contains('{');
                is_method(function)
                    && !is_declaration
                    && method_may_run_owner(index, function, &owner.name, reaches_owner)
            })
        {
            return None;
        }
        // A type that an integration test file declares itself is read by
        // `test_file_type`, with what may put another crate's in its place.
        if !owner.item.has_self_param
            && integration_test_root(index, &test.file)
            && named
                .iter()
                .any(|function| function.file == test.file && is_of_a_type(function))
        {
            return None;
        }
        let owner_type = impl_self_type(owner)?;
        let written = spellings_in(&test.body, type_name);
        let means = |function: &FunctionSummary| -> Vec<String> {
            let is_it =
                |spelling: &&String| test_names_type_beside(index, test, function, spelling);
            written.iter().filter(is_it).cloned().collect()
        };
        let mut others = named.iter().filter_map(|&function| {
            let may_be_it = (function.file != owner.file || owner_type != type_name)
                && function.item.has_self_param == owner.item.has_self_param
                && is_of_a_type(function)
                && impl_self_type(function).as_deref() == Some(type_name)
                && !method_may_run_owner(index, function, &owner.name, reaches_owner);
            let spellings = may_be_it.then(|| means(function))?;
            (!spellings.is_empty()).then_some((function, spellings))
        });
        let (Some((method, spellings)), None) = (others.next(), others.next()) else {
            return None;
        };
        type_declared_beside(index, owner, &owner_type)?;
        // Without its trait in scope the method is not found on the other type,
        // and a `Deref` may lead on to the owner's.
        if (is_method(owner) || is_method(method))
            && index
                .files()
                .values()
                .any(|facts| facts.source.contains("Deref"))
        {
            return None;
        }
        Some(Self {
            index,
            name: type_name,
            spellings,
            method,
            declared: type_declared_beside(index, method, type_name)?,
            owner_name: &owner.name,
            reaches_owner,
            lets: None,
            reads_mutable: false,
        })
    }
}

/// The paths ending in the word `name` in `text`, each once: `State` and
/// `lamp::State`.
fn spellings_in(text: &str, name: &str) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let found: std::collections::BTreeSet<&str> = masked
        .match_indices(name)
        .filter(|(at, _)| !masked[at + name.len()..].starts_with(is_word))
        .map(|(at, _)| {
            let written = masked[..at]
                .trim_end_matches(|ch: char| is_word(ch) || ch == ':')
                .len();
            &masked[written..at + name.len()]
        })
        .filter(|path| path.rsplit("::").next() == Some(name))
        .collect();
    found.into_iter().map(str::to_string).collect()
}

impl NamedType<'_> {
    /// The owner-named calls of one standard assertion, `None` when one of
    /// them, or anything else in it, may run the owner.
    fn owner_calls_in_assertion(&self, assertion_text: &str) -> Option<usize> {
        // The operands of `assert_eq!(a, b)`, read as those of a call.
        let (head, operands) = assertion_text
            .trim()
            .trim_end_matches(';')
            .split_once('!')?;
        // `let s = ..; assert_eq!(..)` on one line is read as one text.
        let head = head.rsplit(';').next().unwrap_or(head).trim();
        if !super::STANDARD_ASSERTIONS.contains(&head) {
            return None;
        }
        let call = crate::analysis::syntax::parse_clean_expression(&format!("operands{operands}"))?;
        self.owner_calls_in(&call, 0)
    }

    /// Whether `test` as a whole calls the owner's name, and only on values of
    /// this type.
    fn runs_in_whole_test(self, test: &TestSummary) -> bool {
        let whole = Self {
            lets: Some(SoleLets::of_test(test)),
            reads_mutable: true,
            ..self
        };
        whole
            .owner_calls_in_test(test)
            .is_some_and(|calls| calls > 0)
    }

    /// The owner-named calls of a whole test made of plain `let`s and
    /// standard assertions, and with `reads_mutable` also of statements
    /// without a macro (`s = s.step();`, `s.raise(2);`).
    fn owner_calls_in_test(&self, test: &TestSummary) -> Option<usize> {
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&test.body)?;
        let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let body = function.body()?;
        let mut calls = 0usize;
        let asserted = |expression: ast::Expr| match expression {
            ast::Expr::MacroExpr(call) => {
                self.owner_calls_in_assertion(&call.syntax().text().to_string())
            }
            other
                if self.reads_mutable
                    && !other
                        .syntax()
                        .descendants()
                        .any(|node| ast::MacroCall::can_cast(node.kind())) =>
            {
                self.owner_calls_in(&other, 0)
            }
            _ => None,
        };
        for statement in body.statements() {
            calls += match statement {
                ast::Stmt::LetStmt(statement) => {
                    let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                        return None;
                    };
                    // Only a plain `let` is among the read ones.
                    let name = pattern.name()?.text().to_string();
                    self.owner_calls_in(&self.initializer(&name, 0)?, 1)?
                }
                ast::Stmt::ExprStmt(statement) => asserted(statement.expr()?)?,
                ast::Stmt::Item(_) => return None,
            };
        }
        if let Some(tail) = body.tail_expr() {
            calls += asserted(tail)?;
        }
        Some(calls)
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
                let named = token.parent().and_then(|name| name.parent())?;
                let runs_the_other = match ast::MethodCallExpr::cast(named.clone()) {
                    // A function without `self` is called by path only.
                    Some(_) if !self.method.item.has_self_param => false,
                    Some(method) => self.is_a_value(&method.receiver()?, depth),
                    None => self.is_called_by_path(&named),
                };
                if !runs_the_other {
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

    /// Whether `segment` is the last one of `State::step`, called as
    /// `State::step(..)` (#23219). The type's own method wins over a trait's,
    /// whatever the arguments are; they are read like the rest of the operand.
    fn is_called_by_path(&self, segment: &SyntaxNode) -> bool {
        let Some(path) = segment.parent().and_then(ast::Path::cast) else {
            return false;
        };
        let called = path
            .syntax()
            .parent()
            .and_then(ast::PathExpr::cast)
            .is_some_and(|callee| {
                callee
                    .syntax()
                    .parent()
                    .and_then(ast::CallExpr::cast)
                    .and_then(|call| call.expr())
                    .is_some_and(|expression| expression.syntax() == callee.syntax())
            });
        called && self.member(&path).as_deref() == Some(self.owner_name)
    }

    /// What the one plain `let` of `local` binds it to.
    fn initializer(&self, local: &str, depth: usize) -> Option<ast::Expr> {
        if depth >= MAX_LOCALS {
            return None;
        }
        let lets = self.lets.as_ref()?;
        let initializer = match lets.get(local) {
            Some((_, initializer)) => initializer,
            None if self.reads_mutable => lets.first_value_of_mutable(local)?,
            None => return None,
        };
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
                self.is_the_type(&path)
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
                    .is_some_and(|name| name.text() == "clone" || self.returns_it(name.text()))
                    && call
                        .receiver()
                        .is_some_and(|receiver| self.is_a_value(&receiver, depth))
            }
            _ => false,
        }
    }

    fn is_the_type(&self, path: &ast::Path) -> bool {
        let text = path.syntax().text().to_string();
        self.spellings.contains(&text)
    }

    /// `Busy` of `State::Busy`.
    fn member(&self, path: &ast::Path) -> Option<String> {
        let text = path.syntax().text().to_string();
        let (written, member) = text.rsplit_once("::")?;
        if !self.spellings.iter().any(|spelling| spelling == written) {
            return None;
        }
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
            && !method_may_run_owner(self.index, function, self.owner_name, self.reaches_owner)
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
