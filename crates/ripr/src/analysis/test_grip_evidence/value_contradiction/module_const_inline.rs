//! #17347: read a module-level integer `const` an owner's body names as the
//! literal it holds, so the equality-invisibility fold can evaluate
//! `(BASE_MS * 2u64.pow(attempt)).min(5_000)` against `BASE_MS * 2u64.pow(attempt)`.
//!
//! The fold sees only the owner's own text, so a bare `BASE_MS` leaves both
//! versions unevaluable and the change keeps its `exposed` reading even when
//! every asserted input gives the same value on both. Inlining can only make
//! the fold read more; it is invisibility-only evidence, so a wrong inline
//! could withhold credit wrongly but the refusals below keep it to the one
//! binding the bare name provably names:
//!
//! - the const is a direct item of the file (not in an inline `mod`, impl or
//!   fn), carries no attribute (no `#[cfg]`), has a primitive integer type
//!   and a plain non-negative decimal literal of that type (or no suffix);
//! - no other `const` or `static` in the file has the name;
//! - the owner is the only `fn` of its name in the file and a direct item of
//!   it, so its body resolves the name at file scope;
//! - the owner body binds the name nowhere (`let`, parameter, closure, item)
//!   and every written occurrence is a plain one-segment path expression, so
//!   a field, macro argument, call or qualified path refuses the whole read;
//! - no line the diff adds or removes in the file falls on or next to the
//!   const's declaration, so the head-side literal is also the base-side
//!   value (a retuned `const BASE_MS` beside a removed clamp is a visible
//!   change, not an invisible one), and the caller passes the diff's lines
//!   only when it has the diff;
//! - the owner declares no const generic parameter of the name;
//! - the const's declared type is the owner's declared return type: the fold
//!   evaluates every integer in the owner's return range, so a narrower const
//!   receiver (`const BASE: u8` with `BASE.saturating_add(10)` in a `u32`
//!   owner) would saturate or wrap at the wrong width.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::{parse_clean_source_file, parse_clean_source_file_memoized};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasAttrs, HasGenericArgs, HasModuleItem, HasName},
};
use std::collections::BTreeMap;

/// The owner and its `before`/`after` texts with every module integer const
/// the owner body names replaced by its literal, or `None` when the body
/// names no such const or any refusal above applies.
pub(super) fn inline_module_integer_constants<'s>(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    file_source: impl FnOnce() -> Option<&'s str>,
    changed_new_lines: &[usize],
) -> Option<(FunctionSummary, String, String)> {
    let body = owner.body.as_str();
    let masked_body = mask_comments_and_strings(body);
    let named = screaming_identifiers(&masked_body);
    if named.is_empty() {
        return None;
    }
    // The owner file is read only once its body names a candidate const: the
    // index read is traced and budgeted per probe (check_work_budget).
    let file_source = file_source()?;
    let file = parse_clean_source_file_memoized(file_source)?;
    let file = file.tree();
    let constants = top_level_integer_constants(&file, file_source);
    // A const whose declaration the diff touches may hold a different
    // literal on the base side, so the whole read is refused.
    if constants.iter().any(|(name, (_, _, (first, last)))| {
        named.iter().any(|written| written == name)
            && changed_new_lines
                .iter()
                .any(|line| *line + 1 >= *first && *line <= last + 1)
    }) {
        return None;
    }
    let wanted: Vec<(&String, &String)> = constants
        .iter()
        .filter(|(name, _)| named.iter().any(|written| written == *name))
        .map(|(name, (literal, _, _))| (name, literal))
        .collect();
    if wanted.is_empty() || !owner_is_unique_top_level_fn(&file, &owner.name) {
        return None;
    }
    let return_type = owner_return_type(&file, &owner.name)?;
    if wanted
        .iter()
        .any(|(name, _)| constants.get(*name).map(|(_, ty, _)| ty) != Some(&return_type))
    {
        return None;
    }
    if wanted
        .iter()
        .any(|(name, _)| owner_declares_const_param(&file, &owner.name, name))
    {
        return None;
    }
    let unique = |name: &str| {
        file.syntax()
            .descendants()
            .filter(|node| {
                ast::Const::cast(node.clone())
                    .is_some_and(|item| item.name().is_some_and(|declared| declared.text() == name))
                    || ast::Static::cast(node.clone()).is_some_and(|item| {
                        item.name().is_some_and(|declared| declared.text() == name)
                    })
            })
            .count()
            == 1
    };
    let wanted: Vec<(&String, &String)> = wanted
        .into_iter()
        .filter(|(name, _)| unique(name))
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let owner_parse = parse_clean_source_file(body)?;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for (name, literal) in &wanted {
        let written = word_offsets(&masked_body, name).len();
        let mut paths = 0usize;
        for node in owner_parse.tree().syntax().descendants() {
            if let Some(binding) = ast::IdentPat::cast(node.clone())
                && binding.name().is_some_and(|bound| bound.text() == **name)
            {
                return None;
            }
            if ast::ConstParam::cast(node.clone())
                .and_then(|param| param.name())
                .is_some_and(|bound| bound.text() == **name)
            {
                return None;
            }
            if ast::Const::cast(node.clone())
                .and_then(|item| item.name())
                .is_some_and(|bound| bound.text() == **name)
                || ast::Static::cast(node.clone())
                    .and_then(|item| item.name())
                    .is_some_and(|bound| bound.text() == **name)
            {
                return None;
            }
            let Some(path_expr) = ast::PathExpr::cast(node) else {
                continue;
            };
            let Some(path) = path_expr.path() else {
                continue;
            };
            if path.qualifier().is_some() {
                continue;
            }
            let Some(segment) = path.segment() else {
                continue;
            };
            if segment.name_ref().is_none_or(|text| text.text() != **name) {
                continue;
            }
            if segment.generic_arg_list().is_some() {
                return None;
            }
            let range = path_expr.syntax().text_range();
            replacements.push((
                usize::from(range.start()),
                usize::from(range.end()),
                (*literal).clone(),
            ));
            paths += 1;
        }
        // A field, call, macro argument or qualified path also writes the name.
        if paths != written {
            return None;
        }
    }
    replacements.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut inlined = body.to_string();
    for (start, end, literal) in &replacements {
        inlined.replace_range(*start..*end, literal);
    }
    let mut before = before.to_string();
    let mut after = after.to_string();
    for (name, literal) in &wanted {
        before = replace_words(&before, name, literal)?;
        after = replace_words(&after, name, literal)?;
    }
    Some((
        FunctionSummary {
            body: inlined.into(),
            ..owner.clone()
        },
        before,
        after,
    ))
}

/// #19793: `old_owner`, the text of `owner` before the diff, with the same
/// consts read as their literals. A text that names no const is returned as
/// written; `None` when it names one the reading above refuses.
pub(super) fn inline_in_old_owner<'s>(
    owner: &FunctionSummary,
    old_owner: &str,
    file_source: impl FnOnce() -> Option<&'s str>,
    changed_new_lines: &[usize],
) -> Option<String> {
    if screaming_identifiers(&mask_comments_and_strings(old_owner)).is_empty() {
        return Some(old_owner.to_string());
    }
    let old = FunctionSummary {
        body: old_owner.to_string().into(),
        ..owner.clone()
    };
    let (inlined, _, _) =
        inline_module_integer_constants(&old, "", "", file_source, changed_new_lines)?;
    Some(inlined.body.as_str().to_string())
}

/// Direct-item `const NAME: <int> = <int literal>;` bindings, as the literal
/// text with the declared type as its suffix, the declared type, and the
/// 1-based first and last line of the declaration in `source`.
fn top_level_integer_constants(
    file: &ast::SourceFile,
    source: &str,
) -> BTreeMap<String, (String, String, (usize, usize))> {
    let mut out = BTreeMap::new();
    for item in file.items() {
        let ast::Item::Const(item) = item else {
            continue;
        };
        if item.attrs().next().is_some() {
            continue;
        }
        let (Some(name), Some(ty), Some(ast::Expr::Literal(literal))) =
            (item.name(), item.ty(), item.body())
        else {
            continue;
        };
        let ty = ty.syntax().text().to_string();
        let ty = ty.trim();
        if !is_primitive_integer(ty) {
            continue;
        }
        let text = literal.syntax().text().to_string();
        let digits = text.strip_suffix(ty).unwrap_or(&text);
        let well_formed = digits.starts_with(|ch: char| ch.is_ascii_digit())
            && !digits.ends_with('_')
            && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_');
        if !well_formed {
            continue;
        }
        let digits: String = digits.chars().filter(|ch| *ch != '_').collect();
        let range = item.syntax().text_range();
        let line_of = |offset: usize| {
            source
                .get(..offset)
                .map_or(0, |prefix| prefix.matches('\n').count())
                + 1
        };
        let lines = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        out.insert(
            name.text().to_string(),
            (format!("{digits}{ty}"), ty.to_string(), lines),
        );
    }
    out
}

/// The declared return type text of the file's top-level `fn` named `name`,
/// or `None` when it declares none.
fn owner_return_type(file: &ast::SourceFile, name: &str) -> Option<String> {
    file.items().find_map(|item| {
        let ast::Item::Fn(function) = item else {
            return None;
        };
        if function.name()?.text() != name {
            return None;
        }
        let ty = function.ret_type()?.ty()?;
        Some(ty.syntax().text().to_string().trim().to_string())
    })
}

fn owner_is_unique_top_level_fn(file: &ast::SourceFile, name: &str) -> bool {
    let named = |function: &ast::Fn| {
        function
            .name()
            .is_some_and(|declared| declared.text() == name)
    };
    let anywhere = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(named)
        .count();
    let top_level = file
        .items()
        .filter_map(|item| match item {
            ast::Item::Fn(function) => Some(function),
            _ => None,
        })
        .filter(named)
        .count();
    anywhere == 1 && top_level == 1
}

/// Whether the owner `fn` declares a const generic parameter `name`
/// (`fn f<const N: u64>()`), which the body's bare `N` names instead.
fn owner_declares_const_param(file: &ast::SourceFile, owner: &str, name: &str) -> bool {
    file.items().any(|item| {
        let ast::Item::Fn(function) = item else {
            return false;
        };
        function
            .name()
            .is_some_and(|declared| declared.text() == owner)
            && function.syntax().descendants().any(|node| {
                ast::ConstParam::cast(node)
                    .and_then(|param| param.name())
                    .is_some_and(|bound| bound.text() == name)
            })
    })
}

fn is_primitive_integer(ty: &str) -> bool {
    matches!(
        ty,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    )
}

fn is_word_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

/// Identifiers written in `masked` that are all upper case (const style).
pub(super) fn screaming_identifiers(masked: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in masked.chars().chain(std::iter::once(' ')) {
        if is_word_char(ch) {
            word.push(ch);
            continue;
        }
        if word.len() >= 2
            && word.starts_with(|first: char| first.is_ascii_uppercase())
            && word
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && !out.contains(&word)
        {
            out.push(word.clone());
        }
        word.clear();
    }
    out
}

/// Byte offsets of whole-word occurrences of `name` in `text`.
fn word_offsets(text: &str, name: &str) -> Vec<usize> {
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(|at| {
            let before = text[..*at].chars().next_back();
            let after = text[at + name.len()..].chars().next();
            !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
        })
        .collect()
}

/// `text` with each whole-word `name` replaced by `literal`; `None` when an
/// occurrence is a field, method, path segment, call or macro name.
pub(super) fn replace_words(text: &str, name: &str, literal: &str) -> Option<String> {
    let offsets = word_offsets(&mask_comments_and_strings(text), name);
    let mut out = text.to_string();
    for at in offsets.iter().rev() {
        let before = text[..*at].trim_end();
        let after = text[at + name.len()..].trim_start();
        if before.ends_with('.')
            || before.ends_with("::")
            || after.starts_with("::")
            || after.starts_with('(')
            || after.starts_with('!')
        {
            return None;
        }
        out.replace_range(*at..at + name.len(), literal);
    }
    Some(out)
}
