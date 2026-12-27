//! A receiver built by a bare call of a free function (#20447).
//!
//! `fn version(text: &str) -> Version { Version::parse(text).unwrap() }` is how
//! most Rust tests build their values. Whatever its body does, the compiler
//! holds `version(..)` to the return type it declares, so
//! `version("1.0.0").is_prerelease()` calls the same method as
//! `let v: Version = version("1.0.0"); v.is_prerelease()`, which the
//! annotation already types. Only the type is read here: the value the
//! function builds stays unknown, as it does for the annotated form.
//!
//! Fail-closed, all of:
//!
//! - the whole expression is `name(..)`, with a lower-case plain name;
//! - the bare name provably reaches one indexed function: for a function of
//!   the test's own file by the same-file helper identity, for any other by
//!   the owner-pin call authority or the shared
//!   test module reading (`mod util; use util::version;`; imports, globs, twins, local bindings,
//!   `cfg` gates and unindexed definitions refuse there);
//! - the function is an ordinary one: free, not `async`, and only attributes
//!   that expand to nothing;
//! - its declared return type is one plain name, no type parameter of the
//!   function, and that name leads from the function's own module to the
//!   workspace's one declaration of it ([`super::type_binding`]). A name that
//!   no declaration or import is seen to bind (`String` from the prelude,
//!   `Duration` from `use std::time::*`) types nothing.

use super::type_binding::{
    TypeDeclaration, declaration_bound_in_scope, workspace_type_declaration,
};
use super::{
    ReceiverType, binds_outside_let, bound_by_macro, contains_as_whole_word,
    free_call_reaches_definition, has_cfg_that_may_drop, is_plain_identifier, matching_close,
    same_file_free_helper_call_reaches_owner, strip_raw, test_body_shadows_owner,
};
use crate::analysis::classify::related_tests::{
    declared_return_type, may_be_mounted_module_function, test_root_binds_module_function,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, inert_attribute::attribute_is_inert_builtin};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasModuleItem, HasName},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Answers kept for the run: they are asked per assertion and per changed
/// line, and are pure functions of the index.
#[derive(Clone, Debug, Default)]
pub(super) struct FactoryMemo {
    /// By the test's file and first line and the called name.
    calls: BTreeMap<(PathBuf, usize, String), Option<String>>,
    /// By the function's file, first line and name.
    returns: BTreeMap<(PathBuf, usize, String), Option<String>>,
    /// The workspace's one declaration of a type name.
    declarations: BTreeMap<String, Option<Arc<TypeDeclaration>>>,
    /// Whether a type name means that declaration in a module of a file.
    bound: BTreeMap<(PathBuf, Vec<String>, String), bool>,
}

/// The type of `initializer` when it is one bare call of a free function that
/// declares it.
pub(super) fn factory_receiver_type(
    initializer: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> Option<ReceiverType> {
    called_function_type(bare_call_name(initializer)?, test, index).map(ReceiverType::Named)
}

/// Whether a bare call `name(..)` in `test` builds a `type_name`. The relation
/// of a test to a method asks this for a helper whose name another item of the
/// workspace shares: a second test file's copy of it, or the constructor it
/// wraps (`fn parse(..) -> V { V::parse(..).unwrap() }`).
pub(in crate::analysis::classify) fn called_function_builds(
    name: &str,
    type_name: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    called_function_type(name, test, index).as_deref() == Some(type_name)
}

/// The workspace type a bare call `name(..)` in `test` builds.
fn called_function_type(name: &str, test: &TestSummary, index: &RustIndex) -> Option<String> {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    let key = (test.file.clone(), test.start_line, name.to_string());
    if let Some(known) = memo.borrow().calls.get(&key) {
        return known.clone();
    }
    let built = called_function(name, test, index).and_then(|function| {
        let key = (
            function.file.clone(),
            function.start_line,
            function.name.clone(),
        );
        if let Some(known) = memo.borrow().returns.get(&key) {
            return known.clone();
        }
        let returned = declared_workspace_type(function, index);
        memo.borrow_mut().returns.insert(key, returned.clone());
        returned
    });
    memo.borrow_mut().calls.insert(key, built.clone());
    built
}

/// The one function a bare call `name(..)` in `test` provably reaches.
///
/// Every test file may hold its own `fn setup()`, so only the candidates whose
/// place lets this test call them are read: those of the test's file, those of
/// a module file the test's directory may mount, and a free function no other
/// one shares its name with.
fn called_function<'i>(
    name: &str,
    test: &TestSummary,
    index: &'i RustIndex,
) -> Option<&'i FunctionSummary> {
    // A name outside ASCII has several spellings that mean the same.
    if !name.is_ascii() || body_declares_unset(&test.body, name) {
        return None;
    }
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    let functions = index.functions();
    let positions = index
        .call_identity_memos
        .function_positions_named(index, name);
    let free = || {
        positions
            .iter()
            .filter_map(|&position| functions.get(position))
            .filter(|function| function.item.container == FunctionContainer::Free)
    };
    if let Some(beside) = free().find(|function| {
        function.file == test.file
            && same_file_free_helper_call_reaches_owner(test, function, None, index, syntax)
            && modules_around_are_compiled(function, test, index)
    }) {
        return Some(beside);
    }
    let mut elsewhere = free().filter(|function| function.file != test.file);
    if let (Some(only), None) = (elsewhere.next(), free().nth(1))
        && free_call_reaches_definition(test, only, None, index, syntax, false)
    {
        return Some(only);
    }
    free()
        .filter(|function| may_be_mounted_module_function(test, function))
        .find(|function| {
            !body_may_bind(test, name) && test_root_binds_module_function(test, function, index)
        })
}

/// Whether the inline modules around `function`, a function of the test's own
/// file, are compiled whenever the test is. Another module may stand in for
/// one that a `cfg` drops (`#[cfg(not(fast))] use slow as fast;`).
fn modules_around_are_compiled(
    function: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    let nesting = |name: &str, line| syntax.item_nesting(index, &function.file, name, line);
    let Some(around) = nesting(&function.name, function.start_line) else {
        return false;
    };
    if !around.cfg_gated {
        return true;
    }
    let shared = nesting(&test.name, test.start_line).map_or(0, |test| {
        let pairs = test.modules.iter().zip(&around.modules);
        pairs.take_while(|(one, other)| one == other).count()
    });
    let Some(tree) = index
        .source_syntax
        .get(index, &function.file)
        .and_then(|syntax| syntax.tree())
    else {
        return false;
    };
    let mut items: Vec<ast::Item> = tree.items().collect();
    for (depth, name) in around.modules.iter().enumerate() {
        let mut named = items.into_iter().filter_map(|item| match item {
            ast::Item::Module(item) => item
                .name()
                .is_some_and(|it| strip_raw(it.text()) == *name)
                .then_some(item),
            _ => None,
        });
        let (Some(module), None) = (named.next(), named.next()) else {
            return false;
        };
        if depth >= shared && has_cfg_that_may_drop(&module) && !is_test_only(&module) {
            return false;
        }
        let Some(list) = module.item_list() else {
            return false;
        };
        items = list.items().collect();
    }
    true
}

/// Whether every attribute of the module that may drop it is `#[cfg(test)]`.
fn is_test_only(module: &ast::Module) -> bool {
    module.attrs().all(|attr| {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        text == "#[cfg(test)]" || attribute_is_inert_builtin(&attr)
    })
}

/// Whether the test's body declares `name` with a `let` that sets no value
/// (`let built; built = other;`), which the shared shadow reader skips.
fn body_declares_unset(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    masked.match_indices("let").any(|(start, word)| {
        let rest = &masked[start + word.len()..];
        let is_word = |byte: Option<char>| byte.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
        if is_word(masked[..start].chars().next_back()) || is_word(rest.chars().next()) {
            return false;
        }
        let mut depth = 0usize;
        for (at, byte) in rest.bytes().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b'=' if depth == 0 => return false,
                b';' if depth == 0 => return contains_as_whole_word(&rest[..at], name),
                _ => {}
            }
        }
        false
    })
}

/// The receiver of `helper(..).name(` when `operand` starts with one bare call
/// and the method call follows it directly. Argument readers find the owner's
/// call by its literal `name(`, so a receiver that spells the owner's name
/// would lend them its own call: it refuses.
pub(super) fn called_receiver<'a>(operand: &'a str, name: &str) -> Option<&'a str> {
    let masked = mask_comments_and_strings(operand);
    let close = matching_close(&masked, masked.find('(')?, b'(', b')')?;
    let receiver = &operand[..=close];
    bare_call_name(receiver)?;
    let method = operand[close + 1..].strip_prefix('.')?;
    (method.starts_with(name)
        && method[name.len()..].starts_with('(')
        && !contains_as_whole_word(receiver, name))
    .then_some(receiver)
}

/// The callee of an expression that is exactly `name(..)`.
fn bare_call_name(expression: &str) -> Option<&str> {
    let open = expression.find('(')?;
    let name = expression[..open].trim();
    if !is_plain_identifier(name)
        || !name.starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
    {
        return None;
    }
    let masked = mask_comments_and_strings(expression);
    matching_close(&masked, open, b'(', b')')
        .is_some_and(|close| masked[close + 1..].trim().is_empty())
        .then_some(name)
}

/// Whether anything in the test's own body may bind `name`.
fn body_may_bind(test: &TestSummary, name: &str) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    test_body_shadows_owner(test, name)
        || binds_outside_let(&masked, name)
        || bound_by_macro(&masked, name)
}

/// The workspace type an ordinary function declares it returns: one plain
/// name, followed from the function's own module to its declaration.
fn declared_workspace_type(function: &FunctionSummary, index: &RustIndex) -> Option<String> {
    if !function.attrs.iter().all(|attr| attribute_is_inert(attr)) {
        return None;
    }
    let returned = declared_return_type(function, index, "")?
        .syntax()
        .text()
        .to_string();
    if !is_plain_identifier(&returned) {
        return None;
    }
    // A type parameter of that name is not the workspace type.
    declared_return_type(function, index, &returned)?;
    let modules = index
        .call_identity_memos
        .receiver_pin_syntax
        .item_nesting(index, &function.file, &function.name, function.start_line)?
        .modules;
    names_the_declaration(&returned, &function.file, modules, index).then_some(returned)
}

/// Whether the type `name`, spelled in the module `modules` of `file`, means
/// the workspace's one declaration of it.
fn names_the_declaration(name: &str, file: &Path, modules: Vec<String>, index: &RustIndex) -> bool {
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    let memo = &syntax.factory_memo;
    let key = (file.to_path_buf(), modules, name.to_string());
    if let Some(known) = memo.borrow().bound.get(&key) {
        return *known;
    }
    let known = memo.borrow().declarations.get(name).cloned();
    let declaration = known.unwrap_or_else(|| {
        let found = workspace_type_declaration(name, index).map(Arc::new);
        memo.borrow_mut()
            .declarations
            .insert(name.to_string(), found.clone());
        found
    });
    let bound = declaration.is_some_and(|declaration| {
        declaration_bound_in_scope(&declaration, file, &key.1, index, syntax)
    });
    memo.borrow_mut().bound.insert(key, bound);
    bound
}

/// Whether an attribute's text is one the compiler resolves to nothing. Any
/// other one may be a macro that rewrites the function.
fn attribute_is_inert(attribute: &str) -> bool {
    parse_clean_source_file(&format!("{attribute}\nfn item() {{}}"))
        .and_then(|parse| parse.tree().syntax().children().find_map(ast::Fn::cast))
        .is_some_and(|item| item.attrs().all(|attr| attribute_is_inert_builtin(&attr)))
}
