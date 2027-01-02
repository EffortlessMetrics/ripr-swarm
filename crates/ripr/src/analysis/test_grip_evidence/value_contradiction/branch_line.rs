//! Whether a test's owner calls can run a changed line inside an `if`
//! branch (#16524).
//!
//! A changed line inside one branch runs only when the call's arguments
//! select that branch. When every owner call in a test has integer literal
//! arguments that fold every condition on the path away from the line, the
//! test runs the old and the new owner alike, whatever it asserts. Only a
//! test and owner whose every run of the owner is visible may answer
//! `Some(false)`; anything else is `None` and keeps today's reading.

use super::{
    Value, branch_index, declared_integer_range, integer_literal_in_type, whole_integer_literal,
};
use crate::analysis::classify::{UnreadItems, callee_is_unique, macro_names_rebound_for};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::{NameScopes, parse_clean_source_file_memoized};
use crate::domain::{Probe, ProbeFamily, RelationReason};
use ra_ap_syntax::{
    AstNode, ast, ast::HasArgList, ast::HasAttrs, ast::HasGenericParams, ast::HasName,
};

use std::collections::BTreeMap;

const ASSERTIONS: [&str; 3] = ["assert", "assert_eq", "assert_ne"];
const STANDARD_DERIVES: [&str; 9] = [
    "Debug",
    "Default",
    "PartialEq",
    "Eq",
    "Clone",
    "Copy",
    "Hash",
    "PartialOrd",
    "Ord",
];
const PLAIN_FIELD_TYPES: [&str; 17] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "bool",
    "char", "f32", "f64", "()",
];

/// The infection reason when every related call can be shown to skip the edit.
pub(in crate::analysis) fn skipped_branch_change(
    owner: &FunctionSummary,
    probe: &Probe,
    before: &str,
    related: &[(&TestSummary, RelationReason)],
    index: &RustIndex,
    unread: UnreadItems,
) -> Option<&'static str> {
    if related.is_empty() {
        return None;
    }
    let line = probe.location.line.checked_sub(owner.start_line)?;
    let record = (probe.family == ProbeFamily::FieldConstruction
        && before.trim_start().starts_with("if "))
    .then(|| inline_changed_record(before, owner.body.lines().nth(line)?, &probe.expression))
    .flatten();
    let skipped = related.iter().all(|(test, reason)| {
        *reason == RelationReason::DirectOwnerCall
            && changed_line_reached(owner, line + 1, record.as_deref(), test, index, unread)
                == Some(false)
    });
    skipped.then_some(if record.is_some() {
        "Every related test that can run the owner calls it with arguments that skip the changed field initializer"
    } else {
        "Every related test that can run the owner calls it with arguments that select another branch than the changed line"
    })
}

/// `Some(false)` when no owner call in `test` can run the selected record or body-relative line of
/// `owner`, `Some(true)` when one does, `None` when either side is not read.
///
/// It reads only when all of these hold:
/// - the owner is a unique free function in the test's own file whose
///   parameters are plain names of primitive integer type;
/// - the owner body runs no user code a test call could re-enter the owner
///   through: no call but a capitalized constructor, no method call, macro,
///   closure, nested item, index, `?`, `.await`, deref or arithmetic on a
///   non-primitive operand;
/// - every struct the owner builds is declared in that file with primitive
///   fields, and the file implements no trait by hand and declares no macro,
///   so equality, drop and clone of the result are derived;
/// - the test's calls are all bare calls of the owner with one integer
///   literal per parameter that fits its type, inside `let` statements and
///   `assert!`/`assert_eq!`/`assert_ne!` macros nobody rebinds.
fn changed_line_reached(
    owner: &FunctionSummary,
    body_line: usize,
    record: Option<&str>,
    test: &TestSummary,
    index: &RustIndex,
    unread: UnreadItems,
) -> Option<bool> {
    if owner.file != test.file
        || !matches!(owner.item.container, FunctionContainer::Free)
        || !callee_is_unique(&owner.name, index)
        || macro_names_rebound_for(index, &ASSERTIONS, [test])
    {
        return None;
    }
    let parameter_types = owner_parameter_types(owner)?;
    if !file_runs_only_derived_code(owner, index, unread) {
        return None;
    }
    let scopes = index
        .source_syntax
        .get(index, &test.file)?
        .name_scopes(test)?;
    let calls = test_owner_calls(test, &owner.name, &scopes)?;
    if calls.is_empty() {
        return None;
    }
    let branches = branch_index::owner_branch_index(&owner.body);
    let branches = branches.as_ref().as_ref()?;
    let mut reached = false;
    for arguments in calls {
        if arguments.len() != parameter_types.len() {
            return None;
        }
        let mut values = Vec::with_capacity(arguments.len());
        for (argument, ty) in arguments.iter().zip(&parameter_types) {
            values.push(integer_literal_in_type(argument, ty)?);
        }
        reached |= match record {
            Some(record) => {
                let values = values.into_iter().map(Value::Int).collect();
                branches.reached(values, record, body_line)?
            }
            None => branches.line_reached(values, body_line)?,
        };
    }
    Some(reached)
}

/// When both arms share a line, identify the record by the exact old/new
/// edit. A second edit to the guard or either arm invalidates that identity.
fn inline_changed_record(before: &str, after: &str, field: &str) -> Option<String> {
    let after = after.trim();
    if !after.starts_with("if ") {
        return None;
    }
    const PREFIX: &str = "fn ripr_arm() { ";
    let parse = parse_clean_source_file_memoized(&format!("{PREFIX}{after}\n}}"))?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let ast::Expr::IfExpr(guard) = function.body()?.tail_expr()? else {
        return None;
    };
    let Some(ast::ElseBranch::Block(other)) = guard.else_branch() else {
        return None;
    };
    for block in [guard.then_branch()?, other] {
        let Some(ast::Expr::RecordExpr(record)) = block.tail_expr() else {
            continue;
        };
        for member in record.record_expr_field_list()?.fields() {
            if member.syntax().text() != field {
                continue;
            }
            let value = member.expr()?;
            let span = value.syntax().text_range();
            let start = usize::from(span.start()).checked_sub(PREFIX.len())?;
            let end = usize::from(span.end()).checked_sub(PREFIX.len())?;
            let old_value = before
                .trim()
                .strip_prefix(after.get(..start)?)
                .and_then(|rest| rest.strip_suffix(after.get(end..)?));
            let decimal = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            if decimal(after.get(start..end)?) && old_value.is_some_and(decimal) {
                return Some(record.syntax().text().to_string());
            }
        }
    }
    None
}

/// The owner's parameter types when every parameter is a plain name of a
/// primitive integer type and the body runs no user code (see
/// [`changed_line_reached`]).
fn owner_parameter_types(owner: &FunctionSummary) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let params = function.param_list()?;
    if params.self_param().is_some() || function.generic_param_list().is_some() {
        return None;
    }
    let mut types = Vec::new();
    let mut names = Vec::new();
    for param in params.params() {
        let ast::Pat::IdentPat(ident) = param.pat()? else {
            return None;
        };
        let name = ident.name()?.text().to_string();
        if ident.syntax().text().to_string() != name {
            return None;
        }
        let ty = param.ty()?.syntax().text().to_string();
        declared_integer_range(&ty)?;
        names.push(name);
        types.push(ty);
    }
    let body = function.body()?;
    let runs_user_code = body.syntax().descendants().any(|node| {
        if let Some(call) = ast::CallExpr::cast(node.clone()) {
            return !call.expr().is_some_and(|callee| constructor_path(&callee));
        }
        if let Some(prefix) = ast::PrefixExpr::cast(node.clone()) {
            return matches!(prefix.op_kind(), Some(ast::UnaryOp::Deref));
        }
        if let Some(binary) = ast::BinExpr::cast(node.clone()) {
            return !matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && [binary.lhs(), binary.rhs()]
                    .into_iter()
                    .any(|side| !side.is_some_and(|side| primitive_operand(&side, &names)));
        }
        ast::MethodCallExpr::can_cast(node.kind())
            || ast::MacroCall::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
            || ast::Fn::can_cast(node.kind())
            || ast::IndexExpr::can_cast(node.kind())
            || ast::TryExpr::can_cast(node.kind())
            || ast::AwaitExpr::can_cast(node.kind())
            // A pattern that binds a parameter's name shadows it for the
            // conditions under it, which the fold would read as the call's
            // argument (a closure or match arm the rebinding scan skips).
            || ast::IdentPat::cast(node).is_some_and(|ident| {
                ident
                    .name()
                    .is_some_and(|name| names.iter().any(|param| *param == name.text()))
            })
    });
    (!runs_user_code).then_some(types)
}

/// A callee that constructs a value: a path whose last segment is
/// capitalized (`Point`, `Some`, `Shape::Circle`).
fn constructor_path(callee: &ast::Expr) -> bool {
    let ast::Expr::PathExpr(path) = callee else {
        return false;
    };
    path.path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| {
            name.text()
                .starts_with(|first: char| first.is_ascii_uppercase())
        })
}

/// An operand whose operators have primitive semantics: a literal, a
/// parameter, a capitalized constant, or a parenthesized, negated or
/// operator expression of those.
fn primitive_operand(expression: &ast::Expr, parameters: &[String]) -> bool {
    match expression {
        ast::Expr::Literal(_) => true,
        ast::Expr::PathExpr(path) => path.path().is_some_and(|path| {
            path.qualifier().is_none()
                && path
                    .segment()
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| {
                        let name = name.text();
                        parameters.iter().any(|param| *param == name)
                            || (name.starts_with(|first: char| first.is_ascii_uppercase())
                                && name.chars().all(|ch| !ch.is_ascii_lowercase()))
                    })
        }),
        ast::Expr::ParenExpr(inner) => inner
            .expr()
            .is_some_and(|inner| primitive_operand(&inner, parameters)),
        ast::Expr::PrefixExpr(prefix) => {
            matches!(
                prefix.op_kind(),
                Some(ast::UnaryOp::Neg | ast::UnaryOp::Not)
            ) && prefix
                .expr()
                .is_some_and(|inner| primitive_operand(&inner, parameters))
        }
        ast::Expr::BinExpr(binary) => [binary.lhs(), binary.rhs()]
            .into_iter()
            .all(|side| side.is_some_and(|side| primitive_operand(&side, parameters))),
        _ => false,
    }
}

/// Whether the owner's file leaves equality, drop and clone of what the
/// owner builds to derives over primitive fields: no hand-written trait
/// impl, no macro definition or item macro, and every struct the owner names
/// declared there with primitive fields.
fn file_runs_only_derived_code(
    owner: &FunctionSummary,
    index: &RustIndex,
    unread: UnreadItems,
) -> bool {
    let Some(source) = index.files().get(&owner.file) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file_memoized(&source.source) else {
        return false;
    };
    let file = parse.tree();
    let hand_written = file.syntax().descendants().any(|node| {
        ast::Impl::cast(node.clone()).is_some_and(|item| item.trait_().is_some())
            || ast::MacroRules::can_cast(node.kind())
            || ast::MacroDef::can_cast(node.kind())
            || ast::MacroCall::cast(node).is_some_and(|call| {
                unread == UnreadItems::Refuse
                    && call.syntax().parent().is_some_and(|parent| {
                        ast::SourceFile::can_cast(parent.kind())
                            || ast::ItemList::can_cast(parent.kind())
                    })
            })
    });
    if hand_written {
        return false;
    }
    let Some(owner_parse) = parse_clean_source_file_memoized(owner.body.as_str()) else {
        return false;
    };
    let built = owner_parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(|node| {
            let path = ast::RecordExpr::cast(node.clone())
                .and_then(|record| record.path())
                .or_else(|| {
                    ast::CallExpr::cast(node).and_then(|call| match call.expr()? {
                        ast::Expr::PathExpr(path) => path.path(),
                        _ => None,
                    })
                })?;
            Some(path)
        });
    let mut plain = true;
    for path in built {
        let name = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string());
        let wrapper =
            path.qualifier().is_none() && matches!(name.as_deref(), Some("Some" | "Ok" | "Err"));
        plain &= wrapper
            || (path.qualifier().is_none()
                && name.is_some_and(|name| struct_is_plain(&file, &name)));
    }
    plain
}

/// Whether `name` is one non-generic struct of `file` with primitive fields
/// and only standard derives, so its equality, clone and drop run no user
/// code.
fn struct_is_plain(file: &ast::SourceFile, name: &str) -> bool {
    let declared: Vec<ast::Struct> = file
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|item| item.name().is_some_and(|n| n.text() == name))
        .collect();
    let [declared] = declared.as_slice() else {
        return false;
    };
    let plain_type = |ty: Option<ast::Type>| {
        ty.is_some_and(|ty| PLAIN_FIELD_TYPES.contains(&ty.syntax().text().to_string().as_str()))
    };
    let fields_plain = match declared.field_list() {
        Some(ast::FieldList::RecordFieldList(fields)) => {
            fields.fields().all(|field| plain_type(field.ty()))
        }
        Some(ast::FieldList::TupleFieldList(fields)) => {
            fields.fields().all(|field| plain_type(field.ty()))
        }
        None => true,
    };
    declared.generic_param_list().is_none()
        && fields_plain
        && declared.attrs().all(|attr| {
            attr.simple_name().as_deref() == Some("derive") && {
                let text = attr.syntax().text().to_string();
                text.split_once('(')
                    .and_then(|(_, rest)| rest.rsplit_once(')'))
                    .is_some_and(|(names, _)| {
                        names
                            .split(',')
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .all(|name| STANDARD_DERIVES.contains(&name))
                    })
            }
        })
}

/// The argument lists of every call in the test, when each is a bare call of
/// `owner` and the body holds only `let` statements and assertion macros.
fn test_owner_calls(
    test: &TestSummary,
    owner: &str,
    scopes: &NameScopes,
) -> Option<Vec<Vec<String>>> {
    let parse = parse_clean_source_file_memoized(test.body.as_str())?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?;
    if function.param_list()?.params().next().is_some() {
        return None;
    }
    let mut calls = Vec::new();
    let mut literals = BTreeMap::new();
    for statement in body.statements() {
        let assertion = match statement {
            ast::Stmt::LetStmt(binding) => {
                let ast::Pat::IdentPat(pat) = binding.pat()? else {
                    return None;
                };
                let name = pat.name()?.text().to_string();
                if pat.syntax().text().to_string() != name
                    || name.trim_start_matches("r#") == owner
                    || binding.let_else().is_some()
                {
                    return None;
                }
                let value = binding.initializer()?.syntax().text().to_string();
                // Initializers see the preceding binding, even when this let
                // shadows its name. Only a complete immutable literal carries.
                calls.extend(owner_calls_in(&value, owner, scopes, &literals)?);
                let name = name.trim_start_matches("r#");
                if !name.chars().all(crate::analysis::folds_to_itself) {
                    // A visually different Unicode spelling can bind the same
                    // normalized identifier. Forget previous literal names.
                    literals.clear();
                    continue;
                }
                literals.remove(name);
                if binding.attrs().next().is_none()
                    && binding.ty().is_none()
                    && whole_integer_literal(&value).is_some()
                {
                    literals.insert(name.to_owned(), value);
                }
                continue;
            }
            ast::Stmt::ExprStmt(expression) => {
                let ast::Expr::MacroExpr(call) = expression.expr()? else {
                    return None;
                };
                call.macro_call()?
            }
            ast::Stmt::Item(ast::Item::MacroCall(call)) => call,
            ast::Stmt::Item(_) => return None,
        };
        calls.extend(owner_calls_in(
            &assertion_arguments(&assertion)?,
            owner,
            scopes,
            &literals,
        )?);
    }
    if let Some(tail) = body.tail_expr() {
        let ast::Expr::MacroExpr(call) = tail else {
            return None;
        };
        calls.extend(owner_calls_in(
            &assertion_arguments(&call.macro_call()?)?,
            owner,
            scopes,
            &literals,
        )?);
    }
    Some(calls)
}

/// The token text inside an `assert!`, `assert_eq!` or `assert_ne!` call.
fn assertion_arguments(call: &ast::MacroCall) -> Option<String> {
    let path = call.path()?.syntax().text().to_string();
    if !ASSERTIONS.contains(&path.as_str()) {
        return None;
    }
    Some(call.token_tree()?.syntax().text().to_string())
}

/// A bare prelude constructor runs no user code. Check every visible scope:
/// a local alias, a module item or a glob import can bind a callable value
/// with exactly the same name. A same-file `super::*` is covered by the
/// parent module in this same scope chain.
fn prelude_constructor(name: &str, scopes: &NameScopes) -> bool {
    matches!(name, "Some" | "Ok" | "Err")
        && scopes.scopes.iter().all(|scope| {
            !scope.defines.contains(name)
                && !scope.local_bindings.contains_key(name)
                && !scope.block_bindings.contains(name)
                && scope.imports_of(name).next().is_none()
                && !scope.block_globs
                && scope.globs.iter().all(|path| {
                    !scope.modules.is_empty()
                        && path.as_deref().is_some_and(|parts| parts == ["super"])
                })
        })
}

/// Read each actual call expression in an initializer or assertion's
/// arguments. A callback, a method, or a nested macro can run the owner
/// with arguments other than the ones this reader folds.
fn owner_calls_in(
    text: &str,
    owner: &str,
    scopes: &NameScopes,
    literals: &BTreeMap<String, String>,
) -> Option<Vec<Vec<String>>> {
    let parse = parse_clean_source_file_memoized(&format!("fn ripr_args() {{ let _ = {text}; }}"))?;
    let mut calls = Vec::new();
    let expression = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    // A block, closure or match arm may rebind an outer name. Only use
    // the statement-level binding when this expression declares no names.
    let no_inner_bindings = !expression
        .syntax()
        .descendants()
        .any(|node| ast::Pat::can_cast(node.kind()) || ast::Item::can_cast(node.kind()));
    for node in expression.syntax().descendants() {
        if ast::MacroCall::can_cast(node.kind()) || ast::MethodCallExpr::can_cast(node.kind()) {
            return None;
        }
        let Some(call) = ast::CallExpr::cast(node) else {
            continue;
        };
        let ast::Expr::PathExpr(callee) = call.expr()? else {
            return None;
        };
        let path = callee.path()?;
        let name = path.as_single_name_ref()?.text().to_string();
        let name = name.trim_start_matches("r#");
        if name == owner {
            calls.push(
                call.arg_list()?
                    .args()
                    .map(|arg| {
                        let text = arg.syntax().text().to_string();
                        if no_inner_bindings
                            && let Some(literal) = literals.get(text.trim_start_matches("r#"))
                        {
                            return literal.clone();
                        }
                        text
                    })
                    .collect(),
            );
        } else if !prelude_constructor(name, scopes) {
            return None;
        }
    }
    Some(calls)
}
