//! The renaming imports of a test that name exactly one item, and the
//! rewrite that writes their calls as the path they stand for (#14558).
//! Shared by the fact pass (`facts/renamed_import_calls.rs`) and the
//! assertion-context syntax read, which must fingerprint the same text.

use super::name_scope::{NameScope, NameScopes, UseBinding};
use crate::analysis::extract::mask_comments_and_strings;

/// One renaming import credited as the path it names.
pub(crate) struct Alias {
    pub(crate) bound: String,
    /// The imported path, spelled as the `use` spells it.
    pub(crate) path: Vec<String>,
}

/// Cheap necessary condition: some `use` item of the file renames a leaf.
/// Only a statement that opens with `use` (after an optional visibility)
/// counts, so prose and comments that say "use .. as .." do not match. A
/// `use` statement is read to its `;`, so a group import split over lines
/// (`use a::{\n    owner as dt,\n};`) still matches.
pub(crate) fn spells_a_renaming_import(source: &str) -> bool {
    let mut in_use = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let statement = if in_use {
            Some(trimmed)
        } else {
            use_statement_start(trimmed)
        };
        let Some(rest) = statement else {
            continue;
        };
        if rest.contains(" as ") {
            return true;
        }
        in_use = !rest.contains(';');
    }
    false
}

/// The text after a `use` keyword that opens a statement on this line:
/// at the line start (after `pub`, `pub(..)` or an attribute) or after `{`
/// or `;` of a one-line block.
fn use_statement_start(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    for (at, _) in line.match_indices("use ") {
        let before = line[..at].trim_end();
        let opens = before.is_empty()
            || before.ends_with(['{', ';', '}', ']'])
            || before == "pub"
            || (before.starts_with("pub") && before.ends_with(')'));
        // `reuse `, `abuse ` and the like are not the keyword.
        let word_start = at == 0 || !is_ident_char(bytes[at - 1]);
        if opens && word_start {
            return Some(&line[at + "use ".len()..]);
        }
    }
    None
}

/// What the renamed original must look like for an alias to be read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AliasShape {
    /// A function's name: a lower-case or `_` start excludes tuple structs
    /// and variants renamed into call position.
    Function,
    /// A type's name (#19634): an upper-case start.
    Type,
}

/// The renaming imports visible to the test whose alias binds exactly one
/// item: in the test (and the functions around it) or in the module or file
/// holding it.
pub(crate) fn unambiguous_aliases(scopes: &NameScopes) -> Vec<Alias> {
    unambiguous_aliases_of(scopes, AliasShape::Function)
}

/// [`unambiguous_aliases`] for a renamed type (`use demo::C as D;`, #19634).
/// A glob import in any visible scope withholds every alias: a glob may
/// bring a module or type of the path's first segment, or of the alias, into
/// scope ahead of the crate name the path starts with.
pub(crate) fn unambiguous_type_aliases(scopes: &NameScopes) -> Vec<Alias> {
    let globbed = scopes.scopes.iter().any(|scope| !scope.globs.is_empty());
    if globbed {
        return Vec::new();
    }
    unambiguous_aliases_of(scopes, AliasShape::Type)
}

fn unambiguous_aliases_of(scopes: &NameScopes, shape: AliasShape) -> Vec<Alias> {
    let mut visible: Vec<&NameScope> = Vec::new();
    for scope in &scopes.scopes {
        visible.push(scope);
        if !scope.fn_body {
            break;
        }
    }
    // Every scope around the test, for a type alias's crate name (#19634):
    // the path is read as the crate's own, so no scope may rebind its first
    // segment, not only the scopes inside the import's.
    let around: Vec<&NameScope> = scopes.scopes.iter().map(|scope| &**scope).collect();
    let mut aliases = Vec::new();
    for (depth, scope) in visible.iter().enumerate() {
        for import in &scope.imports {
            let UseBinding::Renamed(path) = &import.binding else {
                continue;
            };
            let Some((original, module)) = path.split_last() else {
                continue;
            };
            let bound = import.bound.as_str();
            let shaped = original.chars().next().is_some_and(|first| match shape {
                AliasShape::Function => first == '_' || first.is_lowercase(),
                AliasShape::Type => first.is_uppercase(),
            });
            if import.conditional
                || import.absolute_path.is_some()
                || module.is_empty()
                || !shaped
                || bound == "_"
                || bound.starts_with("r#")
                || path
                    .iter()
                    .any(|segment| segment == "*" || segment.is_empty())
                || !binds_only_through(&visible, bound)
                || first_segment_is_captured(&visible[..depth], module)
                || (shape == AliasShape::Type && first_segment_is_captured(&around, module))
                // A glob in a scope inside the import's own may bind the
                // alias or the path's first segment first.
                || visible[..depth].iter().any(|inner| !inner.globs.is_empty())
            {
                continue;
            }
            aliases.push(Alias {
                bound: bound.to_string(),
                path: path.clone(),
            });
        }
    }
    aliases
}

/// The plain imports visible to the test that name a function its crate
/// root re-exports under another name (#20212): `use demo::cost;` where
/// `demo`'s root holds `pub use price as cost;`. `renamed` maps the imported
/// path to the path of the function it re-exports, or `None`. Each import
/// passes the same scope checks as a renaming import, so the call it binds
/// is rewritten to that path only where the import provably binds it.
pub(crate) fn reexport_aliases(
    scopes: &NameScopes,
    renamed: impl Fn(&[String]) -> Option<Vec<String>>,
) -> Vec<Alias> {
    let mut visible: Vec<&NameScope> = Vec::new();
    for scope in &scopes.scopes {
        visible.push(scope);
        if !scope.fn_body {
            break;
        }
    }
    let mut aliases = Vec::new();
    for (depth, scope) in visible.iter().enumerate() {
        for import in &scope.imports {
            let UseBinding::Path(path) = &import.binding else {
                continue;
            };
            let Some(target) = renamed(path) else {
                continue;
            };
            let bound = import.bound.as_str();
            let Some((_, module)) = target.split_last() else {
                continue;
            };
            if import.conditional
                || import.absolute_path.is_some()
                || module.is_empty()
                || bound.starts_with("r#")
                || path.last().map(String::as_str) != Some(bound)
                || !binds_only_through(&visible, bound)
                || first_segment_is_captured(&visible[..depth], module)
                || visible[..depth].iter().any(|inner| !inner.globs.is_empty())
            {
                continue;
            }
            aliases.push(Alias {
                bound: bound.to_string(),
                path: target,
            });
        }
    }
    aliases
}

/// Whether rewriting the call to the spelled path would let a scope inside
/// the import's own resolve the path's first segment differently. The path
/// is read where the `use` is; the rewritten call sits in the test, which
/// may be nested in function bodies below that scope. A first segment other
/// than `crate`, `self` or `super` is refused when any of those inner
/// scopes defines, imports or may bind it.
fn first_segment_is_captured(inner: &[&NameScope], module: &[String]) -> bool {
    let Some(first) = module.first().map(String::as_str) else {
        return true;
    };
    if matches!(first, "crate" | "self" | "super") {
        return false;
    }
    inner.iter().any(|scope| {
        scope.defines.contains(first)
            || scope.child_modules.contains(first)
            || scope.imports_of(first).next().is_some()
            || scope.local_bindings.contains_key(first)
            || scope.block_binds(first)
    })
}

/// Whether `name` is bound by exactly one `use` leaf in the visible scopes
/// and by nothing else there: no item, module, local binding or block item.
fn binds_only_through(visible: &[&NameScope], name: &str) -> bool {
    let imports: usize = visible
        .iter()
        .map(|scope| scope.imports_of(name).count())
        .sum();
    imports == 1
        && visible.iter().all(|scope| {
            !scope.defines.contains(name)
                && !scope.child_modules.contains(name)
                && !scope.local_bindings.contains_key(name)
                && !scope.block_binds(name)
        })
}

fn is_ident_char(byte: u8) -> bool {
    // A non-ASCII byte belongs to a multi-byte identifier character.
    byte == b'_' || byte.is_ascii_alphanumeric() || byte >= 0x80
}

/// Whether `before` ends in the `fn` keyword, so the name after it is a
/// function being declared, not called.
fn names_a_fn_item(before: &str) -> bool {
    before.strip_suffix("fn").is_some_and(|rest| {
        rest.as_bytes()
            .last()
            .is_none_or(|byte| !is_ident_char(*byte))
    })
}

/// Whether `text` holds a bare call of `alias` that [`rewrite_alias_calls`]
/// would rewrite.
pub(crate) fn spells_a_bare_call_of(text: &str, alias: &Alias) -> bool {
    rewrite_alias_calls(text, std::slice::from_ref(alias)) != text
}

/// Replace each bare call `alias(..)` in `text` with the call of the
/// alias's path. Comments and strings are masked first; a method call, a
/// path segment, a macro and a turbofish are not bare calls.
pub(crate) fn rewrite_alias_calls(text: &str, aliases: &[Alias]) -> String {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for alias in aliases {
        let name = alias.bound.as_str();
        for (start, _) in masked.match_indices(name) {
            let end = start + name.len();
            if start > 0 && is_ident_char(bytes[start - 1]) {
                continue;
            }
            if bytes.get(end).is_some_and(|byte| is_ident_char(*byte)) {
                continue;
            }
            let before = masked[..start].trim_end();
            if before.ends_with('.')
                || before.ends_with("::")
                || before.ends_with("r#")
                || names_a_fn_item(before)
            {
                continue;
            }
            if !masked[end..].trim_start().starts_with('(') {
                continue;
            }
            edits.push((start, end, alias.path.join("::")));
        }
    }
    edits.sort();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end, replacement) in edits {
        if start < at {
            continue;
        }
        out.push_str(&text[at..start]);
        out.push_str(&replacement);
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// The aliases of the function `function`, read from its own scopes. `index`
/// is the file's scope index, built once per file.
pub(crate) fn aliases_of_fn(
    function: &ra_ap_syntax::ast::Fn,
    lines: &super::ra::LineIndex,
    index: &super::name_scope::TreeScopeIndex,
) -> Vec<Alias> {
    unambiguous_aliases(&index.scopes_of_fn(function, lines))
}

#[cfg(test)]
mod tests;
