//! SPEC-0197's closed literal-data construction grammar (#7776).
//! Dependency and workspace binding decisions stay with their existing owners.
use super::{is_drop_in_assertion, operand_tokens};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, AstToken, HasAttrs, HasName},
};

/// The closed JSON-data grammar excludes interpolated expressions and nested
/// expansions. JSON parsing also rejects Rust suffixes, raw/byte strings and
/// oversized/non-finite numbers. This proves no caller control flow, not a pin.
pub(super) fn literal_json_tree(tree: &ast::TokenTree) -> bool {
    literal_json_tokens(&operand_tokens(tree))
}

pub(super) fn literal_json_tokens(tokens: &[ra_ap_syntax::SyntaxToken]) -> bool {
    let Some(open) = tokens.first() else {
        return false;
    };
    if !matches!(open.text(), "(" | "[" | "{") {
        return false;
    }
    let mut depth = 0usize;
    let mut content = String::new();
    for (at, token) in tokens.iter().enumerate() {
        // Token-tree strings are not AST Literal nodes, so the file parser's
        // ordinary literal validation does not validate their Rust escapes.
        if ast::String::cast(token.clone()).is_some_and(|value| value.value().is_err()) {
            return false;
        }
        if let Some(integer) = ast::IntNumber::cast(token.clone()) {
            let negative = at
                .checked_sub(1)
                .and_then(|previous| tokens.get(previous))
                .is_some_and(|previous| previous.text() == "-");
            let maximum = i32::MAX as u128 + u128::from(negative);
            // json_internal's generic Serialize call gives an unsuffixed
            // integer its ordinary i32 default, not the JSON decoder's i64.
            if !integer.value().is_ok_and(|value| value <= maximum) {
                return false;
            }
        }
        match token.text() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            _ => {}
        }
        if depth == 0 {
            return serde_json::from_str::<serde_json::Value>(&content).is_ok();
        }
        if content.is_empty() && depth == 1 && token == open {
            continue;
        }
        // Keep token boundaries: `1 . 0` is not the Rust literal `1.0`.
        content.push_str(token.text());
        // JSON permits a unary minus immediately before its numeric literal.
        // Preserve every other token boundary to reject split Rust numbers.
        if token.text() != "-" {
            content.push(' ');
        }
    }
    false
}

/// The `use` items in `file` that can make `json!` visible, collected once.
/// Escape-gating asks visibility per macro call; walking every descendant of
/// a 20k-line test file for each call made dogfood `ripr check` hang through
/// the 3600s PR-evidence ceiling. Whether an item is a canonical import does
/// not depend on the call, so it is decided here rather than once per
/// (macro call, `use` item): that product was 5% of a `check` run's
/// allocations on this repository (#13703).
pub(super) fn literal_json_uses(file: &ast::SourceFile) -> Vec<ast::Use> {
    #[cfg(test)]
    USE_SCAN_COUNT.with(|count| count.set(count.get() + 1));
    file.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter(is_canonical_json_import)
        .collect()
}

/// An attribute-free `use` whose tree holds an unrenamed, ungrouped
/// `<drop-in crate>::json` leaf.
fn is_canonical_json_import(import: &ast::Use) -> bool {
    #[cfg(test)]
    CANONICAL_IMPORT_CHECKS.with(|count| count.set(count.get() + 1));
    import.attrs().next().is_none()
        && import.use_tree().is_some_and(|tree| {
            tree.syntax()
                .descendants()
                .filter_map(ast::UseTree::cast)
                .any(|item| {
                    item.rename().is_none()
                        && item.use_tree_list().is_none()
                        && is_drop_in_assertion(&item, "json")
                })
        })
}

/// Only an unchanged canonical import in this call's lexical ancestry. Binding
/// competitors and registry identity remain the classifier's shared authority.
/// `uses` is any list of the file's `use` items; [`literal_json_uses`] hands
/// back the canonical ones, so the scope walk runs only for those.
pub(super) fn literal_json_import_visible_among(uses: &[ast::Use], call: &SyntaxNode) -> bool {
    uses.iter().any(|import| {
        is_canonical_json_import(import)
            && import
                .syntax()
                .ancestors()
                .skip(1)
                .find(|node| {
                    ast::BlockExpr::can_cast(node.kind())
                        || ast::Module::can_cast(node.kind())
                        || ast::SourceFile::can_cast(node.kind())
                })
                .is_some_and(|scope| call.ancestors().any(|node| node == scope))
    })
}

/// Only an unchanged canonical import in this call's lexical ancestry. Binding
/// competitors and registry identity remain the classifier's shared authority.
#[cfg(test)]
pub(super) fn literal_json_import_visible(call: &SyntaxNode) -> bool {
    let Some(file) = call.ancestors().find_map(ast::SourceFile::cast) else {
        return false;
    };
    literal_json_import_visible_among(&literal_json_uses(&file), call)
}

#[cfg(test)]
thread_local! {
    static USE_SCAN_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CANONICAL_IMPORT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn take_canonical_import_checks() -> usize {
    CANONICAL_IMPORT_CHECKS.with(|count| count.replace(0))
}

#[cfg(test)]
pub(super) fn take_use_scan_count() -> usize {
    USE_SCAN_COUNT.with(|count| count.replace(0))
}

pub(super) fn json_namespace_rebound(node: &SyntaxNode) -> bool {
    crate_namespace_rebound(node, "serde_json")
}

/// Whether `node` binds the name of the drop-in crate `krate` to something
/// other than that extern crate: a rename or module of that name, or a use
/// tree that binds it from another path. Either way a bare macro the file
/// imports from `krate` may name another item (#10357).
pub(super) fn crate_namespace_rebound(node: &SyntaxNode, krate: &str) -> bool {
    let named = |name: ast::Name| name.text().trim_start_matches("r#") == krate;
    ast::Rename::cast(node.clone())
        .and_then(|rename| rename.name())
        .is_some_and(named)
        || ast::Module::cast(node.clone())
            .and_then(|module| module.name())
            .is_some_and(named)
        || ast::UseTree::cast(node.clone()).is_some_and(|tree| {
            tree.use_tree_list().is_none()
                && tree.rename().is_none()
                && tree.path().is_some()
                && use_tree_binds_crate(&tree, krate)
        })
}

/// The name a leaf use tree binds is its last path segment, or for a
/// grouped `self` (`use other::serde_json::{self};`) the segment the group
/// hangs from (#10357). Either spelling of the crate name binds the root,
/// except a path that is the bare crate name itself (`use serde_json;`,
/// `use serde_json::{self, ..};`, `use ::serde_json::{self};`), which names
/// the extern crate under its own name (#16350), and the crate's own
/// same-named item (`use anyhow::anyhow;`), which is its macro, not a
/// module. A `self` path segment is a keyword, not a name reference, so the
/// path is read from its tokens.
fn use_tree_binds_crate(tree: &ast::UseTree, krate: &str) -> bool {
    let mut parts: Vec<String> = tree
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path())
        .map(|path| {
            // Tokens, not text, so whitespace and comments drop out.
            path.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().to_string())
                .collect()
        })
        .collect();
    parts.reverse();
    let mut path = parts.join("::");
    if let Some(parent) = path.strip_suffix("::self") {
        path = parent.to_string();
    }
    let path = path.replace("r#", "");
    let bare = path.strip_prefix("::").unwrap_or(&path);
    let own_macro = bare
        .strip_prefix(krate)
        .and_then(|rest| rest.strip_prefix("::"))
        == Some(krate);
    bare != krate && !own_macro && path.rsplit("::").next() == Some(krate)
}

#[cfg(test)]
mod tests;
