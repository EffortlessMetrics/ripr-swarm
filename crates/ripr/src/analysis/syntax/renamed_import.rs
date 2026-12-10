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

/// Cheap necessary condition: some line of the file reads `use .. as ..`.
pub(crate) fn spells_a_renaming_import(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.contains("use ") && line.contains(" as "))
}

/// The renaming imports visible to the test whose alias binds exactly one
/// item: in the test (and the functions around it) or in the module or file
/// holding it.
pub(crate) fn unambiguous_aliases(scopes: &NameScopes) -> Vec<Alias> {
    let mut visible: Vec<&NameScope> = Vec::new();
    for scope in &scopes.scopes {
        visible.push(scope);
        if !scope.fn_body {
            break;
        }
    }
    let mut aliases = Vec::new();
    for scope in &visible {
        for import in &scope.imports {
            let UseBinding::Renamed(path) = &import.binding else {
                continue;
            };
            let Some((original, module)) = path.split_last() else {
                continue;
            };
            let bound = import.bound.as_str();
            // A function's name: a lower-case or `_` start excludes tuple
            // structs and variants renamed into call position.
            let function_shaped = original
                .chars()
                .next()
                .is_some_and(|first| first == '_' || first.is_lowercase());
            if import.conditional
                || import.absolute_path.is_some()
                || module.is_empty()
                || !function_shaped
                || bound == "_"
                || bound.starts_with("r#")
                || path
                    .iter()
                    .any(|segment| segment == "*" || segment.is_empty())
                || !binds_only_through(&visible, bound)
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
    byte == b'_' || byte.is_ascii_alphanumeric()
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
            if before.ends_with('.') || before.ends_with("::") || before.ends_with("r#") {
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

/// The aliases of the function `function`, read from its own scopes.
pub(crate) fn aliases_of_fn(
    function: &ra_ap_syntax::ast::Fn,
    lines: &super::ra::LineIndex,
) -> Vec<Alias> {
    unambiguous_aliases(&super::name_scope::scopes_of_fn(function, lines))
}
