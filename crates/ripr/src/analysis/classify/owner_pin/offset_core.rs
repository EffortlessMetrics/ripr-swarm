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
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind};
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
    let indices = enumerate_indices(&owner.body, &|receiver, source| {
        signature
            .params
            .get(receiver)
            .is_some_and(|ty| std_sequence_source(ty, source, &type_unbound))
    });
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

/// Inherent iterator sources of `str` and of a slice. A trait method cannot
/// shadow an inherent one on the same receiver type, and the std iterators
/// they return implement `Iterator`, whose `enumerate` any other trait's
/// by-value `enumerate` would make ambiguous rather than replace.
const STR_SOURCES: &[&str] = &[
    "lines",
    "chars",
    "bytes",
    "char_indices",
    "split_whitespace",
    "split_ascii_whitespace",
];
const SHARED_SLICE_SOURCES: &[&str] = &["iter", "windows", "chunks", "chunks_exact"];

/// #17258 review 7473573674: whether `<receiver>.<source>()` is an inherent
/// std iterator source because the receiver's declared type `ty` is exactly
/// one shared reference to `str` (a name the workspace does not rebind) or
/// to a slice, or one `&mut` slice with `iter_mut`. The inherent method's
/// receiver type then equals the parameter's own type, so method lookup
/// finds it in its first, by-value step, where an inherent method wins over
/// any trait. A `&&[T]`, a `&mut [T]` with `iter`, a `&mut str`, a `Vec`,
/// an array or a workspace type refuses: a trait `fn iter(self)`
/// implemented for that exact type is found before the deref to the slice
/// (7474753880), and a trait may supply its own `iter` or `enumerate` for
/// the others.
fn std_sequence_source(ty: &str, source: &str, type_unbound: &dyn Fn(&str) -> bool) -> bool {
    let Some(rest) = ty.trim().strip_prefix('&') else {
        return false;
    };
    let rest = rest.trim_start();
    let rest = match rest.strip_prefix('\'') {
        Some(lifetime) => lifetime
            .trim_start_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
            .trim_start(),
        None => rest,
    };
    let (mutable, target) = match rest.strip_prefix("mut ") {
        Some(target) => (true, target.trim()),
        None => (false, rest.trim()),
    };
    if target == "str" {
        return !mutable && type_unbound("str") && STR_SOURCES.contains(&source);
    }
    let slice = target
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|element| !has_outer_length(element));
    slice
        && if mutable {
            source == "iter_mut"
        } else {
            SHARED_SLICE_SOURCES.contains(&source)
        }
}

/// `name` without a raw-identifier `r#` prefix.
fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Whether `element` has a `;` outside every bracket: `u8; 4` is an
/// array's, `[u8; 4]` belongs to the element (#17258 review 4822743581).
fn has_outer_length(element: &str) -> bool {
    let mut depth = 0usize;
    element.chars().any(|ch| {
        match ch {
            '[' | '(' | '<' => depth += 1,
            ']' | ')' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        ch == ';' && depth == 0
    })
}

/// `ty` without its leading `&`, `&'a` and `&mut` layers.
fn strip_references(ty: &str) -> &str {
    let mut ty = ty.trim();
    while let Some(rest) = ty.strip_prefix('&') {
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('\'') {
            Some(lifetime) => lifetime
                .trim_start_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                .trim_start(),
            None => rest,
        };
        ty = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    }
    ty
}

/// #17227 review: the names the owner binds only as the index of a
/// `for (index, item) in <receiver>.<source>(..).enumerate()` loop where
/// `std_source(receiver, source)` holds (the caller anchors it on the
/// receiver's declared std type, #17258 review 7473573674).
/// `Iterator::enumerate` yields `usize` whatever the iterator, so no user
/// operator can apply to the index itself. The index and the receiver must
/// each be declared exactly once in the whole definition (no other
/// parameter, `let`, closure, match, loop, `const`, `static` or nested item
/// names them; the index is not `ref`, `mut` or `@`), and no macro or `use`
/// may spell either, since a macro can expand to a binding the parse does
/// not show. Anything unparsed answers no names.
fn enumerate_indices(
    definition: &str,
    std_source: &dyn Fn(&str, &str) -> bool,
) -> BTreeSet<String> {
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
        .map(|name| unraw(name.text()).to_string())
        .collect();
    let use_text: Vec<String> = root
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .map(|item| item.syntax().text().to_string())
        .collect();
    // Any named item counts, not only patterns: a block `const idx` or
    // nested `fn idx` after the loop is not the index (#17258 review
    // 4820835895), and neither is a name a macro or `use` spells.
    // `r#idx` and `idx` are one binding name (#17258 review 4822826547).
    let declared_once = |name: &str| {
        let name = unraw(name);
        declared.iter().filter(|declared| *declared == name).count() == 1
            && !macro_text
                .iter()
                .chain(&use_text)
                .any(|text| !whole_word_offsets(text, name).is_empty())
    };
    let mut names = BTreeSet::new();
    for pattern in &patterns {
        let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let plain = pattern.ref_token().is_none()
            && pattern.mut_token().is_none()
            && pattern.at_token().is_none();
        let for_expr = pattern
            .syntax()
            .parent()
            .and_then(ast::TuplePat::cast)
            .filter(|tuple| {
                tuple
                    .fields()
                    .next()
                    .is_some_and(|first| first.syntax() == pattern.syntax())
            })
            .and_then(|tuple| tuple.syntax().parent().and_then(ast::ForExpr::cast));
        // Every spelling of the name must sit inside the loop: a payload
        // after it may read a glob-imported or outer `idx` instead
        // (#17258 review 4821214993).
        let inside_loop = for_expr.as_ref().is_some_and(|expr| {
            let range = expr.syntax().text_range();
            root.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| {
                    token.kind() == SyntaxKind::IDENT && unraw(token.text()) == unraw(&name)
                })
                .all(|token| range.contains_range(token.text_range()))
        });
        let first_of_enumerate = for_expr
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
                    && match call.receiver() {
                        Some(ast::Expr::MethodCallExpr(source)) => source
                            .name_ref()
                            .zip(source.receiver().and_then(|receiver| {
                                match receiver {
                                    ast::Expr::PathExpr(path) => path
                                        .path()
                                        .filter(|path| path.qualifier().is_none())
                                        .and_then(|path| path.segment())
                                        .and_then(|segment| segment.name_ref()),
                                    _ => None,
                                }
                            }))
                            .is_some_and(|(source, receiver)| {
                                let receiver = receiver.text().to_string();
                                std_source(&receiver, source.text()) && declared_once(&receiver)
                            }),
                        _ => false,
                    }
            });
        if plain && inside_loop && first_of_enumerate && declared_once(&name) {
            names.insert(name);
        }
    }
    names
}

/// Whether `ty` is `str`, a slice or array, or one of [`COLLECTIONS`] under a
/// name the workspace does not rebind, behind any references.
fn collection_type(ty: &str, type_unbound: &dyn Fn(&str) -> bool) -> bool {
    let ty = strip_references(ty);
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
    text.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
}

#[cfg(test)]
mod tests;
