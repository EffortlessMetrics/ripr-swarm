//! #21255: whether a test written for a constant's new value may decide the
//! constant's flow. The evaluation reads names by spelling, so before it
//! credits such a test the constant and its readers must be what every build
//! compiles, and each call in the test must reach the reader it names.

use super::mentions_call;
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::operand_pin::whole_word_count;
use crate::analysis::classify::owner_pin::targeted_free_call_reaches_owner;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasName},
};

/// Attributes that leave an item's presence and body as written.
const INERT: [&str; 6] = ["allow", "deny", "doc", "expect", "inline", "must_use"];

/// An item's name and its attributes.
type Declared = (ast::Name, Vec<ast::Attr>);

/// Whether `source` declares `constant` and each of `readers` in items that
/// carry only inert attributes, in modules without a `cfg`. A `cfg` may compile
/// another declaration in their place, and an attribute macro may rewrite them.
/// An item a macro writes is not found and refuses.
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
    let plain = |name: &str, of: fn(&SyntaxNode) -> Option<Declared>| {
        let mut named = root
            .syntax()
            .descendants()
            .filter_map(|node| Some((of(&node)?, node)))
            .filter(|((item, _), _)| item.text().trim_start_matches("r#") == name);
        matches!(
            (named.next(), named.next()),
            (Some(((_, attributes), node)), None)
                if attributes.iter().all(is_inert) && !stands_in_a_conditional_module(&node)
        )
    };
    plain(constant, declared_constant)
        && readers
            .iter()
            .all(|reader| plain(&reader.name, declared_function))
}

fn declared_constant(node: &SyntaxNode) -> Option<Declared> {
    if let Some(item) = ast::Const::cast(node.clone()) {
        return Some((item.name()?, item.attrs().collect()));
    }
    let item = ast::Static::cast(node.clone())?;
    Some((item.name()?, item.attrs().collect()))
}

fn declared_function(node: &SyntaxNode) -> Option<Declared> {
    let function = ast::Fn::cast(node.clone())?;
    Some((function.name()?, function.attrs().collect()))
}

/// Whether a build may leave out a module around `item`, or the whole file.
/// A `cfg_attr` on the file mostly adds `no_std` or a feature, so it counts
/// only when it adds a `cfg`.
fn stands_in_a_conditional_module(item: &SyntaxNode) -> bool {
    item.ancestors().skip(1).any(|around| {
        around
            .children()
            .filter_map(ast::Attr::cast)
            .any(|attribute| match attribute.meta() {
                Some(ast::Meta::CfgMeta(_)) => true,
                Some(ast::Meta::CfgAttrMeta(adds)) => {
                    !ast::SourceFile::can_cast(around.kind())
                        || adds
                            .metas()
                            .any(|meta| matches!(meta, ast::Meta::CfgMeta(_)))
                }
                _ => false,
            })
    })
}

pub(super) fn is_inert(attribute: &ast::Attr) -> bool {
    attribute
        .simple_name()
        .is_some_and(|name| INERT.contains(&name.as_str()))
}

/// Whether the file before the diff had the same `readers` of the same
/// `constant`. The old value is evaluated through the new text of each reader,
/// so with `n <= 12` rewritten to `n <= LIMIT` beside `LIMIT` 10 to 12 it
/// answers for a function no version has. Comments, whitespace
/// and inert attributes may differ. The constant and the readers stand in the
/// modules they stood in, so an unedited `LIMIT` in a reader is not one that
/// the diff stops importing.
///
/// `changed` is the diff of the file that holds the constant and its readers.
pub(in crate::analysis) fn readers_are_unedited(
    source: &str,
    changed: Option<&ChangedFile>,
    constant: &str,
    readers: &[&FunctionSummary],
) -> bool {
    let Some(before) = changed.and_then(|changed| reconstruct_old_source(source, changed)) else {
        return false;
    };
    if !const_items_are_plain(&before, constant, readers) {
        return false;
    }
    let (Some(before), Some(after)) = (
        parse_clean_source_file_memoized(&before),
        parse_clean_source_file_memoized(source),
    ) else {
        return false;
    };
    let (before, after) = (before.tree(), after.tree());
    // The two versions of an item, where both stand in the same place.
    let versions = |name: &str, of: fn(&SyntaxNode) -> Option<Declared>| {
        let find = |file: &ast::SourceFile| {
            file.syntax().descendants().find(|node| {
                of(node).is_some_and(|(item, _)| item.text().trim_start_matches("r#") == name)
            })
        };
        let (before, after) = (find(&before)?, find(&after)?);
        (enclosing(&before) == enclosing(&after)).then_some((before, after))
    };
    // An unedited `format!` may have been the file's own macro.
    let own_macros: Vec<String> = before
        .syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .filter_map(|rules| Some(rules.name()?.text().trim_start_matches("r#").to_string()))
        .collect();
    versions(constant, declared_constant).is_some()
        && readers.iter().all(|reader| {
            versions(&reader.name, declared_function).is_some_and(|(before, after)| {
                tokens(&before) == tokens(&after)
                    && !before
                        .descendants()
                        .filter_map(ast::MacroCall::cast)
                        .filter_map(|call| call.path()?.segment()?.name_ref())
                        .any(|called| {
                            own_macros
                                .iter()
                                .any(|own| called.text().trim_start_matches("r#") == own)
                        })
            })
        })
}

/// The names of the items around `item`.
pub(super) fn enclosing(item: &SyntaxNode) -> Vec<String> {
    item.ancestors()
        .skip(1)
        .filter_map(|node| Some(ast::AnyHasName::cast(node)?.name()?.text().to_string()))
        .collect()
}

/// What `item` spells apart from comments, whitespace and inert attributes.
pub(super) fn tokens(item: &SyntaxNode) -> Vec<String> {
    item.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .filter(|token| {
            !token
                .parent_ancestors()
                .filter_map(ast::Attr::cast)
                .any(|attribute| is_inert(&attribute))
        })
        .map(|token| token.text().to_string())
        .collect()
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
            .all(|oracle| {
                call_prefixes(&oracle.text, &reader.name).is_some_and(|prefixes| {
                    prefixes.iter().all(|prefix| {
                        let prefix = prefix.as_deref();
                        targeted_free_call_reaches_owner(test, reader, prefix, index, syntax)
                    })
                })
            })
    })
}

/// Like [`test_calls_the_readers`], but scans the whole test for `name(` call
/// sites (including bindings such as `let got = scale(2);`) and fails closed
/// when there is none to replay (#22119 import redirect).
pub(in crate::analysis) fn test_replay_calls_the_readers(
    test: &TestSummary,
    readers: &[&FunctionSummary],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    readers.iter().all(|reader| {
        let Some(prefixes) = reader_call_prefixes_in_test(test, &reader.name) else {
            return false;
        };
        if prefixes.is_empty() {
            return false;
        }
        prefixes.iter().all(|prefix| {
            targeted_free_call_reaches_owner(test, reader, prefix.as_deref(), index, syntax)
        })
    })
}

fn reader_call_prefixes_in_test(test: &TestSummary, name: &str) -> Option<Vec<Option<String>>> {
    let mut prefixes = call_prefixes(&test.body, name)?;
    for oracle in &test.assertions {
        if mentions_call(&oracle.text, name) {
            let Some(more) = call_prefixes(&oracle.text, name) else {
                return None;
            };
            prefixes.extend(more);
        }
    }
    Some(prefixes)
}

/// The path before each `name(` in `text`: `Some("demo")` for
/// `demo::name(..)`, `None` for a bare call. No answer for a path written with
/// a space or a comment in it.
fn call_prefixes(text: &str, name: &str) -> Option<Vec<Option<String>>> {
    let in_path = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':';
    let masked = mask_comments_and_strings(text);
    let mut prefixes = Vec::new();
    for (at, _) in masked.match_indices(name) {
        if !masked[at + name.len()..].trim_start().starts_with('(') {
            continue;
        }
        let path = masked[..at].trim_end_matches(in_path);
        let prefix = &masked[path.len()..at];
        if path.trim_end().ends_with("::") {
            return None;
        }
        if prefix.is_empty() {
            prefixes.push(None);
        } else if let Some(path) = prefix.strip_suffix("::") {
            prefixes.push(Some(path.to_string()));
        }
        // Otherwise `my_name(`, which calls another function.
    }
    Some(prefixes)
}

/// How often `text` spells the identifier `name` outside comments and strings.
pub(super) fn spellings(text: &str, name: &str) -> usize {
    whole_word_count(&mask_comments_and_strings(text), name)
}

/// `spellings` in a test body, less its plain imports: a doctest starts with
/// `use fx::scale;`. An import that renames (`use fx::LIMIT as MAX`) stays.
pub(super) fn spellings_past_imports(body: &str, name: &str) -> usize {
    let masked = mask_comments_and_strings(body);
    let imported: usize = masked
        .split_inclusive(';')
        .filter_map(|statement| {
            let (before, import) = statement.rsplit_once("use ")?;
            let starts = before
                .trim_end()
                .chars()
                .next_back()
                .is_none_or(|ch| matches!(ch, '{' | '}' | ']'));
            (starts && import.ends_with(';') && whole_word_count(import, "as") == 0)
                .then(|| whole_word_count(import, name))
        })
        .sum();
    whole_word_count(&masked, name).saturating_sub(imported)
}

/// How often a string in `text` spells `name` as an inline format argument, as
/// `"{NAME}"` and `"{:>NAME$}"` do. A plain string may look the same.
pub(super) fn formats_inline(text: &str, name: &str) -> usize {
    let sizes = text
        .match_indices(name)
        .filter(|(at, _)| text[at + name.len()..].starts_with('$'))
        .count();
    let values = text
        .match_indices('{')
        .filter(|(at, _)| {
            text[at + 1..]
                .trim_start()
                .strip_prefix(name)
                .is_some_and(|after| after.trim_start().starts_with(['}', ':']))
        })
        .count();
    sizes + values
}

/// Whether `text` is a standard assertion without a macro in its operands. Its
/// strings are then plain values, or its message, which no passing test prints.
pub(super) fn formats_only_its_message(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let Some((name, operands)) = masked.trim_start().split_once('!') else {
        return false;
    };
    matches!(name.trim_end(), "assert" | "assert_eq" | "assert_ne")
        && !operands
            .split('!')
            .skip(1)
            .any(|after| after.trim_start().starts_with(['(', '[', '{']))
}

/// Whether `name` in the body of `test` is a constant that `source`, the file
/// of the test, declares in the test's own module with a value written out
/// (`const LIMIT: u32 = fx::LIMIT;` is the crate's again). An import in the body, or a
/// path that ends in the name, may mean another one.
pub(in crate::analysis) fn test_declares_its_own(
    test: &TestSummary,
    source: &str,
    name: &str,
) -> bool {
    let body = mask_comments_and_strings(&test.body);
    if whole_word_count(&body, "use") > 0
        || body
            .split("::")
            .skip(1)
            .any(|segment| segment.trim_start().starts_with(name))
    {
        return false;
    }
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let root = parse.tree();
    let mut tests = root
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|own| own.text() == test.name.as_str())
        });
    let (Some(function), None) = (tests.next(), tests.next()) else {
        return false;
    };
    let around = function.syntax().parent();
    around.is_some_and(|around| {
        around.children().any(|item| {
            let value = match ast::Const::cast(item.clone()) {
                Some(constant) => constant.body(),
                None => ast::Static::cast(item.clone()).and_then(|value| value.body()),
            };
            matches!(value, Some(ast::Expr::Literal(_)))
                && declared_constant(&item).is_some_and(|(own, attributes)| {
                    own.text() == name && attributes.iter().all(is_inert)
                })
        })
    })
}
