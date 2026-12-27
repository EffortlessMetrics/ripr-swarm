//! Property tests written in a file's own quickcheck or proptest macro
//! (#21352).
//!
//! indexmap passes whole `fn` items to `quickcheck_limit!`, a `macro_rules!`
//! in the same file that writes each one inside a `#[test]` and hands it to
//! quickcheck. The index holds no test for them. This reads such an invocation
//! as tests whose body is the property, for the always-run rule only: the
//! framework chooses the inputs, so nothing here can credit a finding.

use crate::analysis::facts::TestFact;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::ra::summarize_file_with_parser;
use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode, ast,
    ast::{HasAttrs, HasModuleItem, HasName},
};
use std::path::Path;

/// Every property of the workspace that a same-file macro runs as a test.
pub(super) fn wrapped_property_tests(index: &RustIndex) -> Vec<TestFact> {
    index
        .files()
        .iter()
        .flat_map(|(path, facts)| properties_in(path, facts.data().source.as_ref()))
        .collect()
}

fn properties_in(path: &Path, source: &str) -> Vec<TestFact> {
    if !source.contains("macro_rules!")
        || !source.contains("#[test]")
        || !(source.contains("quickcheck") || source.contains("proptest"))
    {
        return Vec::new();
    }
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    // An inner attribute such as `#![cfg(..)]` may remove the file.
    if file.attrs().next().is_some() {
        return Vec::new();
    }
    let definitions: Vec<ast::MacroRules> = file
        .syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .collect();
    let mut found = Vec::new();
    for call in file
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| runs_in_every_test_build(call))
    {
        let Some(name) = call
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
        else {
            continue;
        };
        let mut named = definitions
            .iter()
            .filter(|rules| rules.name().is_some_and(|own| own.text() == name.text()));
        let (Some(rules), None) = (named.next(), named.next()) else {
            continue;
        };
        if rules
            .token_tree()
            .is_some_and(|body| wraps_properties(body.syntax()))
            && let Some(items) = call.token_tree()
        {
            found.extend(read_properties(path, source, items.syntax()));
        }
    }
    found
}

/// Whether the invocation stands at module level under no attribute but
/// `#[cfg(test)]`.
fn runs_in_every_test_build(call: &ast::MacroCall) -> bool {
    call.attrs().next().is_none()
        && call
            .syntax()
            .ancestors()
            .skip(1)
            .all(|node| match node.kind() {
                SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST | SyntaxKind::MACRO_ITEMS => true,
                SyntaxKind::MODULE => ast::Module::cast(node).is_some_and(|module| {
                    module
                        .attrs()
                        .all(|attr| compact(attr.syntax()) == "#[cfg(test)]")
                }),
                _ => false,
            })
}

/// Whether one arm of a `macro_rules!` body takes `fn $name(..) { $($code)* }`
/// items and writes, for each, a `#[test] fn $name()` that holds `$($code)*`
/// and names the property framework.
fn wraps_properties(body: &SyntaxNode) -> bool {
    let parts: Vec<String> = body
        .children()
        .filter(|node| node.kind() == SyntaxKind::TOKEN_TREE)
        .map(|node| compact(&node))
        .collect();
    let (arms, rest) = parts.as_chunks::<2>();
    rest.is_empty()
        // An invocation takes the first arm that matches, and only an arm
        // that starts with a marker such as `@as_items` cannot match functions.
        && arms
            .iter()
            .find(|[matcher, _]| !matcher[1..].starts_with('@'))
            .is_some_and(|[matcher, written]| {
            let Some((name, after)) = matcher
                .split_once("fn$")
                .and_then(|(_, rest)| rest.split_once(":ident("))
            else {
                return false;
            };
            let Some((code, _)) = after
                .split_once("{$($")
                .and_then(|(_, rest)| rest.split_once(":tt)*}"))
            else {
                return false;
            };
            let test = written.find("#[test]");
            let function = written.find(&format!("fn${name}(){{"));
            let held = written.find(&format!("{{$(${code})*}}"));
            matches!((test, function, held), (Some(test), Some(function), Some(held))
                if test < function && function < held)
                && (written.contains("quickcheck(") || written.contains("proptest"))
                && !["#[cfg", "#[ignore", "#[should_panic"]
                    .iter()
                    .any(|refused| written.contains(refused))
        })
}

/// The source text of a node without trivia.
fn compact(node: &SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

/// The `fn` items of an invocation as tests, at their own lines.
fn read_properties(path: &Path, source: &str, items: &SyntaxNode) -> Vec<TestFact> {
    let range = items.text_range();
    let (start, end) = (usize::from(range.start()) + 1, usize::from(range.end()) - 1);
    let Some(inner) = source.get(start..end) else {
        return Vec::new();
    };
    let parsed = SourceFile::parse(inner, Edition::CURRENT);
    if !parsed.errors().is_empty() {
        return Vec::new();
    }
    let mut text = "\n".repeat(source[..start].matches('\n').count());
    let mut copied = 0;
    for item in parsed.tree().items() {
        let ast::Item::Fn(function) = item else {
            return Vec::new();
        };
        let Some(keyword) = function.fn_token() else {
            return Vec::new();
        };
        let at = usize::from(keyword.text_range().start());
        text.push_str(&inner[copied..at]);
        text.push_str("#[test] ");
        copied = at;
    }
    text.push_str(&inner[copied..]);
    summarize_file_with_parser(path, &text)
        .map(|facts| facts.tests)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRAPPER: &str = r#"
macro_rules! limited {
    (@as_items $($i:item)*) => ($($i)*);
    {
        $(
            $(#[$m:meta])*
            fn $fn_name:ident($($arg_name:ident : $arg_ty:ty),*) -> $ret:ty {
                $($code:tt)*
            }
        )*
    } => (
        quickcheck::quickcheck! {
            @as_items
            $(
                #[test]
                $(#[$m])*
                fn $fn_name() {
                    fn prop($($arg_name: $arg_ty),*) -> $ret {
                        $($code)*
                    }
                    QuickCheck::new().quickcheck(prop as fn($($arg_ty),*) -> $ret);
                }
            )*
        }
    )
}

limited! {
    fn doubles(n: u32) -> () {
        assert_eq!(double(n), n + n);
    }

    #[ignore]
    fn slow(n: u32) -> () {
        assert_eq!(double(n), n + n);
    }
}
"#;

    fn read(source: &str) -> Vec<(String, usize, usize, bool)> {
        properties_in(Path::new("tests/quick.rs"), source)
            .into_iter()
            .map(|test| {
                (
                    test.name.clone(),
                    test.start_line,
                    test.assertions.first().map_or(0, |first| first.line),
                    super::super::super::gap_admission::is_ignored(&test),
                )
            })
            .collect()
    }

    #[test]
    fn a_wrapper_invocation_reads_as_tests_at_their_own_lines() {
        assert_eq!(
            read(WRAPPER),
            [
                ("doubles".to_string(), 31, 32, false),
                ("slow".to_string(), 36, 37, true),
            ]
        );
    }

    #[test]
    fn a_macro_that_may_not_run_the_property_reads_as_nothing() {
        for (from, to) in [
            // Not a test.
            ("                #[test]\n", ""),
            // The property is dropped.
            ("                        $($code)*\n", ""),
            // The wrapper may be configured away or ignored.
            (
                "                #[test]\n",
                "                #[test]\n                #[cfg(slow)]\n",
            ),
            ("limited! {\n", "#[cfg(slow)]\nlimited! {\n"),
            ("\nmacro_rules!", "#![cfg(slow)]\nmacro_rules!"),
            // Which definition the call names is open.
            (
                "limited! {\n",
                "macro_rules! limited { () => {}; }\nlimited! {\n",
            ),
            // Not only functions.
            ("    #[ignore]\n", "    const N: u32 = 1;\n    #[ignore]\n"),
        ] {
            assert!(WRAPPER.contains(from), "premise: {from:?}");
            assert_eq!(read(&WRAPPER.replacen(from, to, 1)), [], "{to:?}");
        }
    }
}
