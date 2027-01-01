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
//! says nothing about the owner. The other operand may not call something on
//! the parsed input (`Size::from("7")`, `"7".into()`), which can be the same
//! parse, nor, for a change that names the error type, name that type only in
//! a type argument or a projected-away element.
//!
//! The admission withholds only from the links #5334 added here. A literal
//! receiver in a same-file test body was related before them
//! ([`main_reads_parse`]) and reads as it did.
//!
//! This only relates the test to the owner. Whether its assertion reveals a
//! wrong result stays with the ordinary oracle pipeline; nothing here raises
//! a class.

use ra_ap_syntax::{
    AstNode, SyntaxKind, ast,
    ast::{HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName, HasVisibility},
};

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::equality_dispatch::{
    impl_header, plain_type_name, std_trait_is_unshadowed, type_scope_is_clear,
};
use super::operator_dispatch::{file_is_clear, stringified_ranges};
use super::{FunctionSummary, RustIndex, TestSummary, is_ident_byte, mask_comments_and_strings};
use crate::analysis::classify::{call_identity, helper_transfer, owner_pin};
use crate::analysis::syntax::parse_clean_source_file;

/// Linked parse sites and one parsed scope body for parse-result assertion
/// admission (#22234). Built once per (owner, test, impl type) and reused for
/// every assertion line of that related test.
pub(in crate::analysis::classify) struct ParseScopePrep {
    pub(super) summary: TestSummary,
    sites: Vec<usize>,
    receivers: Vec<String>,
    locals: Vec<String>,
    inputs: BTreeSet<String>,
    tree: Arc<ra_ap_syntax::Parse<ast::SourceFile>>,
}

pub(in crate::analysis::classify) struct ParseAssertionPrep {
    scopes: Vec<ParseScopePrep>,
}

impl ParseAssertionPrep {
    fn holder_for_line(&self, assertion_line: usize) -> Option<&ParseScopePrep> {
        self.scopes.iter().find(|scope| {
            (scope.summary.start_line..=scope.summary.end_line).contains(&assertion_line)
        })
    }

    fn has_linked_sites(&self) -> bool {
        !self.scopes.is_empty()
    }
}

fn build_parse_assertion_prep(
    index: &RustIndex,
    test: &TestSummary,
    impl_type: &str,
) -> ParseAssertionPrep {
    let mut scopes = Vec::new();
    for scope in parse_scopes(test, index) {
        let sites = linked_parse_sites(test, &scope, impl_type);
        if sites.is_empty() {
            continue;
        }
        let Some(tree) = parse_clean_source_file(&scope.body).map(Arc::new) else {
            continue;
        };
        let receivers: Vec<String> = sites
            .iter()
            .filter_map(|&dot| receiver_text(&scope.body, dot))
            .filter(|receiver| receiver_value_is_known(test, &scope, receiver))
            .map(str::to_string)
            .collect();
        let receiver_refs: Vec<&str> = receivers.iter().map(String::as_str).collect();
        let locals = parse_locals(&scope.body, &receiver_refs, impl_type);
        let inputs = parse_inputs(test, &scope, &receiver_refs);
        scopes.push(ParseScopePrep {
            summary: scope,
            sites,
            receivers,
            locals,
            inputs,
            tree,
        });
    }
    ParseAssertionPrep { scopes }
}

fn parse_assertion_prep(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    impl_type: &str,
) -> Arc<ParseAssertionPrep> {
    let key = format!(
        "parse_assert:{}:{}:{}:{}:{}",
        owner.id.0,
        test.file.display(),
        test.start_line,
        test.name,
        impl_type
    );
    index
        .call_identity_memos
        .parse_assertion_prep(key, || build_parse_assertion_prep(index, test, impl_type))
}

/// The `str::parse` reading of an owner.
pub(super) struct ParseOwner<'a> {
    /// Self type of the `FromStr` impl (`Version`).
    impl_type: &'a str,
    /// File-level refusals are the same for every test of the owner's file,
    /// so they are computed once per owner on first use.
    file_level_clear: std::cell::OnceCell<bool>,
    /// What an integration-test file binds, per file: every one of its tests
    /// asks, and each ask parses the whole file.
    integration_files: std::cell::RefCell<std::collections::BTreeMap<PathBuf, bool>>,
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
        integration_files: Default::default(),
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
    if same_file && main_reads_parse(test, owner, impl_type, source, index) {
        return true;
    }
    let scopes: Vec<TestSummary> = parse_scopes(test, index)
        .into_iter()
        .filter(|scope| !linked_parse_sites(test, scope, impl_type).is_empty())
        .collect();
    if scopes.is_empty() {
        return false;
    }
    if !same_file {
        return integration_test_binds(test, owner, parse, &scopes, source, index);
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

/// The reading that predates the other links of this module: a literal
/// receiver in the body of a test in the owner's own file. Its assertions are
/// read by the ordinary pipeline alone, so the admission never withholds from
/// it. Answered once per (owner, test).
fn main_reads_parse(
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
    source: &str,
    index: &RustIndex,
) -> bool {
    let memos = &index.call_identity_memos;
    let file = test.file.display();
    test.file == owner.file
        && memos.memo_flag(
            format!("parse_literal:{}:{file}:{}", owner.id.0, test.start_line),
            || {
                linked_parse_sites(test, test, impl_type)
                    .into_iter()
                    .any(|dot| receiver_is_string_literal(&test.body, dot))
                    && type_scope_is_clear(test, owner, source, impl_type, index)
                    && memos.memo_flag(format!("parse_file_clear:{}", owner.id.0), || {
                        file_is_clear(source, owner, impl_type, index)
                    })
            },
        )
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
/// `T`. Only the macro check depends on the test; the rest reads the file and
/// is answered once per file.
fn integration_test_binds(
    test: &TestSummary,
    owner: &FunctionSummary,
    parse: &ParseOwner<'_>,
    scopes: &[TestSummary],
    source: &str,
    index: &RustIndex,
) -> bool {
    let known = parse.integration_files.borrow().get(&test.file).copied();
    let file_binds = known.unwrap_or_else(|| {
        let binds = integration_file_binds(test, owner, source, parse.impl_type, index);
        parse
            .integration_files
            .borrow_mut()
            .insert(test.file.clone(), binds);
        binds
    });
    file_binds && std_macros_only(scopes, Some(source))
}

/// The part of [`integration_test_binds`] that reads only the test's file and
/// the owner.
fn integration_file_binds(
    test: &TestSummary,
    owner: &FunctionSummary,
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
    !names.is_empty()
        && index
            .member_crates
            .import_names_are_plain(&owner.file, &names)
        && file_imports_only_library_type(source, impl_type, &names)
}

/// Whether `path` names one [`STD_EXPRESSION_MACROS`] macro: bare or under an
/// unproved `std`/`core` root (`::std::assert_eq!`, `core :: format !`).
fn is_std_expression_macro_path(
    path: &ast::Path,
    call: &ast::MacroCall,
    file_root: Option<&ra_ap_syntax::SyntaxNode>,
) -> bool {
    let path_compact: String = path
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    let leaf = path_compact
        .rsplit("::")
        .next()
        .filter(|leaf| !leaf.is_empty())
        .unwrap_or(path_compact.as_str());
    if !STD_EXPRESSION_MACROS.contains(&leaf) {
        return false;
    }
    if path_compact == leaf {
        return true;
    }
    let proof_root = file_root.unwrap_or_else(|| call.syntax());
    crate::analysis::syntax::ra::std_macro_root_is_unrebound(&path_compact, proof_root)
}

/// Whether the bodies expand only [`STD_EXPRESSION_MACROS`] and import nothing.
pub(in crate::analysis::classify::related_tests) fn std_macros_only(
    scopes: &[TestSummary],
    file_source: Option<&str>,
) -> bool {
    let file_root = file_source
        .and_then(parse_clean_source_file)
        .map(|parsed| parsed.tree().syntax().clone());
    scopes.iter().all(|scope| {
        parse_clean_source_file(&scope.body).is_some_and(|parsed| {
            parsed.tree().syntax().descendants().all(|node| {
                match ast::MacroCall::cast(node.clone()) {
                    Some(call) => call.path().is_some_and(|path| {
                        is_std_expression_macro_path(&path, &call, file_root.as_ref())
                    }),
                    None => !ast::Use::can_cast(node.kind()),
                }
            })
        })
    })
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
    changed_expression: &str,
) -> bool {
    let Some(impl_type) = from_str_impl_type(owner) else {
        return false;
    };
    if index
        .files()
        .get(&test.file)
        .is_some_and(|facts| main_reads_parse(test, owner, impl_type, &facts.data().source, index))
    {
        return false;
    }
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
        let module = owner_module_path(&owner.file);
        if from_str_calls
            .any(|call| spells_from_str_of(&call.text, impl_type, &module, &crate_names))
        {
            return false;
        }
    }
    let prep = parse_assertion_prep(index, owner, test, impl_type);
    if !prep.has_linked_sites() {
        return false;
    }
    // The body that holds the assertion: the test's, or a lending helper's.
    let holder = prep.holder_for_line(assertion_line);
    // The error type, when the change names it: an expected value that names
    // it only aside can then pass for a pin of the changed variant.
    let error_type = declared_error_type(owner, index)
        .filter(|name| names_word(&mask_comments_and_strings(changed_expression), name));
    !holder.is_some_and(|scope| {
        compares_parse_result(
            index,
            test,
            scope,
            assertion_text,
            impl_type,
            error_type.as_deref(),
        )
    })
}

fn names_word(masked: &str, name: &str) -> bool {
    masked
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|word| word == name)
}

/// The last segment of the `type Err = ..;` of the owner's impl, when the
/// workspace declares a type of that name.
fn declared_error_type(owner: &FunctionSummary, index: &RustIndex) -> Option<String> {
    let key = format!("parse_owner_error:{}", owner.id.0);
    index
        .call_identity_memos
        .parse_owner_error_type(key, || declared_error_type_uncached(owner, index))
}

fn declared_error_type_uncached(owner: &FunctionSummary, index: &RustIndex) -> Option<String> {
    let facts = index.files().get(&owner.file)?;
    let source = &facts.data().source;
    let tree = parse_clean_source_file(source)?.tree();
    let line_of = |offset: usize| {
        source.get(..offset).map_or(0, |head| {
            head.bytes().filter(|&byte| byte == b'\n').count() + 1
        })
    };
    let item = tree
        .syntax()
        .descendants()
        .filter_map(ast::Impl::cast)
        .find(|item| {
            let range = item.syntax().text_range();
            line_of(usize::from(range.start())) <= owner.start_line
                && owner.end_line <= line_of(usize::from(range.end()))
        })?;
    let alias = item
        .assoc_item_list()?
        .assoc_items()
        .find_map(|member| match member {
            ast::AssocItem::TypeAlias(alias)
                if alias.name().is_some_and(|name| name.text() == "Err") =>
            {
                Some(alias)
            }
            _ => None,
        })?;
    let ast::Type::PathType(written) = alias.ty()? else {
        return None;
    };
    let name = segment_names(&written.path()?)?.pop()?;
    (owner_pin::workspace_type_name_count(&name, index) > 0).then_some(name)
}

/// Whether the expected `operand`, with the initializers of the locals it
/// reads, names `error_type` only in a type argument or in the base of a field
/// or index projection, never in a value that is compared.
fn names_error_only_aside(operand: &ast::Expr, function: &ast::Fn, error_type: &str) -> bool {
    let initializers = function
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|statement| {
            let Some(ast::Pat::IdentPat(bound)) = statement.pat() else {
                return false;
            };
            bound.name().is_some_and(|bound| {
                operand
                    .syntax()
                    .descendants()
                    .filter_map(ast::NameRef::cast)
                    .any(|read| read.text() == bound.text())
            })
        })
        .filter_map(|statement| statement.initializer());
    let (mut compared, mut aside) = (false, false);
    for expression in std::iter::once(operand.clone()).chain(initializers) {
        for name in expression
            .syntax()
            .descendants()
            .filter_map(ast::NameRef::cast)
            .filter(|name| name.text() == error_type)
        {
            let projected_away = name.syntax().ancestors().any(|node| {
                ast::GenericArgList::can_cast(node.kind())
                    || ast::FieldExpr::can_cast(node.kind())
                    || ast::IndexExpr::can_cast(node.kind())
            });
            if projected_away {
                aside = true;
            } else {
                compared = true;
            }
        }
    }
    aside && !compared
}

/// Whether `text` writes a path to the `from_str` of the type named exactly
/// `impl_type`: `T::from_str`, `<T>::from_str` or `<T as FromStr>::from_str`.
/// The type is a whole path segment, so `BigT` is another type, and a
/// qualified path must start at `crate`, `self`, `super` or the owner's crate
/// and name either no module or `module`, the owner file's own module path.
/// Re-exports and inline modules are not resolved, so such a path does not
/// count.
fn spells_from_str_of(
    text: &str,
    impl_type: &str,
    module: &[String],
    crate_names: &std::collections::BTreeSet<String>,
) -> bool {
    let masked = mask_comments_and_strings(text);
    let tokens = path_tokens(&masked);
    // Whether `segments` is written as a path that ends at the owner's type.
    let names_owner = |segments: &[&str]| {
        let Some((&last, prefix)) = segments.split_last() else {
            return false;
        };
        let rooted = |segment: &str| matches!(segment, "crate" | "self" | "super");
        if last != impl_type {
            return false;
        }
        let Some((&first, rest)) = prefix.split_first() else {
            return true;
        };
        if !rooted(first) && !crate_names.contains(first) {
            return false;
        }
        let between: Vec<&str> = rest
            .iter()
            .copied()
            .skip_while(|segment| rooted(segment))
            .collect();
        between.is_empty()
            || between
                .iter()
                .copied()
                .eq(module.iter().map(String::as_str))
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
        // `Wrapper::<T>::from_str` is `Wrapper`'s own, not `T`'s.
        if open > 0 && qualifier[open - 1] == "::" {
            return false;
        }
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

/// The module path `file` declares by its place under `src/` (`src/a/b.rs` and
/// `src/a/b/mod.rs` are `a::b`; the library and binary roots are empty).
fn owner_module_path(file: &Path) -> Vec<String> {
    let parts: Vec<String> = file
        .with_extension("")
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let Some(src) = parts.iter().rposition(|part| part == "src") else {
        return Vec::new();
    };
    let mut module = parts[src + 1..].to_vec();
    if module
        .last()
        .is_some_and(|last| matches!(last.as_str(), "mod" | "lib" | "main"))
    {
        module.pop();
    }
    module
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
    scope: &ParseScopePrep,
    assertion_text: &str,
    impl_type: &str,
    error_type: Option<&str>,
) -> bool {
    if scope.sites.is_empty() {
        return false;
    }
    let receivers: Vec<&str> = scope.receivers.iter().map(String::as_str).collect();
    let locals = &scope.locals;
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
    let inputs = &scope.inputs;
    let compared = operands.iter().take(if equality { 2 } else { 1 });
    let mut results = 0usize;
    let mut others_parse_free = true;
    let Some(function) = scope
        .tree
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
    else {
        return false;
    };
    for operand in compared {
        if operand_is_parse_result(operand, &receivers, locals, impl_type, !equality) {
            results += 1;
        } else if equality {
            let free = ParseFree {
                index,
                test,
                scope: &scope.summary,
                function: function.clone(),
                parameter_only: None,
                inputs: inputs.clone(),
            };
            others_parse_free &= operand_expression(operand).is_some_and(|expression| {
                free.holds(&expression, 0)
                    && !error_type.is_some_and(|error_type| {
                        names_error_only_aside(&expression, &free.function, error_type)
                    })
            });
        }
    }
    results == 1 && others_parse_free
}

/// `str` methods that hand the text on as data. They are inherent or blanket
/// `std` methods, so none of them runs a user parse.
const TEXT_METHODS: [&str; 10] = [
    "to_string",
    "to_owned",
    "as_str",
    "as_bytes",
    "bytes",
    "chars",
    "len",
    "is_empty",
    "trim",
    "into_bytes",
];

/// The key of a string literal: its text, however it is quoted.
fn literal_key(expression: &ast::Expr) -> Option<String> {
    let ast::Expr::Literal(literal) = expression else {
        return None;
    };
    matches!(literal.kind(), ast::LiteralKind::String(_)).then(|| {
        let written = literal.syntax().text().to_string();
        let quoted = written.trim_start_matches('r').trim_matches('#');
        format!("\"{quoted}")
    })
}

/// The keys an expression reads: every string literal and every bare name in
/// it, and the literal a bare name is bound to in `function`.
fn input_keys(expression: &ast::Expr, function: &ast::Fn) -> Vec<String> {
    let mut keys = Vec::new();
    for part in expression
        .syntax()
        .descendants()
        .filter_map(ast::Expr::cast)
    {
        if let Some(key) = literal_key(&part) {
            keys.push(key);
        } else if let ast::Expr::PathExpr(path) = &part {
            let name = compact(&path.syntax().text().to_string());
            keys.extend(bound_literal(function, &name));
            keys.push(name);
        }
    }
    keys
}

fn bound_literal(function: &ast::Fn, name: &str) -> Option<String> {
    function
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|statement| {
            matches!(statement.pat(), Some(ast::Pat::IdentPat(bound))
                if bound.name().is_some_and(|bound| bound.text() == name))
        })
        .find_map(|statement| literal_key(&statement.initializer()?))
}

/// The inputs of the linked parses: each receiver, the literal it is bound to,
/// and what a test passes for it when it is a lending helper's parameter.
fn parse_inputs(test: &TestSummary, scope: &TestSummary, receivers: &[&str]) -> BTreeSet<String> {
    let first_function = |body: &str| {
        parse_clean_source_file(body)?
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)
    };
    let mut inputs = BTreeSet::new();
    let Some(function) = first_function(&scope.body) else {
        return inputs;
    };
    for receiver in receivers {
        let Some(expression) = operand_expression(receiver) else {
            continue;
        };
        inputs.extend(input_keys(&expression, &function));
        let position = function.param_list().and_then(|list| {
            list.params().position(|param| {
                matches!(param.pat(), Some(ast::Pat::IdentPat(bound))
                    if bound.name().is_some_and(|bound| bound.text() == *receiver))
            })
        });
        let (Some(position), true) = (position, scope.start_line != test.start_line) else {
            continue;
        };
        let Some(caller) = first_function(&test.body) else {
            continue;
        };
        for argument in caller
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .filter(|call| {
                call.expr()
                    .is_some_and(|callee| callee.syntax().text() == scope.name.as_str())
            })
            .filter_map(|call| call.arg_list()?.args().nth(position))
        {
            inputs.extend(input_keys(&argument, &caller));
        }
    }
    inputs
}

/// The values of one body that are shown to be built without a parse. Over
/// parts that are themselves parse-free: literals; parentheses, casts, unary and
/// binary operators, a block holding only its tail; tuples, arrays, records,
/// `format!` and `vec!`; field access and indexing by a literal; tuple-struct
/// and variant constructors; associated functions of a named type and methods,
/// neither spelled `parse` or `from_str` nor declared by the test's file; a
/// non-`mut` local bound once by `let` (tuple patterns included) or by `for`
/// over an array literal; and a lending helper's parameter that every call in
/// the test body fills with one. Anything else (a free-function call, another
/// macro, a closure or match binding, a `mut`, rebound or deferred local, a
/// `&mut` borrow) is not established, so it keeps the admission off. So does a
/// method or associated function called on one of the parsed [`Self::inputs`]:
/// it can be the same parse under another name.
struct ParseFree<'a> {
    index: &'a RustIndex,
    test: &'a TestSummary,
    scope: &'a TestSummary,
    function: ast::Fn,
    /// Set while reading `let name = <over name>;`, where `name` is the
    /// parameter the `let` rebinds.
    parameter_only: Option<String>,
    /// The keys ([`input_keys`]) of what the linked parses read.
    inputs: BTreeSet<String>,
}

/// Longest chain of bindings [`ParseFree`] follows.
const BINDING_DEPTH: usize = 8;

const PRIMITIVE_TYPES: [&str; 17] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "bool", "char", "str",
];

/// Types a non-`mut` binding can still be written through.
fn has_interior_mutability(type_name: &str) -> bool {
    matches!(
        type_name,
        "Cell" | "RefCell" | "Mutex" | "RwLock" | "OnceCell" | "OnceLock" | "LazyCell" | "LazyLock"
    ) || type_name.starts_with("Atomic")
}

/// A method or associated function name that may run a parse or hand out a
/// `&mut` borrow.
fn may_parse_or_lend(name: &str) -> bool {
    matches!(name, "parse" | "from_str" | "leak") || name.ends_with("_mut")
}

/// Whether `node` holds a `&mut` borrow or a `&mut` type.
fn holds_mut_borrow(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.descendants().any(|node| {
        ast::RefExpr::cast(node.clone()).is_some_and(|borrow| borrow.mut_token().is_some())
            || ast::RefType::cast(node).is_some_and(|ty| ty.mut_token().is_some())
    })
}

/// The names of a path, outermost first, without turbofish arguments. A type
/// anchor (`<T as Trait>::f`) has none.
fn segment_names(path: &ast::Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut current = Some(path.clone());
    while let Some(path) = current {
        let name = path.segment()?.name_ref()?.text().to_string();
        names.push(name.trim_start_matches("r#").to_string());
        current = path.qualifier();
    }
    names.reverse();
    Some(names)
}

fn starts_upper(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_uppercase())
}

/// Whether every placeholder of a `format!` literal takes a listed argument: a
/// name in braces (`{want}`, `{:width$}`) captures a binding unseen.
fn captures_nothing(literal: &str) -> bool {
    literal.replace("{{", "").split('{').skip(1).all(|piece| {
        piece.split_once('}').is_some_and(|(inner, _)| {
            let argument = inner
                .split_once(':')
                .map_or(inner, |(argument, _)| argument);
            argument.bytes().all(|byte| byte.is_ascii_digit()) && !inner.contains('$')
        })
    })
}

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
            parameter_only: None,
            inputs: BTreeSet::new(),
        })
    }

    fn holds(&self, expression: &ast::Expr, depth: usize) -> bool {
        let free = |inner: Option<ast::Expr>| inner.is_some_and(|inner| self.holds(&inner, depth));
        let all = |list: Option<ast::ArgList>| {
            list.is_some_and(|list| list.args().all(|arg| self.holds(&arg, depth)))
        };
        match expression {
            ast::Expr::Literal(_) => true,
            ast::Expr::ParenExpr(paren) => free(paren.expr()),
            ast::Expr::RefExpr(reference) => {
                reference.mut_token().is_none() && free(reference.expr())
            }
            ast::Expr::PrefixExpr(prefix) => free(prefix.expr()),
            ast::Expr::CastExpr(cast) => free(cast.expr()),
            ast::Expr::FieldExpr(field) => free(field.expr()),
            ast::Expr::IndexExpr(indexed) => {
                matches!(indexed.index(), Some(ast::Expr::Literal(_))) && free(indexed.base())
            }
            ast::Expr::BinExpr(binary) => free(binary.lhs()) && free(binary.rhs()),
            ast::Expr::BlockExpr(block) => {
                block.modifier().is_none()
                    && block.stmt_list().is_some_and(|list| {
                        list.statements().next().is_none() && free(list.tail_expr())
                    })
            }
            ast::Expr::TupleExpr(tuple) => tuple.fields().all(|field| self.holds(&field, depth)),
            ast::Expr::ArrayExpr(array) => array
                .syntax()
                .children()
                .filter_map(ast::Expr::cast)
                .all(|element| self.holds(&element, depth)),
            ast::Expr::MacroExpr(invocation) => self.macro_holds(invocation, depth),
            ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|list| {
                list.spread()
                    .is_none_or(|spread| self.holds(&spread, depth))
                    && list.fields().all(|field| match field.expr() {
                        Some(value) => self.holds(&value, depth),
                        None => false,
                    })
            }),
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref().is_some_and(|name| {
                    let name = name.text();
                    let name = name.trim_start_matches("r#");
                    !may_parse_or_lend(name)
                        && !self.test_file_declares(&["fn"], name)
                        && (TEXT_METHODS.contains(&name)
                            || !(self.reads_input(call.receiver())
                                || self.passes_input(call.arg_list())))
                }) && all(call.arg_list())
                    && free(call.receiver())
            }
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return false;
                };
                callee.path().is_some_and(|path| {
                    self.callee_holds(&path)
                        && (self.only_wraps(&path) || !self.passes_input(call.arg_list()))
                }) && all(call.arg_list())
            }
            ast::Expr::PathExpr(path) => {
                let written = compact(&path.syntax().text().to_string());
                if self.binds(&written) {
                    return depth < BINDING_DEPTH && self.binding_holds(&written, depth + 1);
                }
                // A lower-case name the body does not bind may be bound by a
                // macro, and a lower-case path may name a function; a constant
                // or unit constructor is upper-case.
                path.path()
                    .and_then(|path| segment_names(&path))
                    .and_then(|names| {
                        let last = names.last()?;
                        Some(
                            starts_upper(last)
                                && (names.len() > 1 || !self.declares_static(&written)),
                        )
                    })
                    .unwrap_or(false)
            }
            _ => false,
        }
    }

    fn reads_input(&self, expression: Option<ast::Expr>) -> bool {
        expression.is_some_and(|expression| {
            input_keys(&expression, &self.function)
                .iter()
                .any(|key| self.inputs.contains(key))
        })
    }

    fn passes_input(&self, arguments: Option<ast::ArgList>) -> bool {
        arguments.is_some_and(|list| list.args().any(|arg| self.reads_input(Some(arg))))
    }

    /// Whether `path` can only store its arguments: a constructor, or
    /// `String::from`.
    fn only_wraps(&self, path: &ast::Path) -> bool {
        segment_names(path).is_some_and(|names| {
            names.last().is_some_and(|last| starts_upper(last)) || names == ["String", "from"]
        })
    }

    /// Whether calling `path` with parse-free arguments gives a parse-free
    /// value: a constructor, or an associated function of a named type.
    fn callee_holds(&self, path: &ast::Path) -> bool {
        let Some(names) = segment_names(path) else {
            return false;
        };
        let Some((name, qualifier)) = names.split_last() else {
            return false;
        };
        // `Size(7)`, `Ok::<..>(..)`, `Error::Bad(..)`: constructors by their
        // case, unless the workspace has a function so named.
        let constructor = starts_upper(name)
            && !(qualifier.is_empty() && self.binds(name))
            && !self
                .index
                .functions()
                .iter()
                .any(|function| function.name == *name);
        let associated = qualifier.last().is_some_and(|owner| {
            (starts_upper(owner) || PRIMITIVE_TYPES.contains(&owner.as_str()))
                && !has_interior_mutability(owner)
                && !may_parse_or_lend(name)
                && !self.test_file_declares(&["fn", "const", "static", "ref"], name)
        });
        constructor || associated || names == ["String", "from"]
    }

    /// `format!` and `vec!` of parse-free arguments, in a test file that
    /// defines no macro of its own.
    fn macro_holds(&self, invocation: &ast::MacroExpr, depth: usize) -> bool {
        let text = invocation.syntax().text().to_string();
        let Some((name, operands)) = macro_operands(&text) else {
            return false;
        };
        let listed = match name.as_str() {
            "vec" => true,
            "format" => operands
                .first()
                .is_some_and(|literal| literal.ends_with(['"', '#']) && captures_nothing(literal)),
            _ => false,
        };
        listed
            && !self.test_file_declares(&["macro_rules"], &name)
            && operands.iter().all(|operand| {
                operand_expression(operand).is_some_and(|expression| {
                    // The whole operand: `14; n` is not read as `14`.
                    compact(&expression.syntax().text().to_string()) == compact(operand)
                        && self.holds(&expression, depth)
                })
            })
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

    /// Whether the test's file declares an item called `name` after one of
    /// `keywords`.
    fn test_file_declares(&self, keywords: &[&str], name: &str) -> bool {
        // Every assertion of every test in the file asks, so the file is
        // masked once per question.
        let key = format!(
            "parse_declares:{}:{}:{name}",
            self.test.file.display(),
            keywords.join(",")
        );
        self.index.call_identity_memos.memo_flag(key, || {
            self.index
                .files()
                .get(&self.test.file)
                .is_some_and(|facts| {
                    let masked = mask_comments_and_strings(&facts.data().source);
                    let words: Vec<&str> = masked
                        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                        .filter(|word| !word.is_empty() && *word != "r")
                        .collect();
                    words
                        .windows(2)
                        .any(|pair| keywords.contains(&pair[0]) && pair[1] == name)
                })
        })
    }

    /// Whether the test's file declares a `static` of that name, whose lazy
    /// value may come from a parse.
    fn declares_static(&self, name: &str) -> bool {
        self.test_file_declares(&["static", "ref"], name)
    }

    fn binding_holds(&self, name: &str, depth: usize) -> bool {
        let mut patterns: Vec<ast::IdentPat> = self.patterns(name).collect();
        if self.parameter_only.as_deref() == Some(name) {
            patterns.retain(|pattern| self.is_parameter(pattern));
        }
        match patterns.as_slice() {
            [pattern] => self.pattern_holds(pattern, depth),
            // A parameter rebound once from a value over itself.
            [first, second] => {
                let (parameter, rebound) = if self.is_parameter(first) {
                    (first, second)
                } else {
                    (second, first)
                };
                let over_parameter = Self {
                    index: self.index,
                    test: self.test,
                    scope: self.scope,
                    function: self.function.clone(),
                    parameter_only: Some(name.to_string()),
                    inputs: self.inputs.clone(),
                };
                self.is_parameter(parameter)
                    && rebound
                        .syntax()
                        .parent()
                        .is_some_and(|parent| ast::LetStmt::can_cast(parent.kind()))
                    && self.pattern_holds(parameter, depth)
                    && over_parameter.pattern_holds(rebound, depth)
            }
            _ => false,
        }
    }

    fn is_parameter(&self, pattern: &ast::IdentPat) -> bool {
        pattern
            .syntax()
            .parent()
            .is_some_and(|parent| helper_param_position(&self.function, &parent).is_some())
    }

    fn pattern_holds(&self, pattern: &ast::IdentPat, depth: usize) -> bool {
        if pattern.mut_token().is_some() {
            return false;
        }
        let Some(parent) = pattern.syntax().parent() else {
            return false;
        };
        // The statement or loop behind any tuple patterns.
        let mut binder = parent.clone();
        while ast::TuplePat::can_cast(binder.kind()) {
            let Some(outer) = binder.parent() else {
                return false;
            };
            binder = outer;
        }
        if let Some(statement) = ast::LetStmt::cast(binder.clone()) {
            return !holds_mut_borrow(statement.syntax())
                && statement
                    .initializer()
                    .is_some_and(|value| self.holds(&value, depth));
        }
        if let Some(repeated) = ast::ForExpr::cast(binder) {
            let iterable = match repeated.iterable() {
                Some(ast::Expr::RefExpr(reference)) if reference.mut_token().is_none() => {
                    reference.expr()
                }
                other => other,
            };
            return iterable.is_some_and(|value| {
                matches!(value, ast::Expr::ArrayExpr(_))
                    && !holds_mut_borrow(value.syntax())
                    && self.holds(&value, depth)
            });
        }
        helper_param_position(&self.function, &parent).is_some_and(|position| {
            self.scope.start_line != self.test.start_line
                && !holds_mut_borrow(&parent)
                && self.arguments_hold(position, depth)
        })
    }

    /// Whether the test body names the helper only to call it directly, each
    /// call filling `position` with a parse-free value.
    fn arguments_hold(&self, position: usize, depth: usize) -> bool {
        let Some(mut caller) = ParseFree::of(self.index, self.test, self.test) else {
            return false;
        };
        caller.inputs = self.inputs.clone();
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
        // A call inside a macro has no node, and the helper taken as a value
        // (`let f = check;`, `(check)(..)`) is called out of sight.
        let masked = mask_comments_and_strings(&self.test.body);
        let written = path_tokens(&masked)
            .iter()
            .filter(|&&token| token == name)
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
    let name: String = masked[..bang].split_whitespace().collect();
    if name.is_empty() || !name.bytes().all(|byte| is_ident_byte(byte) || byte == b':') {
        return None;
    }
    let open = bang + 1 + masked[bang + 1..].find(['(', '[', '{'])?;
    let mut depth = 0usize;
    // Open `<` of turbofish arguments, whose commas separate types.
    let mut angles = 0usize;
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
                    return Some((name, operands));
                }
            }
            b'<' if angles > 0 || masked[..at].trim_end().ends_with("::") => angles += 1,
            b'>' if angles > 0 && !masked[..at].ends_with('-') => angles -= 1,
            b',' if depth == 1 && angles == 0 => {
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
mod scaling_tests;
#[cfg(test)]
mod tests;
