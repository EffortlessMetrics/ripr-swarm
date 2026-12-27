//! Exact pins on an owner's result that a test first binds or reaches through a
//! receiver: `let (a, at, b) = set.owner(1); assert_eq!(*at, 2); ..` and
//! `assert_eq!(set.owner(1), 2)`.
//!
//! The textual whole-call reading in the parent module starts at the owner's
//! name, so it misses both. This one only feeds the same withholding rule.

use super::{bound_names, degenerate_input, path_ident};
use crate::analysis::classify::gap_admission::is_ignored;
use crate::analysis::classify::helper_transfer::impl_self_type;
use crate::analysis::classify::owner_pin::workspace_type_name_count;
use crate::analysis::classify::reveal::{
    assertion_comparison_operands, file_imports_foreign_callee_name,
};
use crate::analysis::facts::{FunctionContainer, TestFact};
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{OracleKind, OracleStrength};
use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxNode};

/// Whether `test` pins the result of one direct `owner(..)` or
/// `receiver.owner(..)` call exactly: the call is a whole `assert_eq!` operand,
/// or a top-level `let` binds it and every bound name is, whole, the operand of
/// an exact top-level `assert_eq!`. A part the test drops (`_`), never checks,
/// checks only through a projection (`before.len()`) or uses before its check
/// keeps the gap, because the change may show only there.
pub(super) fn pins_bound_result(
    test: &TestFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if is_ignored(test)
        || test
            .attrs
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(test.body.as_str()))
            .any(|text| text.contains("should_panic"))
    {
        return false;
    }
    let Some(statements) = straight_line_statements(&test.body) else {
        return false;
    };
    let pins: Vec<(usize, [ast::Expr; 2])> = statements
        .iter()
        .enumerate()
        .filter_map(|(at, statement)| Some((at, exact_operands(test, statement)?)))
        .collect();
    let calls_owner = |expr: &ast::Expr, before: &[ast::Stmt]| {
        calls_owner_on_a_real_input(expr, &owner.name, before)
            && names_the_owner_itself(expr, before, test, owner, index)
    };
    let direct = pins.iter().any(|(at, [left, right])| {
        [(left, right), (right, left)]
            .into_iter()
            .any(|(call, other)| {
                calls_owner(&unwrapped(call.clone()), &statements[..*at])
                    && !names(other.syntax(), &owner.name)
            })
    });
    direct
        || statements.iter().enumerate().any(|(at, statement)| {
            let ast::Stmt::LetStmt(binding) = statement else {
                return false;
            };
            let (Some(pattern), Some(initializer)) = (binding.pat(), binding.initializer()) else {
                return false;
            };
            if !calls_owner(&initializer, &statements[..at]) {
                return false;
            }
            let bound = match &pattern {
                ast::Pat::IdentPat(_) => bound_names(pattern.syntax()),
                ast::Pat::TuplePat(tuple)
                    if tuple
                        .fields()
                        .all(|field| matches!(field, ast::Pat::IdentPat(_))) =>
                {
                    bound_names(pattern.syntax())
                }
                _ => return false,
            };
            let checked_whole = |name: &String| {
                pins.iter().any(|(pin, [left, right])| {
                    *pin > at
                        // Any other use may change the value first:
                        // `at = 2;`, `before.clear();`, a new `let at`.
                        && !statements[at + 1..*pin].iter().any(|between| {
                            !is_macro_statement(between) && mentions(between.syntax(), name)
                        })
                        && [(left, right), (right, left)].into_iter().any(|(side, other)| {
                            whole_value_name(side.clone()).as_ref() == Some(name)
                                && !names(other.syntax(), &owner.name)
                                && !bound.iter().any(|name| mentions(other.syntax(), name))
                        })
                })
            };
            !bound.is_empty() && bound.iter().all(checked_whole)
        })
}

/// The test body's own statements, or `None` when one of them may leave early
/// or the body does not parse. A trailing `assert_eq!(..)` with no semicolon is
/// the block's tail and is not read here, so it keeps the gap.
fn straight_line_statements(test_body: &str) -> Option<Vec<ast::Stmt>> {
    let list = parse_clean_source_file(test_body)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    let statements: Vec<ast::Stmt> = list.statements().collect();
    (!statements
        .iter()
        .any(|statement| super::has_other_exit(statement.syntax())))
    .then_some(statements)
}

/// The operands of a statement that is one of the test's strong exact
/// `assert_eq!` checks.
fn exact_operands(test: &TestFact, statement: &ast::Stmt) -> Option<[ast::Expr; 2]> {
    let squash = |text: &str| -> String {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .trim_end_matches(';')
            .to_string()
    };
    let wanted = squash(&statement.syntax().text().to_string());
    let assertion = test.assertions.iter().find(|assertion| {
        assertion.strength == OracleStrength::Strong
            && assertion.kind == OracleKind::ExactValue
            && assertion.text.trim_start().starts_with("assert_eq!")
            && squash(&assertion.text) == wanted
    })?;
    let [left, right] = assertion_comparison_operands(&assertion.text)?;
    Some([parse_expression(left)?, parse_expression(right)?])
}

fn parse_expression(text: &str) -> Option<ast::Expr> {
    parse_clean_source_file(&format!("fn operand() {{ let _ = {text}; }}"))?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()
}

/// `&x`, `*x` and `(x)` read the whole of `x`.
fn unwrapped(mut expr: ast::Expr) -> ast::Expr {
    loop {
        let inner = match &expr {
            ast::Expr::RefExpr(reference) => reference.expr(),
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
                prefix.expr()
            }
            _ => None,
        };
        match inner {
            Some(inner) => expr = inner,
            None => return expr,
        }
    }
}

/// The local an operand reads whole: the name itself, or a copy of all its
/// elements in order (`before.iter().copied().collect::<Vec<_>>()`).
fn whole_value_name(expr: ast::Expr) -> Option<String> {
    const EVERY_ELEMENT: [&str; 9] = [
        "as_slice",
        "clone",
        "cloned",
        "copied",
        "into_iter",
        "iter",
        "to_owned",
        "to_vec",
        "collect",
    ];
    let mut expr = unwrapped(expr);
    while let ast::Expr::MethodCallExpr(call) = &expr {
        let method = call.name_ref()?.text().to_string();
        let takes_nothing = call.arg_list()?.args().next().is_none();
        // A set, map or string drops elements, order or boundaries.
        let into_vec = method != "collect"
            || call.generic_arg_list().is_some_and(|generics| {
                let target = generics.syntax().text().to_string();
                target
                    .replace(char::is_whitespace, "")
                    .starts_with("::<Vec<")
            });
        if !takes_nothing || !into_vec || !EVERY_ELEMENT.contains(&method.as_str()) {
            return None;
        }
        expr = unwrapped(call.receiver()?);
    }
    path_ident(&expr)
}

/// Whether the call resolves to `owner` and not to another item of its name.
/// A method needs a receiver whose own `let` in `before` spells the owner's
/// type.
fn names_the_owner_itself(
    call: &ast::Expr,
    before: &[ast::Stmt],
    test: &TestFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let path_of = |call: &ast::CallExpr| match call.expr() {
        Some(ast::Expr::PathExpr(path)) => Some(path.syntax().text().to_string()),
        _ => None,
    };
    let Some(self_type) = impl_self_type(owner) else {
        // A free function is called by its bare name or through its modules.
        let ast::Expr::CallExpr(call) = call else {
            return false;
        };
        let Some(path) = path_of(call) else {
            return false;
        };
        let mut modules: Vec<&str> = path.split("::").map(str::trim).collect();
        modules.pop();
        return owner.item.container == FunctionContainer::Free
            && modules.iter().all(|module| {
                matches!(*module, "crate" | "self" | "super")
                    || index.package_names.contains(*module)
                    || owner
                        .file
                        .with_extension("")
                        .iter()
                        .any(|part| part.to_str() == Some(module))
            });
    };
    if !type_name_means_the_owners(&self_type, test, owner, index) {
        return false;
    }
    match call {
        ast::Expr::CallExpr(call) => path_of(call).is_some_and(|path| {
            path.replace(char::is_whitespace, "") == format!("{self_type}::{}", owner.name)
        }),
        ast::Expr::MethodCallExpr(call) => call
            .receiver()
            .and_then(|receiver| path_ident(&receiver))
            .and_then(|receiver| last_binding(&receiver, before))
            .is_some_and(|binding| binds_a_value_of(&binding, &self_type, index)),
        _ => false,
    }
}

/// Whether the bare name `self_type` in the test's file is the type `owner`
/// belongs to: the test sits in the owner's file or in a module under it, or
/// the workspace declares the name once.
fn type_name_means_the_owners(
    self_type: &str,
    test: &TestFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let beside = test.file == owner.file || test.file.starts_with(owner.file.with_extension(""));
    let rival = index.functions().iter().any(|function| {
        function.id != owner.id
            && function.name == owner.name
            && function.file == owner.file
            && impl_self_type(function).as_deref() == Some(self_type)
    });
    let foreign = index.files().get(&test.file).is_none_or(|file| {
        file_imports_foreign_callee_name(&file.data().source, self_type, &index.package_names)
    });
    !rival && !foreign && (beside || workspace_type_name_count(self_type, index) == 1)
}

/// The last `let` in `before` that binds `name`.
fn last_binding(name: &str, before: &[ast::Stmt]) -> Option<ast::LetStmt> {
    before.iter().rev().find_map(|statement| match statement {
        ast::Stmt::LetStmt(binding)
            if binding
                .pat()
                .is_some_and(|pat| bound_names(pat.syntax()).iter().any(|bound| bound == name)) =>
        {
            Some(binding.clone())
        }
        _ => None,
    })
}

/// Whether `binding` spells `self_type` as the type of the one name it binds:
/// `let x: T = ..`, `T(..)`, `T { .. }`, `T::new(..)` for a function that
/// returns `T`, or `.collect::<T>()`.
fn binds_a_value_of(binding: &ast::LetStmt, self_type: &str, index: &RustIndex) -> bool {
    let names_type = |text: &str| {
        let compact = text.replace(char::is_whitespace, "");
        compact
            .split('<')
            .next()
            .is_some_and(|name| name.trim_end_matches("::") == self_type)
    };
    if !matches!(binding.pat(), Some(ast::Pat::IdentPat(_))) {
        return false;
    }
    if let Some(annotation) = binding.ty() {
        return names_type(&annotation.syntax().text().to_string());
    }
    let returns_type = |name: &str| {
        let mut defined = index
            .functions()
            .iter()
            .filter(|function| {
                function.name == name && impl_self_type(function).as_deref() == Some(self_type)
            })
            .peekable();
        // `Default`, `From` and `FromIterator` return `Self` by their traits.
        if defined.peek().is_none() {
            return matches!(name, "default" | "from" | "from_iter");
        }
        defined.all(|function| {
            parse_clean_source_file(&function.body)
                .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
                .and_then(|function| function.ret_type()?.ty())
                .is_some_and(|ty| {
                    let text = ty.syntax().text().to_string();
                    text == "Self" || names_type(&text)
                })
        })
    };
    match binding.initializer() {
        Some(ast::Expr::RecordExpr(record)) => record
            .path()
            .is_some_and(|path| names_type(&path.syntax().text().to_string())),
        Some(ast::Expr::CallExpr(call)) => {
            let Some(ast::Expr::PathExpr(path)) = call.expr() else {
                return false;
            };
            let text = path.syntax().text().to_string();
            match text.rsplit_once("::") {
                None => names_type(&text),
                Some((qualifier, name)) => names_type(qualifier) && returns_type(name),
            }
        }
        Some(ast::Expr::MethodCallExpr(call)) => {
            call.name_ref().is_some_and(|name| name.text() == "collect")
                && call.generic_arg_list().is_some_and(|generics| {
                    let text = generics.syntax().text().to_string();
                    names_type(text.trim_start_matches("::").trim().trim_start_matches('<'))
                })
        }
        _ => false,
    }
}

fn is_macro_statement(statement: &ast::Stmt) -> bool {
    matches!(statement, ast::Stmt::ExprStmt(expr)
        if matches!(expr.expr(), Some(ast::Expr::MacroExpr(_))))
}

/// Whether any token under `node`, macro arguments included, spells `name`.
fn mentions(node: &SyntaxNode, name: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .any(|token| token.text() == name)
}

/// `owner(..)`, `Path::owner(..)` or `local.owner(..)` whose arguments, and
/// whose receiver's own `let`, are not an empty or zero input. A receiver built
/// anywhere else is unread, so it does not count.
fn calls_owner_on_a_real_input(expr: &ast::Expr, owner: &str, before: &[ast::Stmt]) -> bool {
    let arguments = |list: Option<ast::ArgList>| {
        list.is_some_and(|list| !degenerate_input(&list.syntax().text().to_string()))
    };
    match expr {
        ast::Expr::CallExpr(call) => {
            let named = match call.expr() {
                Some(ast::Expr::PathExpr(path)) => path
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| name.text() == owner),
                _ => false,
            };
            named && arguments(call.arg_list())
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| name.text() == owner)
                && arguments(call.arg_list())
                && call
                    .receiver()
                    .and_then(|receiver| path_ident(&receiver))
                    .and_then(|receiver| last_binding(&receiver, before)?.initializer())
                    .is_some_and(|value| !degenerate_input(&value.syntax().text().to_string()))
        }
        _ => false,
    }
}

fn names(node: &SyntaxNode, owner: &str) -> bool {
    node.descendants()
        .filter_map(ast::NameRef::cast)
        .any(|name| name.text() == owner)
}
