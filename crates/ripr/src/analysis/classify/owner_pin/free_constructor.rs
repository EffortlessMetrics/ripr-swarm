//! #21722: the type of a receiver a plain function builds, as in
//! `unit().render(5)` or `let u = unit(); u.render(5)`.

use super::{
    ForeignImport, OwnerPinSyntax, ReceiverType, bound_by_macro, declared_return_type,
    declares_async, file_aliases_type, file_renames_to, is_plain_identifier,
    workspace_type_name_count,
};
use crate::analysis::extract::{
    mask_comments_and_strings, test_body_defines_callee_fn, test_body_let_shadow_line,
};
use crate::analysis::facts::{FunctionContainer, RustIndex, SourceText, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The answers of [`free_constructor_type`] by the test's file and first line
/// and the function's name, each with the body it was read from: a reader may
/// ask about the same test with a local renamed.
type ByTest = BTreeMap<(PathBuf, usize, String), (SourceText, Option<ReceiverType>)>;

#[derive(Clone, Debug, Default)]
pub(super) struct BuiltTypes {
    by_test: ByTest,
    /// Whether the workspace gives the name to something else as well.
    ambiguous: BTreeMap<String, bool>,
}

/// The declared return type of `name(..)`, called bare in `test`.
///
/// The workspace declares one function of that name, a free one that is
/// neither `async` nor generic, and the test's file gives the name no other
/// meaning. The return type is one plain name the workspace declares once and
/// the function's file neither imports from outside nor aliases.
pub(super) fn free_constructor_type(
    name: &str,
    test: &TestSummary,
    test_source: Option<&str>,
    index: &RustIndex,
    imports_foreign: ForeignImport<'_>,
    syntax: &OwnerPinSyntax,
) -> Option<ReceiverType> {
    let key = (test.file.clone(), test.start_line, name.to_string());
    if let Some((body, known)) = syntax.free_constructors.borrow().by_test.get(&key)
        && *body == test.body
    {
        return known.clone();
    }
    let built = read_constructor_type(name, test, test_source, index, imports_foreign)
        .filter(|_| !is_ambiguous(name, index, syntax));
    let answer = (test.body.clone(), built.clone());
    let mut memo = syntax.free_constructors.borrow_mut();
    memo.by_test.insert(key, answer);
    built
}

fn read_constructor_type(
    name: &str,
    test: &TestSummary,
    test_source: Option<&str>,
    index: &RustIndex,
    imports_foreign: ForeignImport<'_>,
) -> Option<ReceiverType> {
    if !name.starts_with(|first: char| first.is_ascii_lowercase() || first == '_') {
        return None;
    }
    let [position] = index
        .call_identity_memos
        .function_positions_named(index, name)
    else {
        return None;
    };
    let function = index.functions().get(*position)?;
    if !matches!(function.item.container, FunctionContainer::Free)
        || declares_async(function, index)
    {
        return None;
    }
    let masked = mask_comments_and_strings(&function.body);
    let after_name = masked.split_once(&format!("fn {name}"))?.1.trim_start();
    if !after_name.starts_with('(') {
        return None;
    }
    let returned = declared_return_type(&function.body)?;
    if !is_plain_identifier(&returned)
        || !returned.starts_with(|first: char| first.is_ascii_uppercase())
        || workspace_type_name_count(&returned, index) != 1
    {
        return None;
    }
    let source = test_source?;
    let body = mask_comments_and_strings(&test.body);
    if imports_foreign(&test.file, name)
        || file_renames_to(source, name)
        || test_body_defines_callee_fn(&body, name)
        || test_body_let_shadow_line(&body, name).is_some()
        || super::binds_outside_let(&body, name)
        || bound_by_macro(&body, name)
    {
        return None;
    }
    let files = index.files();
    let declared_in = files.get(&function.file)?.data().source.as_ref();
    let another_type = super::super::reveal::file_imports_foreign_callee_name(
        declared_in,
        &returned,
        &index.package_names,
    ) || file_renames_to(declared_in, &returned)
        || file_aliases_type(declared_in, &returned);
    (!another_type).then_some(ReceiverType::Named(returned))
}

/// Whether some file of the workspace may give `name` another meaning, which a
/// glob import can bring into a test: `pub use build as unit;`, a value of that
/// name, a function that a macro declares, or one of another crate.
fn is_ambiguous(name: &str, index: &RustIndex, syntax: &OwnerPinSyntax) -> bool {
    let known = syntax
        .free_constructors
        .borrow()
        .ambiguous
        .get(name)
        .copied();
    if let Some(known) = known {
        return known;
    }
    let ambiguous = index.files().values().any(|file| {
        let source: &str = &file.data().source;
        source.contains(name)
            && (file_renames_to(source, name)
                || super::super::reveal::file_imports_foreign_callee_name(
                    source,
                    name,
                    &index.package_names,
                )
                || declares_another_value(source, name))
    });
    let mut memo = syntax.free_constructors.borrow_mut();
    memo.ambiguous.insert(name.to_string(), ambiguous);
    ambiguous
}

/// Whether an item of `source` that is no function, or a macro among its
/// items, has the name.
fn declares_another_value(source: &str, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    let file = parse.tree();
    let named = |found: Option<ast::Name>| found.is_some_and(|found| found.text() == name);
    let mut items = file.syntax().descendants().filter_map(ast::Item::cast);
    items.any(|item| match &item {
        ast::Item::Const(item) => named(item.name()),
        ast::Item::Static(item) => named(item.name()),
        ast::Item::Struct(item) => named(item.name()),
        ast::Item::MacroRules(_) => holds_word(item.syntax(), name),
        ast::Item::MacroCall(call) => {
            let of_a_module = call.syntax().parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
            });
            of_a_module && holds_word(item.syntax(), name)
        }
        _ => false,
    })
}

fn holds_word(node: &SyntaxNode, name: &str) -> bool {
    let mut tokens = node.descendants_with_tokens();
    tokens.any(|element| {
        element
            .into_token()
            .is_some_and(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
    })
}
