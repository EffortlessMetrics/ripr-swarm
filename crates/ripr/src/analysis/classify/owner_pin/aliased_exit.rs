//! #20552: whether an exit written `Err(Type::DEF)` or `Err(Type::custom(..))`
//! may build the variant an added early `return Err(Type::Variant);` returns.
//!
//! The early error-variant gate compares exits by spelling, so an associated
//! constant or function of the enum reads as a sibling variant. This module
//! reads what such a name can build from its declarations: a constant's value
//! or a function's body names variants of the enum, directly or through further
//! associated items. The answer only decides whether the token credit of an
//! added early `Err` also needs the owner pin; it never grants credit.

mod skipped;

use std::collections::BTreeSet;

use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

use super::{
    body_block_open, declares_type, final_statement, local_type_equality,
    mask_comments_and_strings, matching_close, top_level_tail_starts, whole_word_offsets,
};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::RelationReason;

/// Whether one of the names `siblings` of the enum `qualifier` can build the
/// variant that `changed` builds, at an exit no asserted input is seen to skip.
/// A name whose declaration is not found, or names no variant, may build any.
/// `false` when no indexed file declares `qualifier` with variants: nothing
/// then tells a variant from a constant.
///
/// An assertion on the error whose literal arguments fail the guard of every
/// such exit (`parse("-1")` beside `if s.is_empty() { return Err(E::DEF); }`)
/// notices the added exit, so it keeps the earlier reading.
pub(super) fn siblings_may_build(
    owner: &FunctionSummary,
    qualifier: &str,
    changed: &str,
    siblings: &[String],
    tests: &[(&TestSummary, RelationReason)],
    index: &RustIndex,
) -> bool {
    let variants: BTreeSet<String> = index
        .files()
        .values()
        .filter(|facts| {
            facts.source.contains(qualifier)
                && declares_type(&mask_comments_and_strings(&facts.source), qualifier)
        })
        .filter_map(|facts| local_type_equality(&facts.source, qualifier))
        .flat_map(|facts| facts.variants)
        .collect();
    if variants.is_empty() {
        return false;
    }
    let built = |name: &str| variants_built_by(qualifier, name, &variants, index);
    // Two declared variants differ by name, which the gate has compared.
    if std::iter::once(changed)
        .chain(siblings.iter().map(String::as_str))
        .all(|name| variants.contains(name))
    {
        return false;
    }
    let changed_builds = built(changed);
    let shared: Vec<&str> = siblings
        .iter()
        .map(String::as_str)
        .filter(|name| match (&changed_builds, built(name)) {
            (Some(changed), Some(built)) => !built.is_disjoint(changed),
            _ => true,
        })
        .collect();
    !shared.is_empty()
        && !tests.iter().any(|(test, _)| {
            skipped::input_skips_every_exit(owner, qualifier, changed, &shared, test, index)
        })
}

/// The variants `qualifier::name` can build: itself when it is one, else every
/// variant that the associated items of that name mention. `None` when no
/// declaration is found or none of them mentions a variant.
fn variants_built_by(
    qualifier: &str,
    name: &str,
    variants: &BTreeSet<String>,
    index: &RustIndex,
) -> Option<BTreeSet<String>> {
    let mut built = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![name.to_string()];
    while let Some(name) = pending.pop() {
        if variants.contains(&name) {
            built.insert(name);
            continue;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        for facts in index.files().values() {
            if facts.source.contains(&name)
                && let Some(parse) = parse_clean_source_file(&facts.source)
            {
                for item in associated_items(parse.tree().syntax(), qualifier, &name) {
                    pending.extend(mentions(&item, qualifier).map(|(_, name)| name));
                    pending.extend(called_function_mentions(&item, qualifier, index));
                }
            }
        }
    }
    (!built.is_empty()).then_some(built)
}

/// The value of each constant and the body of each function named `name` in an
/// `impl` for `qualifier`.
fn associated_items(root: &SyntaxNode, qualifier: &str, name: &str) -> Vec<SyntaxNode> {
    let named = |item: Option<ast::Name>| item.is_some_and(|item| item.text() == name);
    root.descendants()
        .filter_map(ast::Impl::cast)
        .filter(|item| {
            item.self_ty().is_some_and(|ty| {
                let text = ty.syntax().text().to_string();
                let path = text.split('<').next().unwrap_or_default();
                path.rsplit("::").next().unwrap_or(path).trim() == qualifier
            })
        })
        .filter_map(|item| item.assoc_item_list())
        .flat_map(|list| list.assoc_items())
        .filter_map(|item| match item {
            ast::AssocItem::Const(item) if named(item.name()) => {
                item.body().map(|body| body.syntax().clone())
            }
            ast::AssocItem::Fn(item) if named(item.name()) => {
                item.body().map(|body| body.syntax().clone())
            }
            _ => None,
        })
        .collect()
}

/// The value of the one `const name: T = value;` in `source`, read from its own
/// text: the file may be large, and this is asked for each test.
fn constant_value(source: &str, name: &str) -> Option<ast::Expr> {
    let head = format!("const {name}:");
    let mut declared = source.match_indices(&head);
    let (Some((at, _)), None) = (declared.next(), declared.next()) else {
        return None;
    };
    let line = source[..at].rfind('\n').map_or(0, |end| end + 1);
    let before = source[line..at].trim();
    if !(before.is_empty() || before.starts_with("pub")) {
        return None;
    }
    let end = at + source[at..].find(';')? + 1;
    parse_clean_source_file(&source[at..end])?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Const::cast)?
        .body()
}

/// `body` with each exit `Err(REST)` through a constant of `source`
/// (`const REST: E = E::Other;`) written as the path the constant holds, so the
/// gate compares that path. `None` when no exit is written so.
pub(super) fn with_constant_errors_spelled(body: &str, source: &str) -> Option<String> {
    let masked = mask_comments_and_strings(body);
    let mut spelled = String::with_capacity(body.len());
    let mut copied = 0;
    for at in whole_word_offsets(&masked, "Err") {
        let open = at + "Err".len();
        let Some(close) = matching_close(&masked, open, b'(', b')') else {
            continue;
        };
        let name = body[open + 1..close].trim();
        let is_constant = name.starts_with(|ch: char| ch.is_ascii_uppercase())
            && name
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
        if !is_constant {
            continue;
        }
        let Some(value) = constant_value(source, name)
            .filter(|value| matches!(value, ast::Expr::PathExpr(_)))
            .map(|value| value.syntax().text().to_string())
            .filter(|value| value.contains("::"))
        else {
            continue;
        };
        spelled.push_str(&body[copied..=open]);
        spelled.push_str(&value);
        copied = close;
    }
    (copied > 0).then(|| {
        spelled.push_str(&body[copied..]);
        spelled
    })
}

/// Every path written `qualifier::name` or `Self::name` under `item`, with
/// its `name`.
fn mentions(item: &SyntaxNode, qualifier: &str) -> impl Iterator<Item = (SyntaxNode, String)> {
    item.descendants()
        .filter_map(ast::Path::cast)
        .filter(move |path| {
            path.qualifier()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|owner| owner.text() == qualifier || owner.text() == "Self")
        })
        .filter_map(|path| {
            let name = path.segment()?.name_ref()?.text().to_string();
            Some((path.syntax().clone(), name))
        })
}

/// The `qualifier::name` names in the functions `item` calls by a bare name
/// (`fn free() -> E { build() }`).
fn called_function_mentions(item: &SyntaxNode, qualifier: &str, index: &RustIndex) -> Vec<String> {
    let mut names = Vec::new();
    for callee in item
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter_map(|call| call.expr())
    {
        let callee = callee.syntax().text().to_string();
        for function in index.functions().iter().filter(|item| item.name == callee) {
            if let Some(parse) = parse_clean_source_file(&function.body) {
                names.extend(mentions(parse.tree().syntax(), qualifier).map(|(_, name)| name));
            }
        }
    }
    names
}

/// `body` with a last statement that only panics (`panic!(..)`, `todo!()`,
/// `unimplemented!()`, `unreachable!(..)`) written as `Ok(())`: neither builds
/// an `Err`, and the exit gates know the second spelling. Line numbers stay.
/// `None` when the body ends any other way.
pub(super) fn with_panicking_tail_as_ok(body: &str) -> Option<String> {
    let masked = mask_comments_and_strings(body);
    let open = body_block_open(&masked)?;
    let close = matching_close(&masked, open, b'{', b'}')?;
    let inner = &masked[open + 1..close];
    let (after_semicolon, after_brace) = top_level_tail_starts(inner);
    let (start, end) = if inner[after_semicolon..].trim().is_empty() {
        final_statement(inner, after_semicolon)?
    } else {
        (after_semicolon.max(after_brace), inner.len())
    };
    let tail = inner[start..end].trim();
    let arguments = ["panic", "todo", "unimplemented", "unreachable"]
        .into_iter()
        .find_map(|name| tail.strip_prefix(name)?.strip_prefix('!'))?
        .trim_start();
    if matching_close(arguments, 0, b'(', b')')? + 1 != arguments.len()
        || !whole_word_offsets(arguments, "return").is_empty()
        || arguments.contains('?')
    {
        return None;
    }
    let lines = "\n".repeat(body[open + 1 + start..close].matches('\n').count());
    Some(format!(
        "{}\nOk(()){}{}",
        &body[..open + 1 + start],
        lines.strip_prefix('\n').unwrap_or_default(),
        &body[close..]
    ))
}
