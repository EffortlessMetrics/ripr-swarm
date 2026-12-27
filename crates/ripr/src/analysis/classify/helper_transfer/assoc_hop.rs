//! A hop whose call is a spelled associated-function path `Type::name(..)`
//! (#5334).
//!
//! semver's `Version::parse` is `Version::from_str(text)` and `from_str` of
//! `impl FromStr for Version` calls the changed private `dot`. The call is a
//! path-qualified invocation, so the bare-call route declines it, and `from_str`
//! is shared by five `FromStr` impls, so the by-name climb stopped there. The
//! climb is typed by the callee's impl type instead, as #19010 does for an
//! inherent method: this route binds a caller only when its call is spelled
//! with exactly that type.
//!
//! Fail-closed admit, all of:
//!
//! - the callee is the one inherent associated function (no `self`) of its
//!   name on a plain, once-declared type, or the `from_str` of the one
//!   `impl FromStr for T` of std's trait with no inherent `from_str` on `T`
//!   ([`related_tests::sole_std_from_str_impl_type`]);
//! - the caller is an ordinary production function of an `impl T` block of the
//!   same type, so the bare type name in its body is the impl's own type;
//! - the caller's body names the callee exactly once, in one call fact, as
//!   `T::name(..)` or `Self::name(..)` with no deeper path, and holds no
//!   macro that could hide or add a call, no `use`, and no item or generic
//!   that could rebind `T`;
//! - the caller's file imports no name equal to `T` and splices no items.
//!
//! The hop carries reach only (`multi_site` with no `arguments`, the existing
//! marker every forwarding and binding rule refuses), so it can relate a test
//! and never lends a forwarded value.

use super::HelperHop;
use crate::analysis::classify::{call_identity, related_tests};
use crate::analysis::facts::{FunctionContainer, FunctionSourceRole, FunctionSummary, RustIndex};

/// The type an associated-function callee is typed by when the chain climbs
/// above it: the impl type of an inherent associated function, or the type of
/// the one standard `FromStr` impl whose `from_str` it is.
pub(super) fn assoc_callee_type<'a>(
    function: &'a FunctionSummary,
    index: &RustIndex,
) -> Option<&'a str> {
    match &function.item.container {
        FunctionContainer::Inherent { self_ty }
            if !function.item.has_self_param && super::is_identifier(self_ty) =>
        {
            Some(self_ty)
        }
        _ => related_tests::sole_std_from_str_impl_type(function, index),
    }
}

/// Whether `name` is the one associated function of `ty` this route types:
/// the inherent function of that name on `ty` (the only one in the workspace
/// of that type and name, no trait or free function sharing it) or `ty`'s one
/// standard `FromStr::from_str`.
pub(super) fn assoc_callee_is_unique_for_type(name: &str, ty: &str, index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .memo_flag(format!("assoc_unique:{name}:{ty}"), || {
            assoc_callee_is_unique_for_type_uncached(name, ty, index)
        })
}

fn assoc_callee_is_unique_for_type_uncached(name: &str, ty: &str, index: &RustIndex) -> bool {
    let mut typed = 0usize;
    for function in index
        .functions()
        .iter()
        .filter(|function| function.name.trim_start_matches("r#") == name)
    {
        match &function.item.container {
            FunctionContainer::Inherent { self_ty } if self_ty == ty => {
                if function.item.has_self_param {
                    return false;
                }
                typed += 1;
            }
            FunctionContainer::Inherent { .. } => {}
            FunctionContainer::TraitImpl { .. }
                if related_tests::sole_std_from_str_impl_type(function, index) == Some(ty) =>
            {
                typed += 1;
            }
            FunctionContainer::TraitImpl { .. } => {}
            _ => return false,
        }
    }
    typed == 1 && crate::analysis::classify::owner_pin::workspace_type_name_count(ty, index) == 1
}

pub(super) fn assoc_path_hop(
    caller: &FunctionSummary,
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
) -> Option<HelperHop> {
    let ty = callee_type?;
    if !assoc_callee_is_unique_for_type(callee_name, ty, index) {
        return None;
    }
    let FunctionContainer::Inherent { self_ty } = &caller.item.container else {
        return None;
    };
    if self_ty != ty
        || caller.source_role != FunctionSourceRole::Production
        || !caller.item.has_body
        || caller.name == callee_name
    {
        return None;
    }
    let source = &index.files().get(&caller.file)?.source;
    if call_identity::source_may_splice_items(source, true)
        || super::super::activation::name_imported_in_file(source, ty)
    {
        return None;
    }
    let mut calls = caller.calls.iter().filter(|call| call.name == callee_name);
    let call = calls.next()?;
    if calls.next().is_some() {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
    if masked.len() != call.text.len() {
        return None;
    }
    let (qualifier, _paren) = super::qualified_hop::sole_qualified_call(&masked, callee_name)?;
    if !matches!(qualifier.as_slice(), [only] if only == ty || only == "Self") {
        return None;
    }
    // The body must mention the callee once overall (a second mention in a
    // string-free position, a closure or a nested item is another call), run
    // no macro, and rebind neither the type nor `Self`.
    let masked_body = crate::analysis::language::mask_rust_comments_and_strings(&caller.body);
    let open = masked_body.find('{')?;
    let body = &masked_body[open + 1..];
    if word_count(body, callee_name) != 1
        || body.contains('!')
        || ITEM_KEYWORDS.iter().any(|word| word_count(body, word) > 0)
    {
        return None;
    }
    Some(HelperHop {
        caller: caller.clone(),
        call_text: call.text.to_string(),
        arguments: Vec::new(),
        receiver: None,
        through_macro: false,
        multi_site: true,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: super::transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: super::audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: Vec::new(),
    })
}

/// Whether every call fact of `caller` that names `callee_name` provably is
/// not a call of the typed associated function (#5334): a method call
/// (`text.parse::<u64>()`, which never reaches a function without `self`), or a
/// path call qualified by one segment that names another once-declared type
/// (`VersionReq::from_str(..)`, or `Self::..` in another type's impl). A bare,
/// deeper-path or otherwise unreadable spelling is not provably another
/// entity, so it keeps the caller.
pub(super) fn caller_cannot_call_typed(
    caller: &FunctionSummary,
    callee_name: &str,
    ty: &str,
    index: &RustIndex,
) -> bool {
    let mut any = false;
    for call in caller.calls.iter().filter(|call| call.name == callee_name) {
        any = true;
        if super::mentions_only_as_receiver_call(&call.text, callee_name) {
            continue;
        }
        let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
        let Some((qualifier, _)) = super::qualified_hop::sole_qualified_call(&masked, callee_name)
        else {
            return false;
        };
        let [only] = qualifier.as_slice() else {
            return false;
        };
        let names_other = if only == "Self" {
            related_tests::impl_self_type_name(&caller.id.0).is_some_and(|own| own != ty)
        } else {
            only != ty
                && only.starts_with(|ch: char| ch.is_ascii_uppercase())
                && crate::analysis::classify::owner_pin::workspace_type_name_count(only, index) == 1
        };
        if !names_other {
            return false;
        }
    }
    any
}

/// The hop for an integration-test helper that spells the typed entry as
/// `Type::name(..)` (`fn version(text) -> Version { Version::parse(text).unwrap() }`
/// in `tests/util/mod.rs`, #5334). The helper is a free production-role
/// function of a plain integration-test file, the callee is a public inherent
/// associated function, and the helper's own file binds `Type` to the
/// callee's data type by the shared entry-type identity. Reach only.
pub(super) fn assoc_helper_hop(
    caller: &FunctionSummary,
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
) -> Option<HelperHop> {
    let ty = callee_type?;
    if !assoc_callee_is_unique_for_type(callee_name, ty, index)
        || caller.item.container != FunctionContainer::Free
        || caller.source_role != FunctionSourceRole::Production
        || !caller.item.has_body
        || !call_identity::is_plain_integration_test_file(index, &caller.file)
    {
        return None;
    }
    let callee = index.functions().iter().find(|function| {
        function.name == callee_name
            && matches!(&function.item.container,
                FunctionContainer::Inherent { self_ty } if self_ty == ty)
    })?;
    if call_identity::owner_is_private_to_its_crate(index, callee) {
        return None;
    }
    let mut calls = caller.calls.iter().filter(|call| call.name == callee_name);
    let call = calls.next()?;
    if calls.next().is_some() {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
    if masked.len() != call.text.len() {
        return None;
    }
    let (qualifier, _paren) = super::qualified_hop::sole_qualified_call(&masked, callee_name)?;
    if !matches!(qualifier.as_slice(), [only] if only == ty) {
        return None;
    }
    let masked_body = crate::analysis::language::mask_rust_comments_and_strings(&caller.body);
    let open = masked_body.find('{')?;
    let body = &masked_body[open + 1..];
    if word_count(body, callee_name) != 1
        || body.contains('!')
        || ITEM_KEYWORDS.iter().any(|word| word_count(body, word) > 0)
    {
        return None;
    }
    let identity = call_identity::assoc_entry_type_identity(index, callee)?;
    let helper = crate::analysis::facts::TestFact {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    };
    if !related_tests::spelled_assoc_call_binds_entry_type(&helper, callee, &identity, index) {
        return None;
    }
    Some(HelperHop {
        caller: caller.clone(),
        call_text: call.text.to_string(),
        arguments: Vec::new(),
        receiver: None,
        through_macro: false,
        multi_site: true,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: super::transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: super::audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: Vec::new(),
    })
}

/// Keywords that open an item or import inside a body. A call sitting in a
/// nested item (a `fn` that is never called, a `const` initializer) is not a
/// call of the enclosing function, and an item could rebind the type name or
/// `Self`, so the body holds none.
const ITEM_KEYWORDS: [&str; 13] = [
    "use",
    "struct",
    "enum",
    "union",
    "type",
    "trait",
    "mod",
    "impl",
    "fn",
    "const",
    "static",
    "extern",
    "macro_rules",
];

/// How many times `word` occurs in `text` as a whole identifier.
fn word_count(text: &str, word: &str) -> usize {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || !ch.is_ascii();
    text.match_indices(word)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word)
                && !text[at + word.len()..].chars().next().is_some_and(is_word)
        })
        .count()
}

/// Whether `text` is a path call `Type::name(..)` of exactly the one-segment
/// type `ty`. A lexical reading that only selects which chain a test enters;
/// the relation itself is judged by the shared owner-call identity.
pub(in crate::analysis::classify) fn call_spells_type_path(
    text: &str,
    name: &str,
    ty: &str,
) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    super::qualified_hop::sole_qualified_call(&masked, name)
        .is_some_and(|(qualifier, _)| matches!(qualifier.as_slice(), [only] if only == ty))
}
