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
//!   the owner-pin call authority, both only where the name is also seen to
//!   lead to it ([`super::type_binding`]), or by the shared test module
//!   reading (`mod util; use util::version;`; imports, globs, twins, local bindings,
//!   `cfg` gates and unindexed definitions refuse there);
//! - the function is an ordinary one: free, not `async`, and only attributes
//!   that expand to nothing;
//! - its declared return type is one plain name, no type parameter of the
//!   function, and that name leads from the function's own module to the
//!   workspace's one declaration of it ([`super::type_binding`]). A name that
//!   no declaration or import is seen to bind (`String` from the prelude,
//!   `Duration` from `use std::time::*`) types nothing.

use super::type_binding::{
    CrateAliases, Declaration, call_names_function, crate_aliases, crate_path_names_type,
    declaration_bound_in_scope, gate_holds_in_tests, test_build_holds_file,
    workspace_type_declaration,
};
use super::unseen_rebinding::first_line_hides_file;
use super::{
    OwnerPinSyntax, ReceiverType, binds_outside_let, bound_by_macro, composed_root,
    contains_as_whole_word, free_call_reaches_definition, is_plain_identifier, matching_close,
    next_call_dot, same_file_free_helper_call_reaches_owner, test_body_shadows_owner,
};
use crate::analysis::classify::call_identity::entry_prelude_macros_are_std;
use crate::analysis::classify::related_tests::{
    declared_return_type, may_be_mounted_module_function, test_module_rebinds_free_function,
    test_root_binds_module_function,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, inert_attribute::attribute_is_inert_builtin};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Answers kept for the run: they are asked per assertion and per changed
/// line, and are pure functions of the index.
#[derive(Clone, Debug, Default)]
pub(super) struct FactoryMemo {
    /// By the test's file and first line and the called name.
    calls: BTreeMap<(PathBuf, usize, String, bool), Option<String>>,
    /// By the function's file, first line and name.
    returns: BTreeMap<(PathBuf, usize, String), Option<String>>,
    /// The workspace's one declaration of a type name.
    declarations: BTreeMap<String, Option<Arc<Declaration>>>,
    /// By file, module and path: whether `krate::Type` is that type there.
    paths: BTreeMap<CratePathKey, bool>,
    /// Whether the derives a file spells are the standard library's.
    std_derives: BTreeMap<PathBuf, bool>,
    /// Each name an `extern crate .. as name` gives, with its file and whether
    /// it renames `self`.
    crate_aliases: Option<Arc<CrateAliases>>,
    /// Whether the unit tests of its crate compile a file.
    test_build: BTreeMap<PathBuf, bool>,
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
    let name = bare_call_name(initializer)?;
    // As careful as the relation: a module that imports the name may hold a
    // macro that writes it too.
    let careful = test_module_rebinds_free_function(index, test, name);
    called_function_type(name, test, index, careful).map(ReceiverType::Named)
}

/// Whether a bare call `name(..)` in `test` builds a `type_name`. The relation
/// of a test to a method asks this for a helper whose name another item of the
/// workspace shares: a second test file's copy of it, or the constructor it
/// wraps (`fn parse(..) -> V { V::parse(..).unwrap() }`). `careful` is for a
/// test whose module may bind the name: it also refuses where a macro ripr
/// cannot read may write a second item of it.
pub(in crate::analysis::classify) fn called_function_builds(
    name: &str,
    type_name: &str,
    test: &TestSummary,
    index: &RustIndex,
    careful: bool,
) -> bool {
    called_function_type(name, test, index, careful).as_deref() == Some(type_name)
}

/// The workspace type a bare call `name(..)` in `test` builds.
fn called_function_type(
    name: &str,
    test: &TestSummary,
    index: &RustIndex,
    careful: bool,
) -> Option<String> {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    let key = (
        test.file.clone(),
        test.start_line,
        name.to_string(),
        careful,
    );
    if let Some(known) = memo.borrow().calls.get(&key) {
        return known.clone();
    }
    let built = called_function(name, test, index, careful).and_then(|function| {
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
    careful: bool,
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
    let gated = |function: &FunctionSummary| {
        let mut attributes = function.attrs.iter();
        attributes.any(|attribute| gate_holds_in_tests(attribute))
    };
    if let Some(beside) = free().find(|function| {
        function.file == test.file
            && same_file_free_helper_call_reaches_owner(test, function, None, index, syntax)
            && call_names_function(test, function, index, syntax, careful || gated(function))
    }) {
        return Some(beside);
    }
    let mut elsewhere = free().filter(|function| function.file != test.file);
    if let (Some(only), None) = (elsewhere.next(), free().nth(1))
        && ((free_call_reaches_definition(test, only, None, index, syntax, false)
            && call_names_function(test, only, index, syntax, careful))
            || (in_the_test_build(only, test, index, syntax)
                && free_call_reaches_definition(test, only, None, index, syntax, true)
                && call_names_function(test, only, index, syntax, true)))
    {
        return Some(only);
    }
    free()
        .filter(|function| may_be_mounted_module_function(test, function))
        .find(|function| {
            !body_may_bind(test, name) && test_root_binds_module_function(test, function, index)
        })
}

/// Whether the test's own build compiles the file of `function`, a function
/// that some other build may leave out: `#[cfg(test)] mod test_util;` (#20447).
fn in_the_test_build(
    function: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    composed_root(&function.file, index) == composed_root(&test.file, index)
        && known_test_build_file(index, syntax, &function.file)
        && index.files().get(&test.file).is_some_and(|facts| {
            !first_line_hides_file(index, syntax, &test.file, &facts.data().source)
        })
}

/// Whether the unit tests of its crate compile `file` whatever else is set.
pub(super) fn known_test_build_file(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    file: &Path,
) -> bool {
    let memo = &syntax.factory_memo;
    if let Some(known) = memo.borrow().test_build.get(file) {
        return *known;
    }
    let answer = test_build_holds_file(index, syntax, file);
    memo.borrow_mut()
        .test_build
        .insert(file.to_path_buf(), answer);
    answer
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
    let dot = next_call_dot(operand, close + 1);
    let receiver = &operand[..dot];
    bare_call_name(receiver)?;
    let method = operand[dot..].strip_prefix('.')?;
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
    // An attribute inside the body, `#![cfg(..)]`, may drop the function too.
    let masked = mask_comments_and_strings(&function.body);
    let inner = masked
        .split('#')
        .skip(1)
        .any(|rest| rest.trim_start().starts_with('!'));
    // A `cfg` that holds in the test's build only leaves it there; the caller
    // settles that the test is of that build.
    let kept = |attr: &String| attribute_is_inert(attr) || gate_holds_in_tests(attr);
    if inner || !function.attrs.iter().all(kept) {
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
        .item_nesting(
            index,
            &function.file,
            &function.name,
            function.start_line,
            None,
            false,
        )?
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
    let bound = known_declaration(name, index).is_some_and(|declaration| {
        declaration_bound_in_scope(&declaration, file, &key.1, index, syntax)
    });
    memo.borrow_mut().bound.insert(key, bound);
    bound
}

fn known_declaration(name: &str, index: &RustIndex) -> Option<Arc<Declaration>> {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    if let Some(known) = memo.borrow().declarations.get(name) {
        return known.clone();
    }
    let found = workspace_type_declaration(name, index).map(Arc::new);
    memo.borrow_mut()
        .declarations
        .insert(name.to_string(), found.clone());
    found
}

/// Whether `krate::type_name`, spelled in the body of `test`, is the
/// workspace's one type of that name through its library.
pub(in crate::analysis::classify) fn test_path_names_type(
    krate: &str,
    type_name: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    known_declaration(type_name, index)
        .is_some_and(|declaration| crate_path_names_type(&declaration, krate, test, index, syntax))
}

/// A file, a module stack in it and `krate::Type`.
type CratePathKey = (PathBuf, Vec<String>, String);

pub(super) fn known_crate_path(
    index: &RustIndex,
    key: CratePathKey,
    read: impl FnOnce() -> bool,
) -> bool {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    if let Some(known) = memo.borrow().paths.get(&key) {
        return *known;
    }
    let answer = read();
    memo.borrow_mut().paths.insert(key, answer);
    answer
}

pub(super) fn derives_are_std(
    index: &RustIndex,
    file: &Path,
    root: impl FnOnce() -> SyntaxNode,
) -> bool {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    if let Some(known) = memo.borrow().std_derives.get(file) {
        return *known;
    }
    let answer = entry_prelude_macros_are_std(index, &root());
    memo.borrow_mut()
        .std_derives
        .insert(file.to_path_buf(), answer);
    answer
}

pub(super) fn known_crate_aliases(index: &RustIndex) -> Arc<CrateAliases> {
    let memo = &index.call_identity_memos.receiver_pin_syntax.factory_memo;
    if let Some(known) = &memo.borrow().crate_aliases {
        return known.clone();
    }
    let found = Arc::new(crate_aliases(index));
    memo.borrow_mut().crate_aliases = Some(found.clone());
    found
}

/// `(krate, rest)` of a constructor call spelled `krate::Type::..`.
pub(super) fn crate_qualified_constructor(call: &str) -> Option<(&str, &str)> {
    let (krate, rest) = call.split_once("::")?;
    let lower =
        |name: &str| name.starts_with(|first: char| first.is_ascii_lowercase() || first == '_');
    (is_plain_identifier(krate)
        && lower(krate)
        && !matches!(krate, "crate" | "self" | "super")
        && rest.starts_with(|first: char| first.is_ascii_uppercase()))
    .then_some((krate, rest))
}

/// Whether an attribute's text is one the compiler resolves to nothing. Any
/// other one may be a macro that rewrites the function.
fn attribute_is_inert(attribute: &str) -> bool {
    parse_clean_source_file(&format!("{attribute}\nfn item() {{}}"))
        .and_then(|parse| parse.tree().syntax().children().find_map(ast::Fn::cast))
        .is_some_and(|item| item.attrs().all(|attr| attribute_is_inert_builtin(&attr)))
}
