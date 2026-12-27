//! #21301: the hop from a production caller into an inherent function of a type
//! the caller spells or builds: `Self::name(..)`, `Type::name(..)`, or
//! `receiver.name(..)` on a value the caller constructs.
//!
//! [`assoc_hop`](super::assoc_hop) binds a path call only above a callee that
//! the chain already typed, from an `impl` of the same type and in a body with
//! no macro, and [`method_hop`](super::method_hop) reads only a parameter. The
//! first hop above a changed function is untyped, so a changed private
//! `fn scale(..)` called as `Self::scale(..)` had no caller at all, and neither
//! had a parser's method behind `let mut parser = Parser { .. }; parser.run()`.
//!
//! Admitted when all of these hold:
//!
//! - the callee is the one inherent function of its name on its type, and no
//!   trait, trait impl or unplaced function shares the name;
//! - the workspace declares one type of the callee's type name, and no package
//!   left out of the index may declare it;
//! - for a path, every call of the name in the caller has one segment before
//!   it: `Self` inside an `impl` of that type, or the type's name;
//! - for a method, every call of the name is a receiver call, and the reader
//!   that types a test's receiver types one of them, in code the caller runs,
//!   as the callee's type (`Self` stands for the caller's own type);
//! - no item inside the caller's body holds the name: a call in a nested `fn`
//!   runs only when something calls that `fn`;
//! - where the type is named and not only `Self`, the caller's file takes that
//!   name from the workspace, and no type parameter around the caller and no
//!   item in its body has it.
//!
//! The hop carries reach only (`multi_site` with no `arguments`), so it relates
//! a test and lends no value.

use super::HelperHop;
use crate::analysis::classify::related_tests::{
    assoc_entry_name::file_takes_type_from_workspace, inherent_receiver_call_resolves,
};
use crate::analysis::facts::{
    FunctionContainer, FunctionSourceRole, FunctionSummary, RustIndex, TestFact,
};
use ra_ap_syntax::{AstNode, ast};

pub(super) fn typed_call_hop(
    caller: &FunctionSummary,
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
) -> Option<HelperHop> {
    if !super::LinkReading::follows_added_links()
        || caller.source_role != FunctionSourceRole::Production
        || !caller.item.has_body
    {
        return None;
    }
    let mut callees = index.functions().iter().filter(|function| {
        function.name == callee_name
            && matches!(function.item.container, FunctionContainer::Inherent { .. })
            && callee_type.is_none_or(|ty| super::impl_self_type(function).as_deref() == Some(ty))
    });
    let (Some(callee), None) = (callees.next(), callees.next()) else {
        return None;
    };
    let ty = super::impl_self_type(callee)?;
    if caller.id == callee.id
        || !super::inherent_entry_type_is_unambiguous(index, callee)
        || !crate::analysis::classify::owner_pin::type_name_is_the_workspaces_one(
            &ty,
            &caller.file,
            index,
        )
    {
        return None;
    }
    let mut calls = caller
        .calls
        .iter()
        .filter(|call| call.name == callee_name)
        .peekable();
    let call_text = calls.peek()?.text.to_string();
    let in_own_impl = super::impl_self_type(caller).as_deref() == Some(ty.as_str());
    let names_type = if callee.item.has_self_param {
        if !calls.all(|call| super::mentions_only_as_receiver_call(&call.text, callee_name))
            || !inherent_receiver_call_resolves(
                &caller_with_self_spelled_out(caller),
                callee_name,
                &ty,
                Some(index),
                Some(callee),
            )
        {
            return None;
        }
        !in_own_impl
    } else {
        let mut names_type = false;
        for call in calls {
            let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
            let (qualifier, _paren) =
                super::qualified_hop::sole_qualified_call(&masked, callee_name)?;
            match qualifier.as_slice() {
                [only] if only == "Self" && in_own_impl => {}
                [only] if *only == ty => names_type = true,
                _ => return None,
            }
        }
        names_type
    };
    if names_type {
        let files = index.files();
        let facts = files.get(&caller.file)?;
        if !file_takes_type_from_workspace(&facts.source, &ty, index) {
            return None;
        }
    }
    if type_name_is_rebound_around(caller, &ty, index)
        || named_inside_an_item(caller, callee_name, index)
    {
        return None;
    }
    Some(HelperHop {
        caller: caller.clone(),
        call_text,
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

/// `caller` as the receiver reader takes a test, with `Self` in its body
/// written as the bare type its `impl` is for: `let mut p = Self { .. };` types
/// `p` as `let mut p = Parser { .. };` does.
fn caller_with_self_spelled_out(caller: &FunctionSummary) -> TestFact {
    let body = match super::impl_self_type(caller) {
        Some(own) => replace_word(&caller.body, "Self", &own).into(),
        None => caller.body.clone(),
    };
    TestFact {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body,
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    }
}

/// `text` with every whole word `word` written as `with`.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, _) in text.match_indices(word) {
        let end = at + word.len();
        if text[..at].chars().next_back().is_some_and(is_word)
            || text[end..].chars().next().is_some_and(is_word)
        {
            continue;
        }
        out.push_str(&text[copied..at]);
        out.push_str(with);
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Whether a type parameter of the caller or of an item around it, or an item
/// inside its body, is named `ty`. An unreadable caller answers `true`.
fn type_name_is_rebound_around(caller: &FunctionSummary, ty: &str, index: &RustIndex) -> bool {
    use ast::HasName;
    let Some(declaration) = index
        .source_syntax
        .get(index, &caller.file)
        .and_then(|snapshot| snapshot.declaration(caller))
    else {
        return true;
    };
    let names_type = |name: Option<ast::Name>| {
        name.is_some_and(|name| name.text().trim_start_matches("r#") == ty)
    };
    let parameter = declaration
        .syntax()
        .ancestors()
        .filter_map(|node| node.children().find_map(ast::GenericParamList::cast))
        .flat_map(|list| list.type_or_const_params())
        .any(|parameter| match parameter {
            ast::TypeOrConstParam::Type(parameter) => names_type(parameter.name()),
            ast::TypeOrConstParam::Const(parameter) => names_type(parameter.name()),
        });
    parameter
        || declaration
            .body()
            .into_iter()
            .flat_map(|body| body.syntax().descendants())
            .filter(|node| ast::Item::can_cast(node.kind()))
            .filter_map(ast::AnyHasName::cast)
            .any(|item| names_type(item.name()))
}

/// Whether an item inside the caller's body (a nested `fn`, an `impl`, a
/// `const`) holds the word `name`. An unreadable caller answers `true`.
fn named_inside_an_item(caller: &FunctionSummary, name: &str, index: &RustIndex) -> bool {
    let Some(body) = index
        .source_syntax
        .get(index, &caller.file)
        .and_then(|snapshot| snapshot.declaration(caller))
        .and_then(|declaration| declaration.body())
    else {
        return true;
    };
    body.syntax()
        .descendants()
        .filter(|node| ast::Item::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind()))
        .flat_map(|item| item.descendants_with_tokens())
        .filter_map(|element| element.into_token())
        .any(|token| token.text().trim_start_matches("r#") == name)
}
