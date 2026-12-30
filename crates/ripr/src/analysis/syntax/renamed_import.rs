//! The renaming imports of a test that name exactly one item, and the
//! rewrite that writes their calls as the path they stand for (#14558).
//! Shared by the fact pass (`facts/renamed_import_calls.rs`) and the
//! assertion-context syntax read, which must fingerprint the same text.

use super::name_scope::{NameScope, NameScopes, UseBinding};
use crate::analysis::extract::mask_comments_and_strings;
use std::collections::BTreeMap;

/// One renaming import credited as the path it names.
pub(crate) struct Alias {
    pub(crate) bound: String,
    /// The imported path, spelled as the `use` spells it.
    pub(crate) path: Vec<String>,
}

/// The functions the root library re-exports under another name (#20212),
/// under the crate name an integration test imports them by.
#[derive(Clone, Debug)]
pub(crate) struct RootReexports {
    pub(crate) crate_name: String,
    /// Re-exported name to the root function it renames; never empty.
    pub(crate) renames: BTreeMap<String, String>,
}

impl RootReexports {
    /// Cheap necessary condition: `source` spells one of the names.
    pub(crate) fn may_be_named_in(&self, source: &str) -> bool {
        self.renames
            .keys()
            .any(|name| source.contains(name.as_str()))
    }

    /// The path of the function the imported `path` re-exports.
    fn original(&self, path: &[String]) -> Option<Vec<String>> {
        let [crate_name, name] = path else {
            return None;
        };
        if *crate_name != self.crate_name {
            return None;
        }
        let original = self.renames.get(name)?;
        Some(vec![crate_name.clone(), original.clone()])
    }
}

/// Every alias whose calls in `text` are written as the path they stand
/// for. The fact pass and the assertion-context read both take their names
/// from here, so the text one writes is the text the other accepts.
pub(crate) fn test_aliases(
    scopes: &NameScopes,
    reexports: Option<&RootReexports>,
    text: &str,
) -> Vec<Alias> {
    let mut aliases = unambiguous_aliases(scopes);
    if let Some(reexports) = reexports {
        aliases.extend(reexport_aliases(scopes, reexports));
    }
    drop_aliases_macro_input_may_bind(&mut aliases, text);
    aliases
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
fn unambiguous_aliases(scopes: &NameScopes) -> Vec<Alias> {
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
/// `demo`'s root holds `pub use price as cost;`. Each import passes the same
/// scope checks as a renaming import, so the call it binds is rewritten to
/// that path only where the import provably binds it.
fn reexport_aliases(scopes: &NameScopes, reexports: &RootReexports) -> Vec<Alias> {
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
            let Some(target) = reexports.original(path) else {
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

/// Drop every alias a macro input in `text` may bind to something else
/// (#14508). The scope read sees the patterns the parser builds; a macro's
/// input is a token tree, so `assert_eq!((|dt: fn(i32) -> i32| dt(100))(f), 0)`
/// declares a parameter no pattern node shows. Inside a macro input only a
/// call (`dt(..)`), a method or field name and a path segment are known not to
/// bind. Any other mention may be a parameter, a `let`, a match arm, a nested
/// `fn` or an import. A glob import there may bind any name.
fn drop_aliases_macro_input_may_bind(aliases: &mut Vec<Alias>, text: &str) {
    if aliases.is_empty() || !text.contains('!') {
        return;
    }
    let masked = mask_comments_and_strings(text);
    aliases.retain(|alias| !macro_inputs_may_bind(&masked, &alias.bound));
}

/// Whether a macro input in `masked` (comments and strings blanked) may bind
/// `name`; see [`drop_aliases_macro_input_may_bind`].
pub(crate) fn macro_inputs_may_bind(masked: &str, name: &str) -> bool {
    macro_inputs(masked)
        .iter()
        .any(|input| macro_input_may_bind(input, name))
}

/// The delimited input of each outermost macro call in `masked`, and the
/// rules of each `macro_rules! name { .. }` definition there (#19458): an
/// invocation of a body-local macro expands to its rules' tokens, so a
/// `use .. as dt;` in a rule binds `dt` where the macro is invoked.
fn macro_inputs(masked: &str) -> Vec<&str> {
    let bytes = masked.as_bytes();
    let mut inputs = Vec::new();
    let mut at = 0;
    while let Some(found) = masked[at..].find('!') {
        let bang = at + found;
        at = bang + 1;
        let before = masked[..bang].trim_end();
        let named = before.bytes().last().is_some_and(is_ident_char);
        let mut open = at + (masked[at..].len() - masked[at..].trim_start().len());
        if named && defines_macro_rules(before) {
            let name_len = masked[open..]
                .bytes()
                .take_while(|byte| is_ident_char(*byte))
                .count();
            let after_name = open + name_len;
            open =
                after_name + (masked[after_name..].len() - masked[after_name..].trim_start().len());
        }
        if !named || !matches!(bytes.get(open), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let mut depth = 0usize;
        let mut close = masked.len();
        for (offset, byte) in masked[open..].bytes().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        inputs.push(&masked[open + 1..close]);
        at = close;
    }
    inputs
}

/// Whether `before` (the text ahead of a `!`) ends in the `macro_rules`
/// keyword, not in a longer identifier that ends with it.
fn defines_macro_rules(before: &str) -> bool {
    before.strip_suffix("macro_rules").is_some_and(|rest| {
        rest.as_bytes()
            .last()
            .is_none_or(|byte| !is_ident_char(*byte))
    })
}

/// Whether `input` holds a glob import, or mentions `name` other than as a
/// call, a method or field after `.`, a path segment before `::`, a macro's
/// own name, or the first field name of a struct literal (`S { dt: .. }`; no
/// closure parameter follows a `{` directly).
fn macro_input_may_bind(input: &str, name: &str) -> bool {
    let bytes = input.as_bytes();
    let globs = input
        .split(';')
        .filter_map(|statement| statement.rsplit_once("use "))
        .any(|(_, tree)| tree.contains('*'));
    globs
        || input.match_indices(name).any(|(start, _)| {
            let end = start + name.len();
            if (start > 0 && is_ident_char(bytes[start - 1]))
                || bytes.get(end).is_some_and(|byte| is_ident_char(*byte))
            {
                return false;
            }
            let before = input[..start].trim_end();
            let after = input[end..].trim_start();
            let member = before.ends_with('.') && !before.ends_with("..");
            let macro_name = after.starts_with('!') && !after.starts_with("!=");
            let field = before.ends_with('{') && after.starts_with(':');
            let called = after.starts_with('(') && !names_a_fn_item(before);
            !(member || macro_name || field || called || after.starts_with("::"))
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
    reexports: Option<&RootReexports>,
) -> Vec<Alias> {
    use ra_ap_syntax::AstNode;
    test_aliases(
        &index.scopes_of_fn(function, lines),
        reexports,
        &function.syntax().text().to_string(),
    )
}

#[cfg(test)]
mod tests;
