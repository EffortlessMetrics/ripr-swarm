//! #21255: whether a changed constant and a test may decide the constant's
//! flow. The evaluation reads names by spelling, so before it credits a test
//! the constant and its readers must be what every build compiles, and each
//! call in the test must reach the reader it names.

use super::mentions_call;
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::owner_pin::targeted_free_call_reaches_owner;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasName},
};

/// Attributes that leave an item's presence and body as written.
const INERT: [&str; 6] = ["allow", "deny", "doc", "expect", "inline", "must_use"];

/// Whether `source` declares `constant` and each of `readers` in items that
/// carry only inert attributes. A `cfg` may compile another declaration in
/// their place, and an attribute macro may rewrite them. An item a macro
/// writes is not found and refuses.
pub(in crate::analysis) fn const_items_are_plain(
    source: &str,
    constant: &str,
    readers: &[&FunctionSummary],
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let root = parse.tree();
    // `const _: () = assert!(N <= 12);` may refuse to build with the other
    // value, and a build that fails is no test result (#12040).
    if root
        .syntax()
        .descendants()
        .filter_map(ast::Const::cast)
        .any(|item| {
            item.name().is_none() && spellings(&item.syntax().text().to_string(), constant) > 0
        })
    {
        return false;
    }
    let plain = |name: &str, of: fn(&SyntaxNode) -> Option<(ast::Name, Vec<ast::Attr>)>| {
        let mut named = root
            .syntax()
            .descendants()
            .filter_map(|node| of(&node))
            .filter(|(item, _)| item.text().trim_start_matches("r#") == name);
        matches!(
            (named.next(), named.next()),
            (Some((_, attributes)), None) if attributes.iter().all(is_inert)
        )
    };
    let declared = |node: &SyntaxNode| {
        ast::Const::cast(node.clone())
            .and_then(|item| Some((item.name()?, item.attrs().collect())))
            .or_else(|| {
                ast::Static::cast(node.clone())
                    .and_then(|item| Some((item.name()?, item.attrs().collect())))
            })
    };
    plain(constant, declared)
        && readers.iter().all(|reader| {
            plain(&reader.name, |node| {
                let function = ast::Fn::cast(node.clone())?;
                Some((function.name()?, function.attrs().collect()))
            })
        })
}

fn is_inert(attribute: &ast::Attr) -> bool {
    attribute
        .simple_name()
        .is_some_and(|name| INERT.contains(&name.as_str()))
}

/// Whether every assertion of `test` that calls one of `readers`
/// calls that reader, not another item of its name.
///
/// The caller asks separately whether the assertion runs (#18859).
pub(in crate::analysis) fn test_calls_the_readers(
    test: &TestSummary,
    readers: &[&FunctionSummary],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    readers.iter().all(|reader| {
        test.assertions
            .iter()
            .filter(|oracle| mentions_call(&oracle.text, &reader.name))
            .flat_map(|oracle| call_prefixes(&oracle.text, &reader.name))
            .all(|prefix| {
                targeted_free_call_reaches_owner(test, reader, prefix.as_deref(), index, syntax)
            })
    })
}

/// The path before each `name(` in `text`: `Some("demo")` for
/// `demo::name(..)`, `None` for a bare call.
fn call_prefixes(text: &str, name: &str) -> Vec<Option<String>> {
    let in_path = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':';
    let masked = mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            masked
                .get(at + name.len()..)
                .is_some_and(|after| after.trim_start().starts_with('('))
        })
        .filter_map(|(at, _)| {
            let before = masked.get(..at)?;
            let path = before.trim_end_matches(in_path).len();
            let prefix = before.get(path..)?;
            if prefix.is_empty() {
                return Some(None);
            }
            // `my_name(` calls another function.
            prefix.strip_suffix("::").map(|path| Some(path.to_string()))
        })
        .collect()
}

/// How often `text` spells the identifier `name` outside comments and strings.
pub(super) fn spellings(text: &str, name: &str) -> usize {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let masked = mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            masked
                .get(..*at)
                .is_some_and(|before| !before.ends_with(word))
                && masked
                    .get(at + name.len()..)
                    .is_some_and(|after| !after.starts_with(word))
        })
        .count()
}
