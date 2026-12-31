//! The `cfg` conditions an item cannot exist without (#22553).
//!
//! A gate ripr cannot evaluate (`feature = "x"`, `unix`, `tokio_unstable`)
//! normally says nothing about a test under it. When the changed function is
//! under the same gate, every build that compiles the function also satisfies
//! the gate, so the gate cannot be what keeps the test from running against
//! it. These readers name the conditions such a build satisfies.

use super::parse_clean_source_file;
use super::ra::LineIndex;
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use crate::analysis::facts::{satisfied_condition, top_level_all_operands};
use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};
use std::collections::{BTreeMap, BTreeSet};

/// Per function of `source` (name and `fn` line), the conditions on it, on
/// every item that encloses it and on its file. `None` for two functions of
/// one name on one line, or when a gate is off in every test build.
pub(crate) fn conditions_by_fn(
    source: &str,
) -> BTreeMap<(String, usize), Option<BTreeSet<String>>> {
    let mut by_fn = BTreeMap::new();
    let Some(parse) = parse_clean_source_file(source) else {
        return by_fn;
    };
    let lines = LineIndex::new(source);
    for function in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
    {
        let (Some(name), Some(token)) = (function.name(), function.fn_token()) else {
            continue;
        };
        by_fn
            .entry((
                name.text().to_string(),
                lines.line(token.text_range().start()),
            ))
            .and_modify(|conditions| *conditions = None)
            .or_insert_with(|| conditions_around(function.syntax()));
    }
    by_fn
}

/// The conditions on the out-of-line `mod name;` whose keyword is on `line`,
/// as [`conditions_by_fn`] reads them; `declaration` is its `mod name;` text.
pub(crate) fn conditions_of_module_declaration(
    source: &str,
    line: usize,
    declaration: &str,
) -> Option<BTreeSet<String>> {
    let name = declaration.strip_prefix("mod ")?.strip_suffix(';')?;
    let parse = parse_clean_source_file(source)?;
    let lines = LineIndex::new(source);
    let tree = parse.tree();
    let mut found = tree
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| {
            module.item_list().is_none()
                && module.name().is_some_and(|own| own.text() == name)
                && module
                    .mod_token()
                    .is_some_and(|token| lines.line(token.text_range().start()) == line)
        });
    let (Some(module), None) = (found.next(), found.next()) else {
        return None;
    };
    conditions_around(module.syntax())
}

fn conditions_around(item: &SyntaxNode) -> Option<BTreeSet<String>> {
    let mut conditions = BTreeSet::new();
    for node in item.ancestors() {
        for attr in node.children().filter_map(ast::Attr::cast) {
            let Some(ast::Meta::CfgMeta(meta)) = attr.meta() else {
                continue;
            };
            match attribute_test_build_availability(&attr.syntax().text().to_string()) {
                Some(true) => continue,
                Some(false) => return None,
                None => {}
            }
            let predicate = meta.cfg_predicate()?.syntax().text().to_string();
            conditions.extend(conjuncts(&predicate));
        }
    }
    Some(conditions)
}

/// The conditions a true `predicate` makes true one by one: the operands of
/// an `all(..)`, or the predicate itself.
fn conjuncts(predicate: &str) -> Vec<String> {
    match top_level_all_operands(predicate) {
        Some(operands) => operands.into_iter().flat_map(conjuncts).collect(),
        None => vec![satisfied_condition(predicate)],
    }
}
