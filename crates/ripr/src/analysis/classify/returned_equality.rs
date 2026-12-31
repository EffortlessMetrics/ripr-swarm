//! Whether a workspace type compares by a derived `==` (#21796).

use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs, HasName},
};

/// #21796: whether every declaration of `name` in the workspace derives
/// `PartialEq` itself, so no `==` of it is written where ripr does not look.
pub(super) fn every_declaration_derives_equality(name: &str, index: &RustIndex) -> bool {
    let found = workspace_declarations(name, index);
    !found.is_empty() && found.iter().all(derives_equality)
}

/// Whether `names` are variants of the enum `enum_name`, which the owner's file
/// names as itself and which derives its `==`. A derived `==` tells two
/// variants apart whatever they hold and whatever else the enum derives.
pub(in crate::analysis) fn derived_equality_tells_variants_apart(
    enum_name: &str,
    names: &[&String],
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let found = workspace_declarations(enum_name, index);
    !found.is_empty()
        && found.iter().all(|declaration| {
            let ast::Adt::Enum(declared) = declaration else {
                return false;
            };
            let variants: Vec<String> = declared
                .variant_list()
                .into_iter()
                .flat_map(|list| list.variants())
                .filter_map(|variant| variant.name())
                .map(|name| name.text().to_string())
                .collect();
            derives_equality(declaration) && names.iter().all(|name| variants.contains(name))
        })
        && super::owner_pin::owner_file_names_enum(enum_name, owner, index)
}

fn workspace_declarations(name: &str, index: &RustIndex) -> Vec<ast::Adt> {
    index
        .files()
        .values()
        .flat_map(|facts| declarations(name, facts.data().source.as_ref()))
        .collect()
}

fn declarations(name: &str, source: &str) -> Vec<ast::Adt> {
    if !source.contains(&format!("struct {name}")) && !source.contains(&format!("enum {name}")) {
        return Vec::new();
    }
    parse_clean_source_file_memoized(source)
        .map(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Adt::cast)
                .filter(|adt| adt.name().is_some_and(|found| found.text() == name))
                .collect()
        })
        .unwrap_or_default()
}

fn derives_equality(adt: &ast::Adt) -> bool {
    adt.attrs().any(|attribute| {
        let text = attribute.syntax().text().to_string();
        text.contains("derive") && names(attribute.syntax(), "PartialEq")
    })
}

fn names(node: &SyntaxNode, name: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.text() == name)
}
