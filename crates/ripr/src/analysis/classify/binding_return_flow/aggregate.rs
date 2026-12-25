//! What a struct-literal tail and a table passed by the test need from the
//! owner's file (#17825): the struct's declaration, proof that a name means
//! the same item at the test as at the owner, and whether the test sits
//! where the file's own items are in scope.
//!
//! Every reader here is textual and fail-closed: a shape it does not
//! recognize yields `None` or "redeclared", and the caller keeps the
//! finding's earlier reading.

use super::super::const_flow::expr::{Ty, parse_field_type};
use super::super::const_flow::module_scopes;
use super::contains_ident;
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::mask_rust_comments_and_strings;

/// Keywords that introduce an item whose first identifier is its name.
const NAMED_ITEMS: [&str; 8] = [
    "fn ",
    "struct ",
    "enum ",
    "mod ",
    "type ",
    "union ",
    "trait ",
    "macro_rules! ",
];

fn strip_visibility(line: &str) -> &str {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix("pub") else {
        return trimmed;
    };
    if let Some(scoped) = rest.strip_prefix('(') {
        return scoped
            .split_once(')')
            .map_or(trimmed, |(_, rest)| rest.trim_start());
    }
    if rest.starts_with(char::is_whitespace) {
        rest.trim_start()
    } else {
        trimmed
    }
}

fn first_ident(text: &str) -> &str {
    let end = text
        .find(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
        .unwrap_or(text.len());
    text.get(..end).unwrap_or_default()
}

/// Whether any line of the masked file other than `declaration_line` could
/// give `name` another meaning: an item of that name at any depth, or a
/// `use` that mentions it. A `let`, parameter or closure binding cannot
/// shadow a constant, static or struct, so those are not looked for.
pub(super) fn name_redeclared(masked_source: &str, name: &str, declaration_line: usize) -> bool {
    let mut in_use = false;
    for (at, line) in masked_source.lines().enumerate() {
        let item = strip_visibility(line);
        if in_use || item.starts_with("use ") {
            if contains_ident(line, name) {
                return true;
            }
            in_use = !line.contains(';');
            continue;
        }
        if at + 1 == declaration_line {
            continue;
        }
        let item = item.strip_prefix("unsafe ").unwrap_or(item);
        if let Some(rest) = item
            .strip_prefix("const ")
            .or_else(|| item.strip_prefix("static "))
        {
            let head = rest.split([':', '=']).next().unwrap_or(rest);
            if contains_ident(head, name) {
                return true;
            }
        }
        if NAMED_ITEMS
            .iter()
            .filter_map(|keyword| item.strip_prefix(keyword))
            .any(|rest| first_ident(rest.trim_start()) == name)
        {
            return true;
        }
    }
    false
}

/// Whether a test starting at `test_line` names the file's top-level items
/// directly: it sits at the top level, or in a module directly under it that
/// holds `use super::*;`. A local item or an explicit import of the same
/// name is the caller's [`name_redeclared`] check.
pub(super) fn test_reads_file_items(source: &str, test_line: usize) -> bool {
    let scopes = module_scopes(source);
    let Some(modules) = scopes.modules_at(test_line) else {
        return false;
    };
    match modules.as_slice() {
        [] => true,
        [_] => mask_rust_comments_and_strings(source)
            .lines()
            .enumerate()
            .any(|(at, line)| {
                line.trim() == "use super::*;"
                    && scopes.modules_at(at + 1).as_ref() == Some(&modules)
            }),
        _ => false,
    }
}

/// The fields of the file's one top-level `struct NAME { .. }`, in
/// declaration order, when comparing two values with `==` is field-by-field
/// equality this evaluator can compute: the struct carries a plain
/// `#[derive(.. PartialEq ..)]`, has no generics, and every field is an
/// integer, `bool` or `&str`. `None` when the diff touches the declaration,
/// the name is declared or imported anywhere else, or `PartialEq` itself is
/// imported under that name.
pub(super) fn struct_declaration(
    source: &str,
    name: &str,
    changed: &ChangedFile,
) -> Option<Vec<(String, Ty)>> {
    let masked = mask_rust_comments_and_strings(source);
    let masked_lines: Vec<&str> = masked.lines().collect();
    let is_declaration = |line: &str| {
        strip_visibility(line)
            .strip_prefix("struct ")
            .is_some_and(|rest| first_ident(rest.trim_start()) == name)
    };
    let mut declarations = masked_lines
        .iter()
        .enumerate()
        .filter(|(_, line)| is_declaration(line));
    let (start, head) = declarations.next()?;
    if declarations.next().is_some()
        || head.starts_with(char::is_whitespace)
        || name_redeclared(&masked, name, start + 1)
    {
        return None;
    }
    if masked_lines
        .iter()
        .any(|line| strip_visibility(line).starts_with("use ") && contains_ident(line, "PartialEq"))
    {
        return None;
    }
    // `struct NAME {`: generics, a tuple struct and a `where` clause are not read.
    let after_name = strip_visibility(head)
        .strip_prefix("struct ")?
        .trim_start()
        .strip_prefix(name)?
        .trim_start();
    let mut body = after_name.strip_prefix('{')?.to_string();
    let mut end = start;
    while !body.contains('}') {
        end += 1;
        body.push(' ');
        body.push_str(masked_lines.get(end)?);
    }
    let (body, rest) = body.split_once('}')?;
    // A field attribute or nested brace is not a plain field list.
    if !rest.trim().is_empty() || body.contains(['{', '#']) {
        return None;
    }
    // The attributes directly above the declaration, read from the source
    // text: one of them must derive `PartialEq`.
    let source_lines: Vec<&str> = source.lines().collect();
    let mut first = start;
    let mut derives_partial_eq = false;
    while let Some(above) = first.checked_sub(1) {
        let text = source_lines.get(above)?.trim();
        if !(text.starts_with("#[") || text.starts_with("//")) {
            break;
        }
        if text.starts_with("#[derive(") && contains_ident(masked_lines.get(above)?, "PartialEq") {
            derives_partial_eq = true;
        }
        first = above;
    }
    if !derives_partial_eq {
        return None;
    }
    let declaration_lines = first + 1..=end + 1;
    if changed
        .added_lines
        .iter()
        .any(|line| declaration_lines.contains(&line.line))
        || changed
            .removed_lines
            .iter()
            .any(|line| declaration_lines.contains(&line.new_side_line))
    {
        return None;
    }
    let mut fields = Vec::new();
    for field in body.split(',') {
        let field = strip_visibility(field);
        if field.is_empty() {
            continue;
        }
        let (field_name, ty) = field.split_once(':')?;
        let field_name = field_name.trim();
        if field_name.is_empty() || first_ident(field_name) != field_name {
            return None;
        }
        let ty = parse_field_type(ty.trim())?;
        if fields.iter().any(|(seen, _)| seen == field_name) {
            return None;
        }
        fields.push((field_name.to_string(), ty));
    }
    (!fields.is_empty()).then_some(fields)
}

#[cfg(test)]
mod tests;
