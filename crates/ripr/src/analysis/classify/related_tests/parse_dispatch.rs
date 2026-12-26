//! `FromStr::from_str` run by `str::parse` (#5334).
//!
//! `"1.2".parse::<Version>()` runs the `from_str` of `impl FromStr for Version`
//! without spelling `from_str`, so a test that parses a string literal into the
//! owner's type calls the changed function though no call fact names it. The
//! same test written as `Version::from_str("1.2")` is a direct owner call; this
//! reading makes the turbofish spelling read the same way.
//!
//! The reading is as narrow as the operator one it follows
//! ([`super::operator_dispatch`]) and fails closed:
//!
//! - the owner is the `from_str` of a non-generic `impl FromStr for T` with a
//!   plain self type `T` (no workspace file declares a trait named `FromStr`,
//!   none is imported by a non-standard path), and it is the only indexed
//!   `from_str` of a `FromStr` impl for `T`;
//! - the test sits in the owner's own file and no scope between the test and
//!   the file declares or renames another `T`, and the file expands no
//!   `macro_rules!` that could add or hide an impl; or the test sits in a
//!   plain integration-test file of the owner's package, `T` is a plain
//!   `pub` `struct`, `enum` or `union` at the top of the library root,
//!   declared once in the workspace, and the test file imports exactly
//!   `use <lib>::T;` and declares nothing named `T`, `str` or `<lib>`;
//! - the call is `.parse::<T>()` with the bare type name as its only generic
//!   argument and no arguments, outside property-test macros and
//!   `stringify!`, in the test body or in a same-file assertion helper the
//!   test calls (the helper lends the test its `parse` call);
//! - the receiver is a string literal (plain or raw, never a byte or C
//!   string, which a user trait may give a `parse`), or an identifier the
//!   enclosing function binds exactly once, as a `&str` parameter, a `let`
//!   annotated `&str`, or a `let` of a string literal. Such a receiver is a
//!   `&str`, whose inherent `parse` wins over any trait method of that name,
//!   so the call is `str::parse` and runs `<T as FromStr>::from_str`. Any
//!   other receiver (a `String`, a user value, a chain) relates nothing, and
//!   neither does an annotated binding (`let v: T = s.parse()?`).
//!
//! A test related only this way never spells `from_str`, so the readings
//! that tie an assertion to the owner's call by name cannot see which
//! assertion holds its result. [`assertion_misses_parse_result`] therefore
//! admits an assertion only when a compared operand is the parse result
//! itself (or a local bound once to it) and the other compared operand is
//! shown to be parse-free ([`ParseFree`]); any other assertion of such a test
//! says nothing about the owner.
//!
//! This only relates the test to the owner. Whether its assertion reveals a
//! wrong result stays with the ordinary oracle pipeline; nothing here raises
//! a class.

use ra_ap_syntax::{
    AstNode, SyntaxKind, ast,
    ast::{HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName, HasVisibility},
};

use std::path::Path;

use super::equality_dispatch::{
    impl_header, plain_type_name, std_trait_is_unshadowed, type_scope_is_clear,
};
use super::operator_dispatch::{file_is_clear, stringified_ranges};
use super::{FunctionSummary, RustIndex, TestSummary, is_ident_byte, mask_comments_and_strings};
use crate::analysis::classify::{call_identity, helper_transfer, owner_pin};
use crate::analysis::syntax::parse_clean_source_file;

/// The `str::parse` reading of an owner.
pub(super) struct ParseOwner<'a> {
    /// Self type of the `FromStr` impl (`Version`).
    impl_type: &'a str,
    /// File-level refusals are the same for every test of the owner's file,
    /// so they are computed once per owner on first use.
    file_level_clear: std::cell::OnceCell<bool>,
}

/// Whether `trait_ty` spells the standard `FromStr` trait.
fn is_from_str_trait(trait_ty: &str) -> bool {
    matches!(
        trait_ty,
        "FromStr" | "str::FromStr" | "std::str::FromStr" | "core::str::FromStr"
    )
}

/// The self type of the plain `impl FromStr for T` whose `from_str` is `owner`.
fn from_str_impl_type(owner: &FunctionSummary) -> Option<&str> {
    (owner.name == "from_str").then_some(())?;
    let (trait_ty, self_ty) = impl_header(owner)?;
    is_from_str_trait(trait_ty).then_some(())?;
    plain_type_name(self_ty)
}

/// Whether `owner` is shaped like `from_str` of a plain `impl FromStr for T`.
/// Id text alone cannot tell the standard trait from a local one of the same
/// name, so this is only the candidate prefilter's superset test.
pub(super) fn has_parse_shape(owner: &FunctionSummary) -> bool {
    from_str_impl_type(owner).is_some()
}

/// The `str::parse` reading of `owner`, or `None` when it is not `from_str` of
/// the one plain impl of the standard `FromStr` for its type.
pub(super) fn parse_owner<'a>(
    owner: &'a FunctionSummary,
    index: &RustIndex,
) -> Option<ParseOwner<'a>> {
    let impl_type = from_str_impl_type(owner)?;
    if !std_trait_is_unshadowed(owner, index, "FromStr") {
        return None;
    }
    let impls = index
        .functions()
        .iter()
        .filter(|function| from_str_impl_type(function) == Some(impl_type))
        .count();
    (impls == 1).then(|| ParseOwner {
        impl_type,
        file_level_clear: std::cell::OnceCell::new(),
    })
}

/// The self type `T` when `owner` is the `from_str` of the one plain
/// `impl FromStr for T` of std's trait and no other spelling of `T` can carry
/// an inherent `from_str` (#5334): a spelled `T::from_str(..)` can then only
/// run `owner`. The same standard-impl authority as [`parse_owner`].
///
/// Closed rule: every inherent `from_str` of the workspace sits on a self
/// type that is provably another type, a plain identifier declared exactly
/// once by a `struct`, `enum` or `union` and by no `type` item. An inherent
/// `from_str` on `T` itself, on a path (`crate::T`), on a generic, on an
/// alias (`type V = T; impl V { fn from_str }`) or on a renamed import
/// refuses, whatever file holds it. Answered once per owner per index.
pub(in crate::analysis::classify) fn sole_std_impl_type<'a>(
    owner: &'a FunctionSummary,
    index: &RustIndex,
) -> Option<&'a str> {
    let impl_type = from_str_impl_type(owner)?;
    let admitted =
        index
            .call_identity_memos
            .memo_flag(format!("sole_std_from_str:{}", owner.id.0), || {
                parse_owner(owner, index).is_some()
                    && index
                        .functions()
                        .iter()
                        .filter(|function| function.name.trim_start_matches("r#") == "from_str")
                        .all(|function| match &function.item.container {
                            crate::analysis::facts::FunctionContainer::Inherent { self_ty } => {
                                self_ty != impl_type && names_another_declared_type(self_ty, index)
                            }
                            _ => true,
                        })
            });
    admitted.then_some(impl_type)
}

/// Whether `self_ty` is a plain identifier that exactly one `struct`, `enum`
/// or `union` declares and no `type` item names.
fn names_another_declared_type(self_ty: &str, index: &RustIndex) -> bool {
    crate::analysis::classify::helper_transfer::is_identifier(self_ty)
        && crate::analysis::classify::owner_pin::workspace_type_name_count(self_ty, index) == 1
        && !crate::analysis::classify::owner_pin::workspace_type_alias_declared(self_ty, index)
}

/// Whether `test` parses a `&str` into the owner's type.
pub(super) fn test_parses_into_owner(
    test: &TestSummary,
    owner: &FunctionSummary,
    parse: &ParseOwner<'_>,
    test_source: Option<&str>,
    index: &RustIndex,
) -> bool {
    let Some(source) = test_source else {
        return false;
    };
    let impl_type = parse.impl_type;
    let same_file = test.file == owner.file;
    let scopes: Vec<TestSummary> = parse_scopes(test, index)
        .into_iter()
        .filter(|scope| !linked_parse_sites(test, scope, impl_type).is_empty())
        .collect();
    if scopes.is_empty() {
        return false;
    }
    if !same_file {
        return integration_test_binds(test, owner, &scopes, source, impl_type, index);
    }
    let masked = mask_comments_and_strings(source);
    !declares_name(&masked, "str")
        && scopes
            .iter()
            .all(|scope| type_scope_is_clear(scope, owner, source, impl_type, index))
        && *parse
            .file_level_clear
            .get_or_init(|| file_is_clear(source, owner, impl_type, index))
}

/// The bodies a parse of `test` can sit in: its own, and each same-file
/// assertion helper that lent it a `parse` call (the lend pass already
/// requires a direct, unshadowed call of a unique helper).
fn parse_scopes(test: &TestSummary, index: &RustIndex) -> Vec<TestSummary> {
    if !test.body.contains("parse") && !test.calls.iter().any(|call| call.name == "parse") {
        return Vec::new();
    }
    let mut scopes = vec![test.clone()];
    for call in test.calls.iter().filter(|call| {
        call.name == "parse" && !(test.start_line..=test.end_line).contains(&call.line)
    }) {
        if let Some(helper) = helper_transfer::hosting_helper_for_call(index, test, call)
            && !scopes
                .iter()
                .any(|scope| scope.start_line == helper.start_line)
        {
            scopes.push(helper);
        }
    }
    scopes
}

/// Byte offsets, in `scope.body`, of the `.` of each linked
/// `.parse::<impl_type>()`. In a lending helper only a line the test was lent
/// a `parse` call for counts.
fn linked_parse_sites(test: &TestSummary, scope: &TestSummary, impl_type: &str) -> Vec<usize> {
    if !scope.body.contains("parse") {
        return Vec::new();
    }
    let masked = mask_comments_and_strings(&scope.body);
    // Text inside a property-test macro is opaque to every other relation.
    let opaque: Vec<std::ops::Range<usize>> =
        crate::analysis::extract::property_macros::opaque_property_macros(&scope.body)
            .into_iter()
            .map(|item| item.range)
            .collect();
    let stringified = stringified_ranges(&masked);
    let lent = scope.start_line != test.start_line;
    parse_sites(&scope.body, &masked, impl_type)
        .into_iter()
        .filter(|&at| {
            let line = scope.start_line
                + scope.body[..at]
                    .bytes()
                    .filter(|&byte| byte == b'\n')
                    .count();
            !opaque.iter().any(|range| range.contains(&at))
                && !stringified.iter().any(|range| range.contains(&at))
                && (!lent
                    || test
                        .calls
                        .iter()
                        .any(|call| call.name == "parse" && call.line == line))
        })
        .collect()
}

/// Byte offsets of the `.` of each `.parse::<T>()` in `masked` whose receiver
/// is a `&str` of `raw` (the unmasked body with the same byte layout): a
/// string literal, or an identifier the function binds as a `&str`.
fn parse_sites(raw: &str, masked: &str, impl_type: &str) -> Vec<usize> {
    let bytes = masked.as_bytes();
    let mut sites = Vec::new();
    for (at, _) in masked.match_indices("parse") {
        let name_end = at + "parse".len();
        let whole = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes.get(name_end).is_none_or(|&byte| !is_ident_byte(byte));
        if !whole {
            continue;
        }
        // A method call: a single `.` (not a `..` range) before the name.
        let before = masked[..at].trim_end();
        let Some(dot) = before.len().checked_sub(1) else {
            continue;
        };
        if bytes[dot] != b'.' || (dot > 0 && bytes[dot - 1] == b'.') {
            continue;
        }
        if !turbofish_names_only(&masked[name_end..], impl_type) {
            continue;
        }
        if receiver_is_string_literal(raw, dot) || receiver_is_str_binding(raw, masked, dot) {
            sites.push(dot);
        }
    }
    sites
}

/// Whether the receiver that ends just before byte `dot` is a plain
/// identifier that the one function of `raw` binds exactly once, to a `&str`
/// that is in scope at `dot`.
fn receiver_is_str_binding(raw: &str, masked: &str, dot: usize) -> bool {
    let head = masked[..dot].trim_end();
    let start = head
        .bytes()
        .rposition(|byte| !is_ident_byte(byte))
        .map_or(0, |at| at + 1);
    let name = &head[start..];
    // A field, a path or a method chain is not a bare binding.
    let prefix = head[..start].trim_end();
    if name.is_empty()
        || name.starts_with(|ch: char| ch.is_ascii_digit())
        || prefix.ends_with('.')
        || prefix.ends_with(':')
    {
        return false;
    }
    let Some(parsed) = parse_clean_source_file(raw) else {
        return false;
    };
    let tree = parsed.tree();
    let Some(function) = tree.syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let mut bindings = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pat| pat.name().is_some_and(|bound| bound.text() == name));
    let (Some(binding), None) = (bindings.next(), bindings.next()) else {
        return false;
    };
    let Some(parent) = binding.syntax().parent() else {
        return false;
    };
    if let Some(param) = ast::Param::cast(parent.clone()) {
        return param.ty().is_some_and(|ty| is_str_reference(&ty))
            && parent
                .ancestors()
                .find_map(ast::Fn::cast)
                .is_some_and(|owner| owner == function);
    }
    let Some(statement) = ast::LetStmt::cast(parent) else {
        return false;
    };
    let typed = match statement.ty() {
        Some(ty) => is_str_reference(&ty),
        None => matches!(
            statement.initializer(),
            Some(ast::Expr::Literal(literal))
                if matches!(literal.kind(), ast::LiteralKind::String(_))
        ),
    };
    // Visible at the call: after the statement, inside its block.
    typed
        && usize::from(statement.syntax().text_range().end()) <= dot
        && statement
            .syntax()
            .parent()
            .is_some_and(|block| dot < usize::from(block.text_range().end()))
}

/// Whether `ty` is written `&str`, with or without a lifetime.
fn is_str_reference(ty: &ast::Type) -> bool {
    let ast::Type::RefType(reference) = ty else {
        return false;
    };
    reference.mut_token().is_none()
        && reference
            .ty()
            .is_some_and(|inner| inner.syntax().text() == "str")
}

/// Whether the masked `source` declares or renames an item called `name`.
fn declares_name(masked: &str, name: &str) -> bool {
    let words: Vec<&str> = masked
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| {
        matches!(
            pair[0],
            "struct" | "enum" | "union" | "type" | "trait" | "as" | "mod"
        ) && pair[1] == name
    })
}

/// Macros that expand to no item and bind no name a later `T::..` path could
/// read.
const STD_EXPRESSION_MACROS: [&str; 15] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "format",
    "vec",
    "print",
    "println",
    "eprintln",
    "panic",
    "unreachable",
    "concat",
];

/// Whether an integration test of the owner's package names the owner's type
/// by exactly `use <lib>::T;`, and nothing else in its file can mean another
/// `T`.
fn integration_test_binds(
    test: &TestSummary,
    owner: &FunctionSummary,
    scopes: &[TestSummary],
    source: &str,
    impl_type: &str,
    index: &RustIndex,
) -> bool {
    let package = call_identity::package_key_in(index, &owner.file);
    if !call_identity::is_plain_integration_test(index, test)
        || call_identity::package_key_in(index, &test.file) != package
        || call_identity::source_may_splice_items(source, true)
        || !call_identity::file_attributes_preserve_items(index, &test.file)
        || !impl_is_unconditional(
            index,
            owner,
            &call_identity::library_root_path(package.as_deref()),
        )
        || owner_pin::workspace_type_name_count(impl_type, index) != 1
        || owner_pin::workspace_type_alias_declared(impl_type, index)
        || !library_root_declares(index, package.as_deref(), impl_type)
    {
        return false;
    }
    let names = crate::analysis::classify::owner_import_crate_names(
        index,
        Some(owner),
        &test.file,
        "from_str",
    );
    if names.is_empty()
        || !index
            .member_crates
            .import_names_are_plain(&owner.file, &names)
    {
        return false;
    }
    let std_macros_only = scopes.iter().all(|scope| {
        parse_clean_source_file(&scope.body).is_some_and(|parsed| {
            parsed.tree().syntax().descendants().all(|node| {
                match ast::MacroCall::cast(node.clone()) {
                    Some(call) => call.path().is_some_and(|path| {
                        STD_EXPRESSION_MACROS.contains(&path.syntax().text().to_string().as_str())
                    }),
                    None => !ast::Use::can_cast(node.kind()),
                }
            })
        })
    });
    std_macros_only && file_imports_only_library_type(source, impl_type, &names)
}

/// Whether no `cfg` can take the owner's impl out of the library: the impl
/// and its method are ungated and written at the top of an ungated file, and
/// every `mod` declaration on the way to that file is ungated, unremapped and
/// present. Coherence then allows no second `FromStr` impl for the type,
/// however one is written (a macro's included).
fn impl_is_unconditional(index: &RustIndex, owner: &FunctionSummary, root: &Path) -> bool {
    let gated = |attr: &str| attr.replace(' ', "").contains("cfg");
    if owner
        .attrs
        .iter()
        .chain(&owner.impl_attrs)
        .any(|attr| gated(attr))
    {
        return false;
    }
    let (Some(directory), Some(owner_facts)) = (root.parent(), index.files().get(&owner.file))
    else {
        return false;
    };
    let Some(owner_tree) = parse_clean_source_file(&owner_facts.data().source) else {
        return false;
    };
    // The owner's own method sits in an impl written at the file's top level.
    let source = &owner_facts.data().source;
    let line_of = |offset: usize| {
        source.get(..offset).map_or(0, |head| {
            head.bytes().filter(|&byte| byte == b'\n').count() + 1
        })
    };
    let top_level = owner_tree
        .tree()
        .syntax()
        .children()
        .filter_map(ast::Impl::cast)
        .filter_map(|item| item.assoc_item_list())
        .flat_map(|items| items.assoc_items())
        .any(|member| match member {
            ast::AssocItem::Fn(function) => function.name().is_some_and(|name| {
                let line = line_of(usize::from(name.syntax().text_range().start()));
                name.text() == owner.name.as_str()
                    && (owner.start_line..=owner.end_line).contains(&line)
            }),
            _ => false,
        });
    if !top_level || owner_pin::has_cfg_attr(&owner_tree.tree()) {
        return false;
    }
    if owner.file == root {
        return true;
    }
    let Ok(relative) = owner.file.strip_prefix(directory) else {
        return false;
    };
    let mut segments: Vec<String> = relative
        .with_extension("")
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    // Walk the chain from the root: each parent declares the next segment.
    let mut parent = root.to_path_buf();
    let mut folder = directory.to_path_buf();
    for segment in segments {
        let Some(parsed) = index
            .files()
            .get(&parent)
            .and_then(|facts| parse_clean_source_file(&facts.data().source))
        else {
            return false;
        };
        let tree = parsed.tree();
        if owner_pin::has_cfg_attr(&tree) && parent != root {
            return false;
        }
        let declared = tree
            .syntax()
            .children()
            .filter_map(ast::Module::cast)
            .find(|module| {
                module
                    .name()
                    .is_some_and(|name| name.text() == segment.as_str())
            });
        let plain = declared.is_some_and(|module| {
            module.item_list().is_none()
                && module
                    .attrs()
                    .all(|attr| !gated(&attr.syntax().text().to_string()))
                && module
                    .attrs()
                    .all(|attr| attr.simple_name().is_none_or(|name| name != "path"))
        });
        if !plain {
            return false;
        }
        let flat = folder.join(format!("{segment}.rs"));
        folder = folder.join(&segment);
        parent = if index.files().get(&flat).is_some() {
            flat
        } else {
            folder.join("mod.rs")
        };
    }
    true
}

/// Whether the library root of `package` declares `name` as a plain, `pub`,
/// ungated data type at its top level, so `<lib>::name` is that declaration.
fn library_root_declares(index: &RustIndex, package: Option<&str>, name: &str) -> bool {
    let root = call_identity::library_root_path(package);
    let Some(parsed) = index
        .files()
        .get(&root)
        .and_then(|facts| parse_clean_source_file(&facts.data().source))
    else {
        return false;
    };
    let tree = parsed.tree();
    tree.syntax()
        .children()
        .filter_map(ast::Adt::cast)
        .any(|data| {
            data.generic_param_list().is_none()
                && data.name().is_some_and(|declared| declared.text() == name)
                && data
                    .visibility()
                    .is_some_and(|visibility| visibility.syntax().text() == "pub")
                && data
                    .attrs()
                    .all(|attr| attr.simple_name().is_none_or(|simple| simple != "cfg"))
        })
}

/// Whether `source` imports `name` exactly once, as `<crate>::name` at the
/// file's top level, declares nothing else called `name` or like the crate,
/// and holds no item-position macro or `extern crate`.
fn file_imports_only_library_type(
    source: &str,
    name: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    let masked = mask_comments_and_strings(source);
    if declares_name(&masked, "str") {
        return false;
    }
    let Some(parsed) = parse_clean_source_file(source) else {
        return false;
    };
    let tree = parsed.tree();
    let mut imports = 0usize;
    for node in tree.syntax().descendants() {
        if let Some(declared) = ast::Name::cast(node.clone()) {
            let text = declared.text();
            if text == name || crate_names.contains(&text.to_string()) {
                return false;
            }
        }
        if ast::ExternCrate::can_cast(node.kind()) || ast::MacroRules::can_cast(node.kind()) {
            return false;
        }
        if ast::MacroCall::can_cast(node.kind())
            && node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST | SyntaxKind::MACRO_ITEMS
                )
            })
        {
            return false;
        }
        let Some(leaf) = ast::UseTree::cast(node) else {
            continue;
        };
        if leaf.use_tree_list().is_some() || leaf.star_token().is_some() {
            continue;
        }
        // The leaf's full path, outermost segment first.
        let mut segments = Vec::new();
        for tree in leaf.syntax().ancestors().filter_map(ast::UseTree::cast) {
            if let Some(path) = tree.path() {
                let written = path.syntax().text().to_string();
                segments.splice(
                    0..0,
                    written
                        .split("::")
                        .map(|segment| segment.trim().to_string())
                        .filter(|segment| !segment.is_empty()),
                );
            }
        }
        if segments.last().is_none_or(|last| last != name) {
            continue;
        }
        let plain = leaf.rename().is_none()
            && segments.len() == 2
            && crate_names.contains(&segments[0])
            && leaf
                .syntax()
                .ancestors()
                .find_map(ast::Use::cast)
                .is_some_and(|item| {
                    item.attrs().next().is_none()
                        && item
                            .syntax()
                            .parent()
                            .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE)
                });
        if !plain {
            return false;
        }
        imports += 1;
    }
    imports == 1
}

/// Whether `assertion` of a test that reaches the `from_str` owner only by
/// `.parse::<T>()` compares something other than that parse's result. The
/// name-based readings that tie an assertion to an owner call see none here,
/// so without this a shared type name in an unrelated assertion would confirm
/// the changed value. A test that spells the type's own `from_str` keeps
/// those readings.
pub(super) fn assertion_misses_parse_result(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion_line: usize,
    assertion_text: &str,
) -> bool {
    let Some(impl_type) = from_str_impl_type(owner) else {
        return false;
    };
    let mut from_str_calls = test
        .calls
        .iter()
        .filter(|call| call.name == "from_str")
        .peekable();
    if from_str_calls.peek().is_some() {
        let crate_names = crate::analysis::classify::owner_import_crate_names(
            index,
            Some(owner),
            &test.file,
            "from_str",
        );
        if from_str_calls.any(|call| spells_from_str_of(&call.text, impl_type, &crate_names)) {
            return false;
        }
    }
    let scopes = parse_scopes(test, index);
    if scopes
        .iter()
        .all(|scope| linked_parse_sites(test, scope, impl_type).is_empty())
    {
        return false;
    }
    // The body that holds the assertion: the test's, or a lending helper's.
    let holder = scopes
        .iter()
        .find(|scope| (scope.start_line..=scope.end_line).contains(&assertion_line));
    !holder
        .is_some_and(|scope| compares_parse_result(index, test, scope, assertion_text, impl_type))
}

/// Whether `text` writes a path to the `from_str` of the type named exactly
/// `impl_type`: `T::from_str`, `<T>::from_str` or `<T as FromStr>::from_str`.
/// The type is a whole path segment, so `BigT` is another type, and a
/// qualified path must start at `crate`, `self`, `super` or the owner's crate.
fn spells_from_str_of(
    text: &str,
    impl_type: &str,
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    let masked = mask_comments_and_strings(text);
    let tokens = path_tokens(&masked);
    // Whether `segments` is written as a path that ends at the owner's type.
    let names_owner = |segments: &[&str]| {
        segments.last() == Some(&impl_type)
            && (segments.len() == 1
                || matches!(segments[0], "crate" | "self" | "super")
                || crate_names.contains(segments[0]))
    };
    tokens.iter().enumerate().any(|(at, &token)| {
        if token != "from_str" || at < 2 || tokens[at - 1] != "::" {
            return false;
        }
        let qualifier = &tokens[..at - 1];
        if qualifier.last() != Some(&">") {
            let start = qualifier
                .iter()
                .rposition(|&token| token != "::" && !is_path_word(token))
                .map_or(0, |before| before + 1);
            // `<X as Y>::T::from_str` names an associated item, not `T`.
            if start > 0 && qualifier[start - 1] == ">" && qualifier.get(start) == Some(&"::") {
                return false;
            }
            return names_owner(&path_segments(&qualifier[start..]));
        }
        let mut depth = 0usize;
        let Some(open) = qualifier.iter().rposition(|&token| {
            depth = match token {
                ">" => depth + 1,
                "<" => depth.saturating_sub(1),
                _ => depth,
            };
            depth == 0
        }) else {
            return false;
        };
        let inner = &qualifier[open + 1..qualifier.len() - 1];
        let (self_ty, trait_ty) = match inner.iter().position(|&token| token == "as") {
            Some(split) => (&inner[..split], Some(&inner[split + 1..])),
            None => (inner, None),
        };
        self_ty
            .iter()
            .all(|&token| token == "::" || is_path_word(token))
            && names_owner(&path_segments(self_ty))
            && trait_ty.is_none_or(|trait_ty| {
                is_from_str_trait(trait_ty.concat().trim_start_matches("::"))
            })
    })
}

/// Identifiers (without a raw `r#`), `::` and single punctuation of `masked`.
fn path_tokens(masked: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = masked.trim_start();
    while let Some(first) = rest.chars().next() {
        let body = rest.strip_prefix("r#").unwrap_or(rest);
        let word = body
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(body.len());
        let (token, after) = if word > 0 {
            body.split_at(word)
        } else if let Some(after) = rest.strip_prefix("::") {
            ("::", after)
        } else {
            rest.split_at(first.len_utf8())
        };
        tokens.push(token);
        rest = after.trim_start();
    }
    tokens
}

fn is_path_word(token: &str) -> bool {
    token != "as" && token.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
}

fn path_segments<'a>(tokens: &[&'a str]) -> Vec<&'a str> {
    tokens
        .iter()
        .copied()
        .filter(|&token| token != "::")
        .collect()
}

/// Whether one compared operand of `assertion_text` is the value of a linked
/// parse in `scope` and the other is shown to be parse-free.
fn compares_parse_result(
    index: &RustIndex,
    test: &TestSummary,
    scope: &TestSummary,
    assertion_text: &str,
    impl_type: &str,
) -> bool {
    let sites = linked_parse_sites(test, scope, impl_type);
    if sites.is_empty() {
        return false;
    }
    // The receivers of the linked sites, as written, whose value is known: a
    // literal, or a binding a literal reaches.
    let receivers: Vec<&str> = sites
        .iter()
        .filter_map(|&dot| receiver_text(&scope.body, dot))
        .filter(|receiver| receiver_value_is_known(test, scope, receiver))
        .collect();
    let locals = parse_locals(&scope.body, &receivers, impl_type);
    let Some((name, operands)) = macro_operands(assertion_text) else {
        // A smoke `unwrap`/`expect` line is its own, weak, oracle.
        let line = compact(assertion_text);
        return receivers.iter().any(|receiver| {
            let parse = compact(&format!("{receiver}.parse::<{impl_type}>()"));
            // The whole receiver: `s` is not the tail of `others` or `a.s`.
            line.match_indices(&parse).any(|(at, _)| {
                !line[..at]
                    .ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':'))
            })
        });
    };
    let equality = name.ends_with("_eq") || name.ends_with("_ne");
    let compared = operands.iter().take(if equality { 2 } else { 1 });
    let mut results = 0usize;
    let mut others_parse_free = true;
    for operand in compared {
        if operand_is_parse_result(operand, &receivers, &locals, impl_type, !equality) {
            results += 1;
        } else if equality {
            others_parse_free &= ParseFree::of(index, test, scope).is_some_and(|free| {
                operand_expression(operand).is_some_and(|expression| free.holds(&expression, 0))
            });
        }
    }
    results == 1 && others_parse_free
}

/// The values of one body that are shown to be built without a parse: literals,
/// tuple-struct and variant constructors and paths that are no local, a
/// non-`mut` local bound once to such a value, and a lending helper's
/// parameter that every call in the test body fills with one. Anything else (a
/// call, a macro, a pattern or loop binding, a closure parameter, a `mut`,
/// rebound or deferred local) is not established, so it keeps the admission off.
struct ParseFree<'a> {
    index: &'a RustIndex,
    test: &'a TestSummary,
    scope: &'a TestSummary,
    function: ast::Fn,
}

/// Longest chain of bindings [`ParseFree`] follows.
const BINDING_DEPTH: usize = 8;

impl<'a> ParseFree<'a> {
    fn of(index: &'a RustIndex, test: &'a TestSummary, scope: &'a TestSummary) -> Option<Self> {
        let function = parse_clean_source_file(&scope.body)?
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        Some(Self {
            index,
            test,
            scope,
            function,
        })
    }

    fn holds(&self, expression: &ast::Expr, depth: usize) -> bool {
        let free = |inner: Option<ast::Expr>| inner.is_some_and(|inner| self.holds(&inner, depth));
        match expression {
            ast::Expr::Literal(_) => true,
            ast::Expr::ParenExpr(paren) => free(paren.expr()),
            ast::Expr::RefExpr(reference) => free(reference.expr()),
            ast::Expr::PrefixExpr(prefix) => free(prefix.expr()),
            ast::Expr::CastExpr(cast) => free(cast.expr()),
            ast::Expr::FieldExpr(field) => free(field.expr()),
            ast::Expr::BinExpr(binary) => free(binary.lhs()) && free(binary.rhs()),
            ast::Expr::TupleExpr(tuple) => tuple.fields().all(|field| self.holds(&field, depth)),
            ast::Expr::ArrayExpr(array) => array
                .syntax()
                .children()
                .filter_map(ast::Expr::cast)
                .all(|element| self.holds(&element, depth)),
            ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|list| {
                list.spread()
                    .is_none_or(|spread| self.holds(&spread, depth))
                    && list.fields().all(|field| match field.expr() {
                        Some(value) => self.holds(&value, depth),
                        None => false,
                    })
            }),
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref()
                    .is_some_and(|name| matches!(name.text(), "to_string" | "to_owned" | "clone"))
                    && call.generic_arg_list().is_none()
                    && call
                        .arg_list()
                        .is_some_and(|list| list.args().next().is_none())
                    && free(call.receiver())
            }
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return false;
                };
                let written = compact(&callee.syntax().text().to_string());
                let name = written.rsplit("::").next().unwrap_or_default();
                // `Size(7)`, `Ok(..)`, `Error::Bad(..)`: constructors by
                // their case, unless the workspace has a function so named.
                let constructor = name.starts_with(|ch: char| ch.is_ascii_uppercase())
                    && !self.binds(&written)
                    && !self
                        .index
                        .functions()
                        .iter()
                        .any(|function| function.name == name);
                (constructor || written == "String::from")
                    && call
                        .arg_list()
                        .is_some_and(|list| list.args().all(|arg| self.holds(&arg, depth)))
            }
            ast::Expr::PathExpr(path) => {
                let written = compact(&path.syntax().text().to_string());
                if self.binds(&written) {
                    return depth < BINDING_DEPTH && self.binding_holds(&written, depth + 1);
                }
                // A lower-case name the body does not bind may be bound by a
                // macro; a constant or unit constructor is upper-case.
                written.contains("::")
                    || written.starts_with(|ch: char| ch.is_ascii_uppercase())
                        && !self.declares_static(&written)
            }
            _ => false,
        }
    }

    fn patterns(&self, name: &str) -> impl Iterator<Item = ast::IdentPat> {
        self.function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(move |pat| pat.name().is_some_and(|bound| bound.text() == name))
    }

    fn binds(&self, name: &str) -> bool {
        self.patterns(name).next().is_some()
    }

    /// Whether the test's file declares a `static` of that name, whose lazy
    /// value may come from a parse.
    fn declares_static(&self, name: &str) -> bool {
        self.index
            .files()
            .get(&self.test.file)
            .is_some_and(|facts| {
                let masked = mask_comments_and_strings(&facts.data().source);
                let words: Vec<&str> = masked
                    .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .filter(|word| !word.is_empty())
                    .collect();
                words
                    .windows(2)
                    .any(|pair| matches!(pair[0], "static" | "ref") && pair[1] == name)
            })
    }

    fn binding_holds(&self, name: &str, depth: usize) -> bool {
        let mut patterns = self.patterns(name);
        let (Some(pattern), None) = (patterns.next(), patterns.next()) else {
            return false;
        };
        if pattern.mut_token().is_some() {
            return false;
        }
        let Some(parent) = pattern.syntax().parent() else {
            return false;
        };
        if let Some(statement) = ast::LetStmt::cast(parent.clone()) {
            return statement
                .initializer()
                .is_some_and(|value| self.holds(&value, depth));
        }
        helper_param_position(&self.function, &parent).is_some_and(|position| {
            self.scope.start_line != self.test.start_line && self.arguments_hold(position, depth)
        })
    }

    /// Whether the test body calls the helper only in ways that are read here,
    /// each filling `position` with a parse-free value.
    fn arguments_hold(&self, position: usize, depth: usize) -> bool {
        let Some(caller) = ParseFree::of(self.index, self.test, self.test) else {
            return false;
        };
        let name = self.scope.name.as_str();
        let calls: Vec<ast::CallExpr> = caller
            .function
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .filter(|call| {
                call.expr()
                    .is_some_and(|callee| callee.syntax().text() == name)
            })
            .collect();
        // A call inside a macro has no node; it is an unread argument.
        let masked = mask_comments_and_strings(&self.test.body);
        let tokens = path_tokens(&masked);
        let written = tokens
            .windows(2)
            .filter(|pair| pair[0] == name && pair[1] == "(")
            .count();
        !calls.is_empty()
            && calls.len() == written
            && calls.iter().all(|call| {
                call.arg_list()
                    .and_then(|list| list.args().nth(position))
                    .is_some_and(|argument| caller.holds(&argument, depth))
            })
    }
}

/// The position of the parameter whose pattern sits under `parent` in
/// `function`'s own list. A closure parameter has none.
fn helper_param_position(function: &ast::Fn, parent: &ra_ap_syntax::SyntaxNode) -> Option<usize> {
    function
        .param_list()?
        .params()
        .position(|param| param.syntax() == parent)
}

/// `text` without whitespace.
fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// The receiver written before the `.` at byte `dot`: a string literal or a
/// bare identifier.
fn receiver_text(body: &str, dot: usize) -> Option<&str> {
    let head = body.get(..dot)?.trim_end();
    if head.ends_with(['"', '#']) {
        return crate::analysis::extract::string_literal_spans(body)
            .into_iter()
            .filter(|&(open, close, _)| open < head.len() && close < head.len())
            .max_by_key(|&(open, _, _)| open)
            .map(|(open, _, is_raw)| {
                let start = if is_raw {
                    head[..open].rfind('r').unwrap_or(open)
                } else {
                    open
                };
                &head[start..]
            });
    }
    let start = head
        .bytes()
        .rposition(|byte| !is_ident_byte(byte))
        .map_or(0, |at| at + 1);
    Some(&head[start..])
}

/// Whether a linked receiver holds a value the source spells: a string
/// literal, a `let` of one, or a parameter of the lending helper that a call
/// in the test body fills with one. A value the test computes (`&n.to_string()`)
/// is not known, so its assertion stays unconfirmed.
fn receiver_value_is_known(test: &TestSummary, scope: &TestSummary, receiver: &str) -> bool {
    if receiver.ends_with(['"', '#']) {
        return true;
    }
    let Some(parsed) = parse_clean_source_file(&scope.body) else {
        return false;
    };
    let tree = parsed.tree();
    let Some(pat) = tree
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .find(|pat| pat.name().is_some_and(|name| name.text() == receiver))
    else {
        return false;
    };
    // A `mut` binding may no longer hold what the source gave it.
    if pat.mut_token().is_some() {
        return false;
    }
    let Some(parent) = pat.syntax().parent() else {
        return false;
    };
    if let Some(statement) = ast::LetStmt::cast(parent.clone()) {
        return statement.initializer().is_some_and(is_string_literal);
    }
    let Some(position) = tree
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| helper_param_position(&function, &parent))
    else {
        return false;
    };
    if scope.start_line == test.start_line {
        return false;
    }
    let Some(body) = parse_clean_source_file(&test.body) else {
        return false;
    };
    body.tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| {
            call.expr()
                .is_some_and(|callee| callee.syntax().text() == scope.name.as_str())
        })
        .any(|call| {
            call.arg_list()
                .and_then(|list| list.args().nth(position))
                .is_some_and(is_string_literal)
        })
}

fn is_string_literal(expression: ast::Expr) -> bool {
    matches!(
        expression,
        ast::Expr::Literal(literal) if matches!(literal.kind(), ast::LiteralKind::String(_))
    )
}

/// Names bound once in `body` by `let` to the value of a linked parse.
fn parse_locals(body: &str, receivers: &[&str], impl_type: &str) -> Vec<String> {
    let Some(parsed) = parse_clean_source_file(body) else {
        return Vec::new();
    };
    let tree = parsed.tree();
    let patterns: Vec<ast::IdentPat> = tree
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .collect();
    let name_of = |pat: &ast::IdentPat| pat.name().map(|name| name.text().to_string());
    patterns
        .iter()
        .filter_map(|pat| {
            let statement = pat.syntax().parent().and_then(ast::LetStmt::cast)?;
            let name = name_of(pat)?;
            let once = patterns
                .iter()
                .filter(|other| name_of(other).as_deref() == Some(name.as_str()))
                .count()
                == 1;
            (once
                && pat.mut_token().is_none()
                && expression_is_parse_result(
                    &statement.initializer()?,
                    receivers,
                    &[],
                    impl_type,
                    false,
                ))
            .then_some(name)
        })
        .collect()
}

/// The macro name and top-level arguments of `name!(a, b, ..)`.
fn macro_operands(text: &str) -> Option<(String, Vec<String>)> {
    let masked = mask_comments_and_strings(text);
    let bang = masked.find('!')?;
    let name = masked[..bang].trim();
    if name.is_empty() || !name.bytes().all(|byte| is_ident_byte(byte) || byte == b':') {
        return None;
    }
    let open = bang + 1 + masked[bang + 1..].find(['(', '[', '{'])?;
    let mut depth = 0usize;
    let mut start = open + 1;
    let mut operands = Vec::new();
    for (at, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let last = text.get(start..at)?.trim();
                    if !last.is_empty() {
                        operands.push(last.to_string());
                    }
                    return Some((name.to_string(), operands));
                }
            }
            // A turbofish `<A, B>` is never an argument separator here:
            // the admitted one holds a single name.
            b',' if depth == 1 => {
                operands.push(text.get(start..at)?.trim().to_string());
                start = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// Whether the operand text is the value of a linked parse, possibly
/// unwrapped, projected, or (under `assert!`) tested by `matches!`,
/// `is_ok` or `is_err`.
fn operand_is_parse_result(
    operand: &str,
    receivers: &[&str],
    locals: &[String],
    impl_type: &str,
    boolean: bool,
) -> bool {
    if boolean && let Some((name, arguments)) = macro_operands(operand) {
        return name == "matches"
            && arguments.first().is_some_and(|scrutinee| {
                operand_is_parse_result(scrutinee, receivers, locals, impl_type, false)
            });
    }
    operand_expression(operand).is_some_and(|expression| {
        expression_is_parse_result(&expression, receivers, locals, impl_type, boolean)
    })
}

/// The operand text read as one expression.
fn operand_expression(operand: &str) -> Option<ast::Expr> {
    let wrapped = format!("fn ripr_operand() {{ let _ = {operand}; }}");
    parse_clean_source_file(&wrapped)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()
}

fn expression_is_parse_result(
    expression: &ast::Expr,
    receivers: &[&str],
    locals: &[String],
    impl_type: &str,
    boolean: bool,
) -> bool {
    let inner = |expression: Option<ast::Expr>, boolean: bool| {
        expression.is_some_and(|expression| {
            expression_is_parse_result(&expression, receivers, locals, impl_type, boolean)
        })
    };
    match expression {
        ast::Expr::MethodCallExpr(call) => {
            let Some(method) = call.name_ref().map(|name| name.text().to_string()) else {
                return false;
            };
            if method == "parse" {
                let turbofish = call
                    .generic_arg_list()
                    .map(|list| compact(&list.syntax().text().to_string()));
                return turbofish == Some(format!("::<{impl_type}>"))
                    && call
                        .arg_list()
                        .is_some_and(|list| list.args().next().is_none())
                    && call.receiver().is_some_and(|receiver| {
                        receivers.contains(&receiver.syntax().text().to_string().as_str())
                    });
            }
            let kept = matches!(
                method.as_str(),
                "unwrap" | "expect" | "unwrap_err" | "expect_err" | "to_string"
            ) || boolean && matches!(method.as_str(), "is_ok" | "is_err");
            kept && inner(call.receiver(), false)
        }
        ast::Expr::FieldExpr(field) => inner(field.expr(), false),
        ast::Expr::TryExpr(tried) => inner(tried.expr(), false),
        ast::Expr::ParenExpr(paren) => inner(paren.expr(), boolean),
        ast::Expr::RefExpr(reference) => inner(reference.expr(), boolean),
        ast::Expr::PathExpr(path) => {
            let written = path.syntax().text().to_string();
            locals.contains(&written)
        }
        _ => false,
    }
}

/// Whether `after` (the text that follows `.parse`) is `::<T>()`, allowing
/// whitespace between tokens.
fn turbofish_names_only(after: &str, impl_type: &str) -> bool {
    let Some(rest) = after.trim_start().strip_prefix("::") else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('<') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix(impl_type) else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('>') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('(') else {
        return false;
    };
    rest.trim_start().starts_with(')')
}

/// Whether the receiver that ends just before byte `dot` is a whole plain or
/// raw string literal of `raw`, read from the shared masking scan's literal
/// spans. A byte or C string (`b".."`, `br".."`, `c".."`) is masked the same
/// way but is no `&str`: a user trait may give it a `parse` method, so a
/// literal with any prefix but a raw `r` is refused.
fn receiver_is_string_literal(raw: &str, dot: usize) -> bool {
    let Some(head) = raw.get(..dot) else {
        return false;
    };
    let receiver_end = head.trim_end().len();
    let bytes = raw.as_bytes();
    crate::analysis::extract::string_literal_spans(raw)
        .into_iter()
        .any(|(open, close, is_raw)| {
            let (start, end) = if is_raw {
                // `r#"..."#`: the hashes between `r` and the opening quote
                // also close the literal.
                let hashes = bytes[..open]
                    .iter()
                    .rev()
                    .take_while(|&&byte| byte == b'#')
                    .count();
                let Some(r_at) = open.checked_sub(hashes + 1) else {
                    return false;
                };
                if bytes[r_at] != b'r' {
                    return false;
                }
                (r_at, close + 1 + hashes)
            } else {
                (open, close + 1)
            };
            end == receiver_end && (start == 0 || !is_ident_byte(bytes[start - 1]))
        })
}

#[cfg(test)]
mod tests;
