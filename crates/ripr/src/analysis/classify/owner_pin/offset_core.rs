//! #15274 review: positive evidence that the unchanged core of a payload
//! offset (`Full(self.items.len() + 1)` to `Full(self.items.len())`) is a
//! primitive integer.
//!
//! The offset witness reads `core + <lit>` as built-in arithmetic, so a core
//! whose `+` an overload may define (a workspace `impl Add`, a dependency
//! type, an `impl_op_ex!` macro) must not complete it: a capping overload can
//! return one value for both literals. Rather than look for overloads, the
//! core must be built only from terms whose type the owner's own text
//! establishes: integer literals, parameters declared with a primitive
//! integer type, and `.len()` on a parameter or `self` field declared as a
//! standard collection, a `str` or a slice, joined by `+ - * / %` and
//! parentheses. Anything else, including a constructor such as
//! `Score(..)`, a call, a local or a rebound name, refuses, and so does a type
//! name that a declaration, import, glob or generic parameter in the owner's
//! scope rebinds (`fn add<Vec: Lenny>(n: &Vec)`).

use super::{
    INTEGER_TYPES, mask_comments_and_strings, owner_file_keeps_integer_names, whole_word_offsets,
};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use std::collections::{BTreeMap, BTreeSet};

/// Standard collections whose inherent `len()` returns `usize`.
const COLLECTIONS: &[&str] = &[
    "String",
    "Vec",
    "VecDeque",
    "HashMap",
    "BTreeMap",
    "HashSet",
    "BTreeSet",
    "BinaryHeap",
];

/// Whether `core` is a primitive integer by the owner's own declarations.
pub(in crate::analysis) fn offset_core_is_primitive_integer(
    core: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if !owner_file_keeps_integer_names(owner, index) {
        return false;
    }
    let Some(signature) = Signature::read(&owner.body, &owner.name) else {
        return false;
    };
    let fields = match &owner.item.container {
        FunctionContainer::Inherent { self_ty } if signature.has_self => {
            crate::analysis::classify::effect_carrier::base_type_name(self_ty).and_then(|base| {
                crate::analysis::classify::effect_carrier::self_type_field_types(base, index)
            })
        }
        _ => None,
    };
    let Some(facts) = index.files().get(&owner.file) else {
        return false;
    };
    // #17209 review: a generic parameter of the owner or its `impl` named
    // `Vec` or `u32` is not the std type, so the owner-scoped bindings
    // (declarations, imports, globs and enclosing generics) must leave the
    // name free as well as every indexed file's declarations.
    let bindings = crate::analysis::syntax::fn_signature::TypeNameBindings::for_owner(
        &facts.source,
        &owner.name,
        owner.start_line,
    );
    let type_unbound =
        |name: &str| !bindings.shadows(name) && type_name_unbound(name, owner, index);
    let indices = if workspace_names_outside_method_calls(index, "enumerate") {
        BTreeSet::new()
    } else {
        enumerate_indices(&owner.body)
    };
    core_is_integer(
        core,
        &signature.params,
        fields.as_ref(),
        &signature.body,
        &type_unbound,
        &indices,
    )
}

/// The owner's parameters by name and the masked body after the signature.
struct Signature {
    params: BTreeMap<String, String>,
    has_self: bool,
    body: String,
}

impl Signature {
    fn read(definition: &str, name: &str) -> Option<Self> {
        let masked = mask_comments_and_strings(definition);
        let item = whole_word_offsets(&masked, name)
            .into_iter()
            .find(|offset| masked[..*offset].trim_end().ends_with("fn"))?;
        let open = item + masked[item..].find('(')?;
        let close = matching(&masked, open)?;
        let body_open = close + masked[close..].find('{')?;
        let mut params = BTreeMap::new();
        let mut has_self = false;
        for param in split_top_level(&definition[open + 1..close], ',') {
            let param = param.trim();
            if param.is_empty() {
                continue;
            }
            let Some((pattern, ty)) = param.split_once(':') else {
                // `self`, `&self`, `&mut self`, `mut self`.
                has_self |= param.trim_start_matches('&').split_whitespace().last() == Some("self");
                continue;
            };
            let pattern = pattern.trim();
            let pattern = pattern.strip_prefix("mut ").unwrap_or(pattern).trim();
            if pattern == "self" {
                has_self = true;
                continue;
            }
            if is_identifier(pattern) {
                params.insert(pattern.to_string(), ty.trim().to_string());
            }
        }
        Some(Self {
            params,
            has_self,
            body: masked[body_open..].to_string(),
        })
    }
}

/// The pure reading behind [`offset_core_is_primitive_integer`].
fn core_is_integer(
    core: &str,
    params: &BTreeMap<String, String>,
    fields: Option<&BTreeMap<String, String>>,
    body: &str,
    type_unbound: &dyn Fn(&str) -> bool,
    indices: &BTreeSet<String>,
) -> bool {
    let terms = split_arithmetic(core);
    !terms.is_empty()
        && terms.iter().all(|term| {
            let term = term.trim();
            let term = term.strip_prefix('-').map_or(term, str::trim_start);
            if let Some(inner) = term.strip_prefix('(')
                && matching(term, 0) == Some(term.len() - 1)
            {
                return core_is_integer(
                    &inner[..inner.len() - 1],
                    params,
                    fields,
                    body,
                    type_unbound,
                    indices,
                );
            }
            term_is_integer(term, params, fields, body, type_unbound, indices)
        })
}

fn term_is_integer(
    term: &str,
    params: &BTreeMap<String, String>,
    fields: Option<&BTreeMap<String, String>>,
    body: &str,
    type_unbound: &dyn Fn(&str) -> bool,
    indices: &BTreeSet<String>,
) -> bool {
    if crate::analysis::classify::boundary_pairing::is_whole_decimal_literal(term) {
        return true;
    }
    if indices.contains(term) {
        return true;
    }
    if is_identifier(term) {
        return params
            .get(term)
            .is_some_and(|ty| INTEGER_TYPES.contains(&ty.as_str()) && type_unbound(ty))
            && !may_rebind(term, body);
    }
    let Some(receiver) = term.strip_suffix(".len()").map(str::trim) else {
        return false;
    };
    if let Some(field) = receiver.strip_prefix("self.") {
        return is_identifier(field)
            && fields
                .and_then(|fields| fields.get(field))
                .is_some_and(|ty| collection_type(ty, type_unbound));
    }
    is_identifier(receiver)
        && params
            .get(receiver)
            .is_some_and(|ty| collection_type(ty, type_unbound))
        && !may_rebind(receiver, body)
}

/// Std iterator sources whose `.enumerate()` is `Iterator::enumerate` once
/// the workspace declares no `fn enumerate` of its own.
const STD_ITERATOR_SOURCES: &[&str] = &[
    "iter",
    "iter_mut",
    "into_iter",
    "chars",
    "bytes",
    "char_indices",
    "lines",
    "split",
    "split_whitespace",
    "keys",
    "values",
    "values_mut",
    "windows",
    "chunks",
    "drain",
];

/// Whether any indexed file names `name` anywhere but a `.name(` method
/// call: a declaration (`fn enumerate`, `fn r#enumerate`), a macro argument
/// that may become one (`en!(enumerate)`), a path or an import. Fail closed:
/// any such mention means a call by that name may not be the std method
/// (#17258 reviews 7471503529, 7472701422).
fn workspace_names_outside_method_calls(index: &RustIndex, name: &str) -> bool {
    index
        .files()
        .values()
        .any(|facts| source_names_outside_method_calls(&facts.source, name))
}

fn source_names_outside_method_calls(source: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    whole_word_offsets(&masked, name).into_iter().any(|offset| {
        let method_call = masked[..offset].trim_end().ends_with('.')
            && masked[offset + name.len()..].trim_start().starts_with('(');
        !method_call
    })
}

/// #17227 review: the names the owner binds only as the index of a
/// `for (index, item) in <expr>.<source>().enumerate()` loop, where
/// `<source>` is one of [`STD_ITERATOR_SOURCES`] and the caller has checked
/// that the workspace names `enumerate` only in `.enumerate(` calls (a user
/// `enumerate` may yield any index type, 7471503529). `Iterator::enumerate` yields `usize`
/// whatever the iterator, so no user operator can apply to the index
/// itself. The name must be bound exactly once in the whole definition
/// (no parameter, `let`, closure, match or second loop binds it, no `ref`,
/// `mut` or `@`), and no macro may spell it, since a macro can expand to a
/// binding the parse does not show. Anything unparsed answers no names.
fn enumerate_indices(definition: &str) -> BTreeSet<String> {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(definition) else {
        return BTreeSet::new();
    };
    let root = parse.tree();
    let patterns: Vec<ast::IdentPat> = root
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .collect();
    let macro_text: Vec<String> = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter_map(|call| call.token_tree())
        .map(|tree| tree.syntax().text().to_string())
        .collect();
    let declared: Vec<String> = root
        .syntax()
        .descendants()
        .filter_map(ast::AnyHasName::cast)
        .filter_map(|item| item.name())
        .map(|name| name.text().to_string())
        .collect();
    let use_text: Vec<String> = root
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .map(|item| item.syntax().text().to_string())
        .collect();
    let mut names = BTreeSet::new();
    for pattern in &patterns {
        let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let plain = pattern.ref_token().is_none()
            && pattern.mut_token().is_none()
            && pattern.at_token().is_none();
        let first_of_enumerate = pattern
            .syntax()
            .parent()
            .and_then(ast::TuplePat::cast)
            .filter(|tuple| {
                tuple
                    .fields()
                    .next()
                    .is_some_and(|first| first.syntax() == pattern.syntax())
            })
            .and_then(|tuple| tuple.syntax().parent().and_then(ast::ForExpr::cast))
            .and_then(|expr| expr.iterable())
            .and_then(|iterable| match iterable {
                ast::Expr::MethodCallExpr(call) => Some(call),
                _ => None,
            })
            .is_some_and(|call| {
                call.name_ref()
                    .is_some_and(|name| name.text() == "enumerate")
                    && call
                        .arg_list()
                        .is_some_and(|args| args.args().next().is_none())
                    && matches!(
                        call.receiver(),
                        Some(ast::Expr::MethodCallExpr(source)) if source
                            .name_ref()
                            .is_some_and(|name| STD_ITERATOR_SOURCES.iter().any(|source| name.text() == *source))
                    )
            });
        // Any named item counts, not only patterns: a block `const idx`
        // or nested `fn idx` after the loop is not the index (#17258
        // review 4820835895), and neither is a name a `use` brings in.
        let bound_once = declared
            .iter()
            .filter(|declared| *declared == &name)
            .count()
            == 1;
        let in_macro = macro_text
            .iter()
            .chain(&use_text)
            .any(|text| !whole_word_offsets(text, &name).is_empty());
        if plain && first_of_enumerate && bound_once && !in_macro {
            names.insert(name);
        }
    }
    names
}

/// Whether `ty` is `str`, a slice or array, or one of [`COLLECTIONS`] under a
/// name the workspace does not rebind, behind any references.
fn collection_type(ty: &str, type_unbound: &dyn Fn(&str) -> bool) -> bool {
    let mut ty = ty.trim();
    while let Some(rest) = ty.strip_prefix('&') {
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('\'') {
            Some(lifetime) => lifetime
                .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
                .trim_start(),
            None => rest,
        };
        ty = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    }
    if ty == "str" || ty.starts_with('[') {
        return true;
    }
    let base = ty.split('<').next().unwrap_or(ty).trim();
    let name = ["std::collections::", "std::string::", "std::vec::"]
        .iter()
        .find_map(|prefix| base.strip_prefix(prefix))
        .unwrap_or(base);
    COLLECTIONS.contains(&name) && type_unbound(name)
}

/// Whether `name` may name a binding other than the parameter somewhere in
/// `body` (masked): a closure or or-pattern (`|`), a match arm, or a `let` /
/// `for` pattern that spells it. Conservative: any such site counts.
fn may_rebind(name: &str, body: &str) -> bool {
    let named = |text: &str| !whole_word_offsets(text, name).is_empty();
    if body.replace("||", "").contains('|') || (body.contains("=>") && named(body)) {
        return true;
    }
    ["let", "for"].iter().any(|keyword| {
        whole_word_offsets(body, keyword).into_iter().any(|offset| {
            let rest = &body[offset + keyword.len()..];
            let end = [rest.find('='), rest.find(';'), rest.find(" in ")]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(rest.len());
            named(&rest[..end])
        })
    })
}

/// Whether no indexed file declares a type `name` and the owner's file
/// imports `name` only from `std`, `alloc` or `core`.
fn type_name_unbound(name: &str, owner: &FunctionSummary, index: &RustIndex) -> bool {
    let declares = |masked: &str| {
        whole_word_offsets(masked, name).into_iter().any(|offset| {
            let before = masked[..offset].trim_end();
            ["struct", "enum", "union", "type", "trait"]
                .iter()
                .any(|keyword| before.ends_with(keyword))
        })
    };
    let foreign_import = |masked: &str| {
        whole_word_offsets(masked, "use").into_iter().any(|offset| {
            let rest = &masked[offset + "use".len()..];
            let item = &rest[..rest.find(';').unwrap_or(rest.len())];
            let path = item.trim().trim_start_matches("::");
            !whole_word_offsets(item, name).is_empty()
                && !["std::", "alloc::", "core::"]
                    .iter()
                    .any(|root| path.starts_with(root))
        })
    };
    index.files().iter().all(|(path, facts)| {
        let masked = mask_comments_and_strings(&facts.source);
        !declares(&masked) && (path != &owner.file || !foreign_import(&masked))
    })
}

/// The terms of `core` between its top-level binary `+ - * / %`.
fn split_arithmetic(core: &str) -> Vec<&str> {
    let mut terms = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (offset, byte) in core.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'+' | b'-' | b'*' | b'/' | b'%' if depth == 0 => {
                let left = core[start..offset].trim();
                // A unary `-` has no operand before it in its term.
                if !left.is_empty() {
                    terms.push(&core[start..offset]);
                    start = offset + 1;
                }
            }
            _ => {}
        }
    }
    terms.push(&core[start..]);
    if terms.iter().any(|term| term.trim().is_empty()) {
        return Vec::new();
    }
    terms
}

fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (offset, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '<' | '{' => depth += 1,
            ')' | ']' | '>' | '}' => depth = depth.saturating_sub(1),
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..offset]);
                start = offset + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// The offset of the `)` closing the `(` at `open`.
fn matching(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_identifier(text: &str) -> bool {
    text.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests;
