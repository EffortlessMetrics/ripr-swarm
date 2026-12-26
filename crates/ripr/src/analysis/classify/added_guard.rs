//! #20263: an added `if s == "lit" { return Err(X); }` guard that changes no
//! input's result is not discriminated by any test.
//!
//! `parse("-1") == Err(E::Invalid(0))` holds with and without an added
//! `if s == "-1" { return Err(E::Invalid(0)); }` above
//! `s.parse().map_err(|_| E::Invalid(0))`, yet the input sits on the guard's
//! literal, so the predicate lens read it `exposed`.
//!
//! Withholding only, and only on proof, for one closed shape: the guard takes
//! one literal that certainly fails to parse, and the rest of the owner maps
//! that failed parse to the same `Err(X)`. The two versions are then the same
//! function, and tests that run it only on that literal see the same
//! result under any change to the guard's condition. A run on another input
//! anywhere in the indexed sources can catch a wrong guard, so it keeps the
//! reading, as does anything else unproven.

use ra_ap_syntax::ast::{
    self, HasArgList, HasGenericArgs, HasGenericParams, HasModuleItem, HasName,
};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};

use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{Probe, ProbeFamily};

use super::owner_pin::owner_builds_declared_error_variant;
use super::owner_pin::short_circuit::operand_tokens;

/// Marks the discriminate summary, so the finding's `missing` line repeats it.
pub(in crate::analysis) const ADDED_GUARD_AGREEMENT: &str = "added_guard_same_value";

/// The discriminate-stage summary that replaces a credited oracle.
#[derive(Debug)]
pub(in crate::analysis) struct AddedGuardAgreement {
    /// Source text of the value the added guard returns.
    returned: String,
    /// The owner's name and the one input the guard takes.
    owner: String,
    literal: String,
}

impl AddedGuardAgreement {
    /// Whether the indexed sources run the owner only on the guard's
    /// literal, from the related tests. A run on another input can catch a
    /// wrong guard (its condition negated fails a test that pins a parsing
    /// input), whoever makes it: a helper, a wrapper, a macro, a `Drop`, a
    /// test that is not related. So the owner's name is read as text, closed
    /// world: every place any indexed source spells it must be its one
    /// definition, a one-line unrenamed `use`, a method call on something
    /// else (`.name(`), or `name("lit")` inside a related test. One other spelling, in code, a
    /// comment or a string, keeps the reading.
    pub(in crate::analysis) fn every_run_sits_on_the_literal<'a>(
        &self,
        tests: impl Iterator<Item = &'a TestSummary>,
        index: &RustIndex,
        workspace_complete: bool,
    ) -> bool {
        if !workspace_complete {
            return false;
        }
        let tests: Vec<&TestSummary> = tests.collect();
        let call = format!("(\"{}\")", self.literal);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let (mut definitions, mut calls) = (0usize, 0usize);
        for (path, file) in index.files().iter() {
            let source: &str = &file.source;
            for (at, _) in source.match_indices(self.owner.as_str()) {
                let before = source.get(..at).unwrap_or_default();
                let after = source.get(at + self.owner.len()..).unwrap_or_default();
                // Part of a longer name, or of a raw identifier's body.
                if before.chars().next_back().is_some_and(word)
                    || after.chars().next().is_some_and(word)
                {
                    continue;
                }
                let line = 1 + before.bytes().filter(|byte| *byte == b'\n').count();
                let head = before.trim_end();
                let defines = head.strip_suffix("fn").is_some_and(|rest| {
                    head.len() != before.len() && !rest.chars().next_back().is_some_and(word)
                });
                let in_related_test = tests.iter().any(|test| {
                    test.file == *path && (test.start_line..=test.end_line).contains(&line)
                });
                // A one-line `use` that brings the name in unrenamed.
                let text = source.lines().nth(line - 1).unwrap_or_default().trim();
                let imports = (text.starts_with("use ") || text.starts_with("pub use "))
                    && text.ends_with(';')
                    && !text.contains(" as ");
                if defines {
                    definitions += 1;
                } else if imports || before.ends_with('.') {
                    // A method of another value; a method named like the
                    // owner would be a second definition.
                } else if in_related_test && after.starts_with(&call) {
                    calls += 1;
                } else {
                    return false;
                }
            }
        }
        definitions == 1 && calls > 0
    }

    pub(in crate::analysis) fn summary(&self) -> String {
        format!(
            "Discriminator unconfirmed: without the added guard the input it takes already returns `{}`, so no assertion can tell the two versions apart ({ADDED_GUARD_AGREEMENT})",
            self.returned
        )
    }
}

struct Guard {
    owner: ast::Fn,
    /// The `if` statement's position among the body's statements.
    position: usize,
    condition: ast::Expr,
    returned: ast::Expr,
    /// The new-side lines the `if` statement spans.
    lines: std::ops::RangeInclusive<usize>,
}

/// Whether the added predicate `probe` must lose a credited discriminator.
pub(in crate::analysis) fn added_guard_agreement(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
) -> Option<AddedGuardAgreement> {
    let guard = added_guard(probe, owner, changed)?;
    let literal = parse_already_gives(&guard, owner, changed, index)?;
    Some(AddedGuardAgreement {
        returned: guard.returned.syntax().text().to_string(),
        owner: owner.name.clone(),
        literal,
    })
}

/// The wholly added `if cond { return V; }`, a direct statement of the body,
/// whose condition holds the probe's line, in a diff that removes no line of
/// the owner.
fn added_guard(probe: &Probe, owner: &FunctionSummary, changed: &ChangedFile) -> Option<Guard> {
    if probe.family != ProbeFamily::Predicate || probe.before.is_some() || probe.after.is_none() {
        return None;
    }
    let span = owner.start_line..=owner.end_line;
    if changed
        .removed_lines
        .iter()
        .any(|line| span.contains(&line.new_side_line))
    {
        return None;
    }
    let body = owner.body.as_str();
    let function = parse_clean_source_file(body)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    // Offsets may fall inside a character, so lines are counted over bytes.
    let line_of = |offset: usize| {
        let before = body.as_bytes().iter().take(offset);
        owner.start_line + before.filter(|byte| **byte == b'\n').count()
    };
    let lines_of = |node: &SyntaxNode| {
        let range = node.text_range();
        line_of(usize::from(range.start()))..=line_of(usize::from(range.end()).saturating_sub(1))
    };
    let statements = function.body()?.stmt_list()?.statements();
    let (position, branch) = statements.enumerate().find_map(|(at, statement)| {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::IfExpr(branch) = statement.expr()? else {
            return None;
        };
        let first = *lines_of(branch.syntax()).start();
        let last = *lines_of(branch.condition()?.syntax()).end();
        (first..=last)
            .contains(&probe.location.line)
            .then_some((at, branch))
    })?;
    let lines = lines_of(branch.syntax());
    let added = lines.clone().all(|line| {
        changed
            .added_lines
            .iter()
            .any(|added| added.new_side_line == line)
    });
    if !added || branch.else_branch().is_some() {
        return None;
    }
    let ast::Expr::ReturnExpr(returned) = sole(&branch.then_branch()?)? else {
        return None;
    };
    Some(Guard {
        condition: branch.condition()?,
        owner: function,
        position,
        lines,
        returned: returned.expr()?,
    })
}

/// The `str::parse` shape: the owner's one parameter is a text, the guard
/// takes one literal of it that certainly fails to parse, and the body around
/// the guard is aliases and one tail that maps that failed parse to the
/// guard's error.
fn parse_already_gives(
    guard: &Guard,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
) -> Option<String> {
    let file = index.files().get(&owner.file)?;
    let error = error_of(&guard.returned, owner, index)?;
    // An attribute may compile a line out; a rebound integer name changes
    // what parses.
    if guard
        .owner
        .body()
        .is_none_or(|body| has_attribute(body.syntax()))
        || crate::analysis::classifier::file_may_rebind_primitive_type(&file.source)
        || !scope_is_plain(owner, &file.source)
        || !guard_is_the_only_change(guard, changed, &file.source)
    {
        return None;
    }
    let input = taken_literal(&guard.condition, &guard.owner)?;
    let target = parse_target(&guard.owner, Some(guard.position), &error, owner, index)?;
    // An `include!` in an indexed file may place the owner's file inside a
    // module that rebinds a relied-on name; which file it names is not read.
    let included = index
        .files()
        .values()
        .any(|file| file.source.contains("include!"));
    (certainly_fails(&input, &target) && !included).then_some(input)
}

fn has_attribute(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::POUND)
}

/// Names the proof reads by their usual meaning.
const RELIED_ON: [&str; 16] = [
    "Err", "Ok", "Result", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32",
    "i64", "i128", "isize",
];

/// Whether every relied-on name means in the owner what it usually means:
/// the owner is a top-level item, no top-level glob import or item macro can
/// bring a name in, and nothing in the file defines, binds or imports one.
fn scope_is_plain(owner: &FunctionSummary, source: &str) -> bool {
    let Some(file) = parse_clean_source_file(source).map(|parsed| parsed.tree()) else {
        return false;
    };
    // An attribute on the owner may rewrite it; a type parameter may take a
    // name the error is spelled with.
    if top_level_owner(owner, &file, source).is_none_or(|function| {
        has_attribute(function.syntax()) || function.generic_param_list().is_some()
    }) {
        return false;
    }
    let relied_on = |text: &str| RELIED_ON.contains(&text.trim_start_matches("r#"));
    let opened = file.items().any(|item| match item {
        ast::Item::MacroCall(_) | ast::Item::ExternCrate(_) => true,
        ast::Item::Use(import) => import
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .any(|tree| tree.star_token().is_some()),
        _ => false,
    });
    let taken = file.syntax().descendants().any(|node| {
        if let Some(name) = ast::Name::cast(node.clone()) {
            relied_on(name.text())
        } else if let Some(import) = ast::UseTree::cast(node) {
            import
                .path()
                .and_then(|path| path.segment())
                .is_some_and(|segment| relied_on(&compact(segment.syntax())))
        } else {
            false
        }
    });
    !opened && !taken
}

/// Whether the diff changes nothing else the proof reads: every other changed
/// line of the file lies inside a top-level inline `mod` (a test module),
/// which a top-level owner, converter or helper cannot see without an import.
fn guard_is_the_only_change(guard: &Guard, changed: &ChangedFile, source: &str) -> bool {
    let Some(file) = parse_clean_source_file(source).map(|parsed| parsed.tree()) else {
        return false;
    };
    let line_at = |offset: usize| {
        let before = source.as_bytes().iter().take(offset);
        1 + before.filter(|byte| **byte == b'\n').count()
    };
    let modules: Vec<std::ops::RangeInclusive<usize>> = file
        .items()
        .filter_map(|item| match item {
            ast::Item::Module(module) => {
                // The line of the opening brace is not inside: a line
                // removed just above the module is recorded on it.
                let range = module.item_list()?.syntax().text_range();
                Some(line_at(range.start().into()) + 1..=line_at(range.end().into()))
            }
            _ => None,
        })
        .collect();
    changed
        .added_lines
        .iter()
        .chain(&changed.removed_lines)
        .map(|line| line.new_side_line)
        .all(|line| guard.lines.contains(&line) || modules.iter().any(|m| m.contains(&line)))
}

/// The owner, when it is a plain top-level `fn` item of its file that holds
/// no `fn` item of its own: a nested function of the same name would
/// otherwise pass for it.
fn top_level_owner(
    owner: &FunctionSummary,
    file: &ast::SourceFile,
    source: &str,
) -> Option<ast::Fn> {
    let line_at = |offset: usize| {
        let before = source.as_bytes().iter().take(offset);
        1 + before.filter(|byte| **byte == b'\n').count()
    };
    file.items().find_map(|item| {
        let ast::Item::Fn(function) = item else {
            return None;
        };
        let range = function.syntax().text_range();
        let nested = function
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .count()
            > 1;
        (function.name().is_some_and(|n| n.text() == owner.name)
            && (line_at(range.start().into())..=line_at(range.end().into()))
                .contains(&owner.start_line)
            && !nested)
            .then_some(function)
    })
}

/// The one string the condition `name == "lit"` or `name.is_empty()` takes,
/// when `name` is the function's only parameter and nothing rebinds it.
fn taken_literal(condition: &ast::Expr, function: &ast::Fn) -> Option<String> {
    let parameter = only(function.param_list()?.params())?;
    if !is_text(&parameter.ty()?) {
        return None;
    }
    let name = compact(parameter.pat()?.syntax());
    let rebound = function
        .body()?
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
    if rebound {
        return None;
    }
    let is_parameter = |side: &ast::Expr| compact(side.syntax()) == name;
    match condition {
        ast::Expr::BinExpr(comparison)
            if comparison.op_kind()
                == Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated: false })) =>
        {
            let (left, right) = (comparison.lhs()?, comparison.rhs()?);
            let literal = if is_parameter(&left) {
                right
            } else if is_parameter(&right) {
                left
            } else {
                return None;
            };
            string_literal(&literal)
        }
        ast::Expr::MethodCallExpr(call)
            if method(call).as_deref() == Some("is_empty")
                && call.arg_list()?.args().next().is_none()
                && is_parameter(&call.receiver()?) =>
        {
            Some(String::new())
        }
        _ => None,
    }
}

/// The value of a `"..."` literal that spells it: no escape, no prefix.
fn string_literal(expression: &ast::Expr) -> Option<String> {
    let ast::Expr::Literal(literal) = expression else {
        return None;
    };
    let text = literal.syntax().text().to_string();
    let value = text.strip_prefix('"')?.strip_suffix('"')?;
    (!value.contains('\\')).then(|| value.to_string())
}

/// The node's tokens, literals verbatim: equal tokens in one scope spell one
/// value, and layout is not part of it.
fn tokens(node: &SyntaxNode) -> Vec<String> {
    operand_tokens(&node.text().to_string())
}

/// The integer type the body parses its text parameter to, when a failed
/// parse certainly ends in `Err(error)`. `guard` is the position of the
/// guard to skip; `None` reads a helper, which has no guard.
fn parse_target(
    function: &ast::Fn,
    guard: Option<usize>,
    error: &[String],
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<String> {
    let mut texts: Vec<String> = function
        .param_list()?
        .params()
        .filter_map(|param| {
            is_text(&param.ty()?).then(|| param.pat().map(|pattern| compact(pattern.syntax())))?
        })
        .collect();
    let body = function.body()?.stmt_list()?;
    for (at, statement) in body.statements().enumerate() {
        if Some(at) == guard {
            continue;
        }
        // Only `let name = text;` and `let name = text.trim();`.
        let ast::Stmt::LetStmt(statement) = statement else {
            return None;
        };
        let value = statement.initializer()?;
        let source = match &value {
            ast::Expr::MethodCallExpr(call) if method(call).as_deref() == Some("trim") => {
                call.receiver()?
            }
            _ => value,
        };
        if statement.let_else().is_some() || !texts.contains(&compact(source.syntax())) {
            return None;
        }
        texts.push(compact(statement.pat()?.syntax()));
    }
    // The owner's `Result<T, _>`, which types a parse that reaches it as is.
    let declared = function
        .ret_type()
        .and_then(|ret| ret.ty())
        .map(|ty| compact(ty.syntax()))
        .and_then(|ty| {
            let (ok, rest) = ty.strip_prefix("Result<")?.split_once(',')?;
            (!rest.is_empty()).then(|| ok.to_string())
        });
    tail_target(
        &body.tail_expr()?,
        &texts,
        declared,
        guard.is_some(),
        error,
        owner,
        index,
    )
}

fn tail_target(
    tail: &ast::Expr,
    texts: &[String],
    declared: Option<String>,
    may_call: bool,
    error: &[String],
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<String> {
    let parsed = |expression: ast::Expr, fallback: Option<String>| {
        let ast::Expr::MethodCallExpr(call) = expression else {
            return None;
        };
        if method(&call).as_deref() != Some("parse")
            || call.arg_list()?.args().next().is_some()
            || !texts.contains(&compact(call.receiver()?.syntax()))
        {
            return None;
        }
        let turbofish = call.generic_arg_list().map(|list| {
            compact(list.syntax())
                .trim_start_matches("::<")
                .trim_end_matches('>')
                .to_string()
        });
        turbofish.or(fallback).filter(|target| {
            target.starts_with(['u', 'i'])
                && ["8", "16", "32", "64", "128", "size"].contains(&&target[1..])
        })
    };
    match tail {
        ast::Expr::MethodCallExpr(call) => {
            let converter = only(call.arg_list()?.args())?;
            let converted = match (method(call)?.as_str(), converter) {
                ("map_err", ast::Expr::ClosureExpr(closure)) => closure.body()?.syntax().clone(),
                ("map_err", ast::Expr::PathExpr(path)) => {
                    let converter = file_function(&compact(path.syntax()), owner, index)?;
                    sole(&converter.body()?)?.syntax().clone()
                }
                ("or_else", ast::Expr::ClosureExpr(closure)) => {
                    let value = error_of(&closure.body()?, owner, index)?;
                    return (value == error)
                        .then(|| parsed(call.receiver()?, declared))
                        .flatten();
                }
                _ => return None,
            };
            (tokens(&converted) == error)
                .then(|| parsed(call.receiver()?, declared))
                .flatten()
        }
        ast::Expr::MatchExpr(matched) => {
            // The return type types the parse only through an arm that
            // hands the parsed value on as it is: `Ok(v) => Ok(v)`. A
            // literal pattern (`Ok(0) => Ok(0)`) leaves the type open.
            let mut passes_ok_through = true;
            let mut passed_on = false;
            for arm in matched.match_arm_list()?.arms() {
                let pattern = arm.pat()?;
                let value = arm.expr()?;
                // A guard on an arm the failed parse may reach runs code of
                // its own.
                if !ok_only(&pattern) && arm.guard().is_some() {
                    return None;
                }
                if ok_only(&pattern) {
                    let binding = compact(pattern.syntax())
                        .strip_prefix("Ok(")
                        .and_then(|rest| rest.strip_suffix(')'))
                        .filter(|name| {
                            name.chars().all(|c| c.is_alphanumeric() || c == '_')
                                && name.starts_with(|c: char| c.is_lowercase() || c == '_')
                                && *name != "_"
                        })
                        .map(str::to_string);
                    let passes = binding
                        .is_some_and(|name| compact(value.syntax()) == format!("Ok({name})"));
                    passes_ok_through &= passes;
                    passed_on |= passes;
                } else if error_of(&value, owner, index).as_deref() != Some(error) {
                    // This arm may match the failed parse and gives another
                    // value.
                    return None;
                }
            }
            parsed(
                matched.expr()?,
                declared.filter(|_| passes_ok_through && passed_on),
            )
        }
        ast::Expr::CallExpr(call) if may_call => {
            let ast::Expr::PathExpr(path) = call.expr()? else {
                return None;
            };
            let argument = only(call.arg_list()?.args())?;
            if !texts.contains(&compact(argument.syntax())) {
                return None;
            }
            let helper = file_function(&compact(path.syntax()), owner, index)?;
            parse_target(&helper, None, error, owner, index)
        }
        _ => None,
    }
}

/// Every alternative of the pattern is `Ok(..)`, so no `Err` reaches the arm.
fn ok_only(pattern: &ast::Pat) -> bool {
    match pattern {
        ast::Pat::OrPat(either) => either.pats().all(|alternative| ok_only(&alternative)),
        _ => compact(pattern.syntax()).starts_with("Ok("),
    }
}

/// A shared reference to `str`, by the whole type name. Its inherent `parse`,
/// `trim` and `is_empty` win over any trait method; on a `String` a trait
/// method of the same name would win, so a `String` is not read.
fn is_text(ty: &ast::Type) -> bool {
    match ty {
        ast::Type::RefType(reference) => {
            reference.mut_token().is_none()
                && reference
                    .ty()
                    .is_some_and(|inner| compact(inner.syntax()) == "str")
        }
        _ => false,
    }
}

/// The function `name` means inside `owner`, when it can mean only one: the
/// owner is a top-level item, the file defines one function of the name
/// anywhere, it is a plain top-level item, and no binding or import takes the
/// name.
fn file_function(name: &str, owner: &FunctionSummary, index: &RustIndex) -> Option<ast::Fn> {
    let source = &index.files().get(&owner.file)?.source;
    let file = parse_clean_source_file(source)?.tree();
    let top_level = |wanted: &str| {
        let named: Vec<ast::Fn> = file
            .items()
            .filter_map(|item| match item {
                ast::Item::Fn(function) => Some(function),
                _ => None,
            })
            .filter(|function| function.name().is_some_and(|n| n.text() == wanted))
            .collect();
        named.into_iter()
    };
    top_level_owner(owner, &file, source)?;
    let taken = file.syntax().descendants().any(|node| {
        if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            pattern.name().is_some_and(|n| n.text() == name)
        } else if let Some(import) = ast::UseTree::cast(node) {
            let renamed = import.rename().and_then(|rename| rename.name());
            let imported = import.path().and_then(|path| path.segment());
            renamed.is_some_and(|n| n.text() == name)
                || imported.is_some_and(|segment| compact(segment.syntax()) == name)
        } else {
            false
        }
    });
    let definitions = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.name().is_some_and(|n| n.text() == name))
        .count();
    let function = only(top_level(name))?;
    // A type parameter may take a name the error is spelled with.
    (!taken
        && definitions == 1
        && !has_attribute(function.syntax())
        && function.generic_param_list().is_none())
    .then_some(function)
}

/// `X` of `Err(X)`, `return Err(X)` or a block holding only that, when `X` is
/// a declared variant of a workspace enum, bare or over one or more literals:
/// a value that equal tokens spell equally. An associated function or
/// constant may give another value on each call, so it is not read.
fn error_of(
    expression: &ast::Expr,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<Vec<String>> {
    let expression = match expression {
        ast::Expr::BlockExpr(block) => sole(block)?,
        ast::Expr::ReturnExpr(returned) => returned.expr()?,
        other => other.clone(),
    };
    let argument = constructor_argument(&expression, "Err")?;
    let path = match &argument {
        ast::Expr::PathExpr(path) => path.clone(),
        ast::Expr::CallExpr(call) => {
            let literal = |argument: ast::Expr| matches!(argument, ast::Expr::Literal(_));
            if !call.arg_list()?.args().all(literal) {
                return None;
            }
            match call.expr()? {
                ast::Expr::PathExpr(path) => path,
                _ => return None,
            }
        }
        _ => return None,
    };
    owner_builds_declared_error_variant(&compact(path.syntax()), owner, index)
        .then(|| tokens(argument.syntax()))
}

/// `X` of a call written `head(X)`.
fn constructor_argument(expression: &ast::Expr, head: &str) -> Option<ast::Expr> {
    let ast::Expr::CallExpr(call) = expression else {
        return None;
    };
    (compact(call.expr()?.syntax()) == head).then(|| only(call.arg_list()?.args()))?
}

/// Whether `input` certainly fails to parse as the integer type `target`:
/// empty, a `-` sign on an unsigned type, or a character that is no digit or
/// sign. Whitespace, `+` and overflow are not judged.
fn certainly_fails(input: &str, target: &str) -> bool {
    if input.chars().any(|c| c.is_whitespace() || c == '+') {
        return false;
    }
    input.is_empty()
        || (target.starts_with('u') && input.starts_with('-'))
        || input.chars().any(|c| !c.is_ascii_digit() && c != '-')
}

/// The expression of a block that holds nothing else.
fn sole(block: &ast::BlockExpr) -> Option<ast::Expr> {
    let list = block.stmt_list()?;
    let mut statements = list.statements();
    match (statements.next(), list.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(statement)), None) if statements.next().is_none() => {
            statement.expr()
        }
        (None, tail) => tail,
        _ => None,
    }
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

fn method(call: &ast::MethodCallExpr) -> Option<String> {
    call.name_ref().map(|name| name.text().to_string())
}

fn compact(node: &SyntaxNode) -> String {
    node.text()
        .to_string()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}
