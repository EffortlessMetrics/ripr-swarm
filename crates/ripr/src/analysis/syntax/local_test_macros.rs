//! Bounded expansion of same-file `macro_rules!` test generators (#5334).
//!
//! A test file can define a macro whose transcriber emits `#[test] fn`
//! and then invoke it once per case:
//!
//! ```text
//! macro_rules! age_case {
//!     ($name:ident, $age:expr, $want:expr) => {
//!         #[test]
//!         fn $name() { assert_eq!(is_adult($age), $want); }
//!     };
//! }
//! age_case!(seventeen_is_minor, 17, false);
//! ```
//!
//! The parser sees only opaque token trees, so these tests were never
//! indexed and the code they call read as unreached (`ungripped`, a false
//! gap). This module is not a macro evaluator. It expands exactly one shape
//! and refuses everything else:
//!
//! - the definition is the only `macro_rules!` of that name in the file,
//!   sits directly in the file or an inline module, and precedes the
//!   invocation, which sits in the same scope or a nested one;
//! - the invocation is at item position;
//! - every arm up to the selected one has a matcher of comma-separated
//!   `$name:fragment` metavariables only, each with an optional literal label
//!   (`uri = $uri:literal`) and the whole with an optional trailing comma
//!   (written, or `$(,)?`), a one-row matcher (below), or the
//!   closure-callback shape
//!   `$name:ident, [$input:expr,] |$param:ident| $body:block` (#6649);
//!   the selected arm is the first whose metavariable count matches the
//!   invocation's top-level arguments (an `ident`, `literal`, `block` or `tt`
//!   argument must also have that shape);
//! - the selected transcriber contains `#[test]`; its only repetition is
//!   the table form below;
//! - no `use` in the file imports the generator's name, and the expansion
//!   carries no `cfg` (other than `cfg(test)`) or `cfg_attr` attribute.
//!
//! The table form is a whole-matcher repetition `$( row ) sep? *` (or `+`)
//! whose row is `$name:ident`, `literal`, `tt` or `block` variables,
//! literal `,`, `;`, `:` or `=>` tokens, and delimited groups of comma-separated
//! metavariables (an `expr` outside a group needs a `,`, `;` or `=>` after it),
//! paired with a transcriber that is exactly one separator-free
//! `$( body )*`. The invocation must split into rows with nothing left
//! over; the body is emitted once per row. This is itoa's
//! `test! { name(value, expected) ... }` table (#6925). The repetition may be
//! followed by one optional trailing separator, `$(,)?` or `$(;)?`, and the
//! invocation may then end in that one token (#20304).
//!
//! A one-row matcher (#18064) is that row without the repetition, with at
//! least one separator that is not a comma: heck's
//! `($t:ident : $s1:expr => $s2:expr)`. The invocation must be exactly one
//! row, the transcriber is the plain body, and the expansion must pass the
//! arrow-row refusals (one assertion-only `#[test] fn`, no scope word).
//!
//! Each metavariable is replaced by its argument's source text (an `expr`
//! argument of more than one element is wrapped in parentheses to keep its
//! precedence). The result
//! is plain Rust that the ordinary file-fact producer parses.

use ra_ap_syntax::ast::{HasAttrs, HasGenericParams, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, ast};
use std::collections::{BTreeMap, BTreeSet};

use super::nesting::parse_clean_source_file;
use super::owner_pin::{OwnerPinAssertions, owner_pin_assertions, supported_item_context};
use super::ra::{LineIndex, summarize_file_with_parser};
use crate::analysis::facts::TestFact;
use argument_matcher::{ArgumentMatcher, argument_matcher};
use std::path::Path;

/// One invocation of a same-file test-generating macro, expanded to Rust
/// source text. Lines are 1-based and name the invocation in the original
/// file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExpandedLocalTestMacro {
    pub macro_name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}

/// Expands every item-position invocation of a same-file test-generating
/// `macro_rules!` that fits the bounded shape in the module docs. A source
/// that does not parse cleanly yields nothing.
pub(crate) fn expand_local_test_macros(source: &str) -> Vec<ExpandedLocalTestMacro> {
    if !source.contains("macro_rules") || !source.contains("test") {
        return Vec::new();
    }
    // Pure in the source text; every overlapping index of a diff run expands
    // the same files again (#5363), on pool workers that hold no run scope
    // too, so a long-lived server also keeps the expansion by exact text
    // (#13754).
    static KEPT: std::sync::LazyLock<
        crate::analysis::process_text_memo::ProcessTextMemo<(), Vec<ExpandedLocalTestMacro>>,
    > = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        source,
        |expanded| {
            expanded
                .iter()
                .map(|one| one.text.len() + 64)
                .sum::<usize>()
                + 1
        },
        || {
            super::run_memo::memoize(super::run_memo::Product::LocalTestMacros, 0, source, || {
                expand_local_test_macros_uncached(source)
            })
        },
    )
}

/// [`expand_local_test_macros`] for a file that sees `imported` macro
/// definitions defined elsewhere (#6925): one line of `macro_rules!` items
/// the facts pass resolved from the file's `#[macro_use]` modules and its
/// parent modules. They are spliced in front of the first item, so every
/// check the expander makes (unique name, precedes the invocation, no
/// `use` of the name, no local macro in the body) covers them too, and the
/// reported lines are the file's own.
pub(crate) fn expand_local_test_macros_with(
    source: &str,
    imported: &super::macro_scope::ImportedMacros,
) -> Vec<ExpandedLocalTestMacro> {
    if imported.is_empty() {
        return expand_local_test_macros(source);
    }
    let Some(spliced) = super::macro_scope::splice_imported_macros(source, imported) else {
        return expand_local_test_macros(source);
    };
    expand_local_test_macros(&spliced)
        .into_iter()
        .map(|mut expansion| {
            expansion.start_line = expansion
                .start_line
                .saturating_sub(super::macro_scope::SPLICED_LINES);
            expansion.end_line = expansion
                .end_line
                .saturating_sub(super::macro_scope::SPLICED_LINES);
            expansion
        })
        .collect()
}

fn expand_local_test_macros_uncached(source: &str) -> Vec<ExpandedLocalTestMacro> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    let root = parse.tree();
    let (definitions, local_macros) = local_test_macro_definitions(root.syntax());
    let imported = imported_names(root.syntax());
    let lines = LineIndex::new(source);
    let mut expanded = super::passthrough_item_macros::passthrough_item_expansions(
        root.syntax(),
        &lines,
        &local_macros,
    );
    let mut generated = Vec::new();
    for call in root.syntax().descendants().filter_map(ast::MacroCall::cast) {
        if !is_item_position(call.syntax()) {
            continue;
        }
        let Some(name) = call.path().map(|path| path.syntax().text().to_string()) else {
            continue;
        };
        let Some(definition) = definitions.get(&name) else {
            continue;
        };
        // An attribute on the call (`#[cfg(..)]`) or a cfg on an enclosing
        // module or the file decides whether rustc compiles the generated
        // test at all; refuse rather than index a test that may not exist.
        if !in_definition_scope(&call, definition)
            || imported.contains(&name)
            || call.attrs().next().is_some()
            || !supported_item_context(call.syntax())
        {
            continue;
        }
        let Some(tree) = call.token_tree() else {
            continue;
        };
        // A repetition arm reads the whole token tree, so a comma layout
        // `top_level_arguments` refuses is not yet a refusal.
        let arguments = top_level_arguments(&tree);
        let Some(text) = expand(definition, &tree, arguments.as_deref(), &local_macros) else {
            continue;
        };
        let range = call.syntax().text_range();
        generated.push(ExpandedLocalTestMacro {
            macro_name: name,
            start_line: lines.line(range.start()),
            end_line: lines.line_for_range_end(range.end()),
            text,
        });
    }
    // The isolated expansion never sees a sibling or module-level `fn` that
    // shadows a glob-imported callee (#9967).
    if !generated.is_empty() {
        let texts = generated
            .iter()
            .map(|expansion: &ExpandedLocalTestMacro| expansion.text.as_str());
        if let Some(local) =
            super::passthrough_item_macros::LocalFnBindings::read(root.syntax(), texts)
        {
            generated.retain(|expansion| !local.shadow(&expansion.text));
            expanded.append(&mut generated);
        }
    }
    expanded.sort_by_key(|expansion| (expansion.start_line, expansion.end_line));
    expanded
}

/// Assertion-admission facts for the tests one invocation generates, in
/// the expansion's own line coordinates. The index pins a generated test's
/// lines to its invocation; admission reads the expanded text, where the
/// test is an ordinary `#[test] fn`.
#[derive(Clone, Debug)]
pub(crate) struct GeneratedTestPins {
    pub start_line: usize,
    pub end_line: usize,
    pub pins: OwnerPinAssertions,
    pub tests: Vec<TestFact>,
}

/// [`GeneratedTestPins`] for every expandable invocation in one file.
pub(crate) fn generated_test_pins(
    path: &Path,
    source: &str,
    imported: &super::macro_scope::ImportedMacros,
    trusted: &[&str],
) -> Vec<GeneratedTestPins> {
    expand_local_test_macros_with(source, imported)
        .into_iter()
        .filter_map(|expansion| {
            let tests = summarize_file_with_parser(path, &expansion.text)
                .ok()?
                .tests;
            Some(GeneratedTestPins {
                start_line: expansion.start_line,
                end_line: expansion.end_line,
                pins: owner_pin_assertions(&expansion.text, trusted),
                tests,
            })
        })
        .collect()
}

/// Unique same-file definitions whose body mentions a `#[test]` attribute,
/// and the name of every macro the file defines.
pub(super) fn local_test_macro_definitions(
    root: &SyntaxNode,
) -> (BTreeMap<String, ast::MacroRules>, BTreeSet<String>) {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut candidates = BTreeMap::new();
    for node in root.descendants() {
        let rule = ast::MacroRules::cast(node.clone());
        let name = rule
            .as_ref()
            .and_then(|item| item.name())
            .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()));
        let Some(name) = name else {
            continue;
        };
        let name = name.text().to_string();
        *counts.entry(name.clone()).or_default() += 1;
        // `supported_item_context` also refuses a definition behind a cfg:
        // another `case!` may be in scope when it is off.
        if let Some(rule) = rule
            && !name.starts_with("r#")
            && is_item_position(rule.syntax())
            && supported_item_context(rule.syntax())
            && rule
                .token_tree()
                .is_some_and(|tree| has_test_attribute(&tree))
        {
            candidates.insert(name, rule);
        }
    }
    candidates.retain(|name, _| counts.get(name) == Some(&1));
    (candidates, counts.into_keys().collect())
}

pub(super) fn is_item_position(node: &SyntaxNode) -> bool {
    node.parent().is_some_and(|parent| {
        ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
    })
}

pub(super) fn in_definition_scope(call: &ast::MacroCall, definition: &ast::MacroRules) -> bool {
    let Some(scope) = definition.syntax().parent() else {
        return false;
    };
    definition.syntax().text_range().end() <= call.syntax().text_range().start()
        && call.syntax().ancestors().any(|ancestor| ancestor == scope)
}

fn has_test_attribute(tree: &ast::TokenTree) -> bool {
    let tokens = code_tokens(tree.syntax());
    tokens.windows(4).any(|window| {
        window[0].kind() == SyntaxKind::POUND
            && window[1].kind() == SyntaxKind::L_BRACK
            && window[2].text() == "test"
            && window[3].kind() == SyntaxKind::R_BRACK
    })
}

pub(super) fn code_tokens(node: &SyntaxNode) -> Vec<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect()
}

/// A token tree's direct children without its delimiters or trivia.
pub(super) fn inner_elements(tree: &SyntaxNode) -> Vec<NodeOrToken<SyntaxNode, SyntaxToken>> {
    let mut elements: Vec<_> = tree
        .children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect();
    if elements.len() < 2 {
        return Vec::new();
    }
    elements.remove(0);
    elements.pop();
    elements
}

/// One invocation argument: its source text and the kinds of its
/// top-level elements.
#[derive(Clone)]
pub(super) struct Argument {
    text: String,
    kinds: Vec<SyntaxKind>,
}

impl Argument {
    fn single(&self) -> Option<SyntaxKind> {
        match self.kinds.as_slice() {
            [kind] => Some(*kind),
            _ => None,
        }
    }
}

/// Splits an invocation's token tree at top-level commas. A trailing comma
/// is dropped; an empty argument between commas refuses.
pub(super) fn top_level_arguments(tree: &ast::TokenTree) -> Option<Vec<Argument>> {
    let elements = inner_elements(tree.syntax());
    let mut arguments = Vec::new();
    let mut current: Vec<NodeOrToken<SyntaxNode, SyntaxToken>> = Vec::new();
    for element in elements {
        if element.kind() == SyntaxKind::COMMA {
            arguments.push(argument(&current)?);
            current.clear();
        } else {
            current.push(element);
        }
    }
    if !current.is_empty() {
        arguments.push(argument(&current)?);
    }
    Some(arguments)
}

fn argument(elements: &[NodeOrToken<SyntaxNode, SyntaxToken>]) -> Option<Argument> {
    let first = elements.first()?;
    let last = elements.last()?;
    let start = first.text_range().start();
    let end = last.text_range().end();
    let parent = match first {
        NodeOrToken::Node(node) => node.parent()?,
        NodeOrToken::Token(token) => token.parent()?,
    };
    // Sliced, not copied: a row's arguments share the invocation as parent,
    // and copying it per argument made a table's cost rows times its size.
    let base = parent.text_range().start();
    let text = parent
        .text()
        .slice(ra_ap_syntax::TextRange::new(start - base, end - base))
        .to_string();
    Some(Argument {
        text,
        kinds: elements.iter().map(|element| element.kind()).collect(),
    })
}

pub(super) fn invocation_ends_with_comma(invocation: &ast::TokenTree) -> bool {
    inner_elements(invocation.syntax())
        .last()
        .is_some_and(|element| element.kind() == SyntaxKind::COMMA)
}

/// A matcher `$name:ident, [$input:expr,] |$param:ident| $body:block` for
/// test generators that run asserts inside a closure the generated test
/// always calls (#6649).
struct ClosureCallbackMatcher {
    variables: Vec<(String, String)>,
    param: String,
    body: String,
}

fn closure_callback_matcher(matcher: &SyntaxNode) -> Option<ClosureCallbackMatcher> {
    let elements = inner_elements(matcher);
    let mut index = 0;
    let mut variables = Vec::new();
    while index < elements.len() {
        let dollar = elements.get(index)?;
        if dollar.kind() != SyntaxKind::DOLLAR {
            return None;
        }
        let name = elements.get(index + 1)?;
        let colon = elements.get(index + 2)?;
        let fragment = elements.get(index + 3)?;
        if !is_identifier(name.kind())
            || colon.kind() != SyntaxKind::COLON
            || !is_identifier(fragment.kind())
        {
            return None;
        }
        let fragment = element_text(fragment);
        if !matches!(fragment.as_str(), "ident" | "expr" | "block") {
            return None;
        }
        variables.push((element_text(name), fragment));
        index += 4;
        if index >= elements.len() {
            break;
        }
        // The binder splits the invocation at commas, so a callback without
        // the comma before its `|` is outside the shape and refuses.
        if elements.get(index)?.kind() != SyntaxKind::COMMA {
            return None;
        }
        index += 1;
        if index >= elements.len() {
            return None;
        }
        if elements.get(index)?.kind() == SyntaxKind::PIPE {
            break;
        }
    }
    if variables.is_empty()
        || variables.first()?.1 != "ident"
        || variables.len() > 3
        || (variables.len() == 3 && variables.get(1)?.1 != "expr")
    {
        return None;
    }
    if elements.get(index)?.kind() != SyntaxKind::PIPE {
        return None;
    }
    index += 1;
    let param = parse_metavariable(&elements, &mut index, "ident")?;
    if elements.get(index)?.kind() != SyntaxKind::PIPE {
        return None;
    }
    index += 1;
    let body = parse_metavariable(&elements, &mut index, "block")?;
    if index != elements.len() {
        return None;
    }
    Some(ClosureCallbackMatcher {
        variables,
        param,
        body,
    })
}

fn parse_metavariable(
    elements: &[NodeOrToken<SyntaxNode, SyntaxToken>],
    index: &mut usize,
    fragment: &str,
) -> Option<String> {
    let dollar = elements.get(*index)?;
    let name = elements.get(*index + 1)?;
    let colon = elements.get(*index + 2)?;
    let kind = elements.get(*index + 3)?;
    if dollar.kind() != SyntaxKind::DOLLAR
        || !is_identifier(name.kind())
        || colon.kind() != SyntaxKind::COLON
        || !is_identifier(kind.kind())
        || element_text(kind) != fragment
    {
        return None;
    }
    let name = element_text(name);
    *index += 4;
    Some(name)
}

/// Parses `|ident| { .. }` from one invocation argument, reading its
/// top-level tokens with trivia skipped. The outer `None` means ripr cannot
/// tell whether rustc matches (a keyword parameter, a comment inside the
/// shape) and the invocation is refused; `Some(None)` is a shape rustc
/// rejects, so it tries the next arm.
fn closure_callback_tail(argument: &Argument) -> Option<Option<(String, Argument)>> {
    let [
        SyntaxKind::PIPE,
        param_kind,
        SyntaxKind::PIPE,
        SyntaxKind::TOKEN_TREE,
    ] = argument.kinds.as_slice()
    else {
        return Some(None);
    };
    if param_kind.is_keyword(ra_ap_syntax::Edition::CURRENT) {
        return None;
    }
    if *param_kind != SyntaxKind::IDENT {
        return Some(None);
    }
    // The argument text starts at its first token, the opening `|`. An
    // identifier holds no `|`, so the next one closes the parameter unless
    // a comment sits between them, which is refused below.
    let rest = argument.text.strip_prefix('|')?;
    let (param, body_text) = rest.split_once('|')?;
    let param = param.trim();
    if param.is_empty() || param.contains(|ch: char| ch.is_whitespace() || ch == '/') {
        return None;
    }
    // Exactly one token tree follows the parameter; a comment before it
    // is refused, and only a brace-delimited tree is a `block`.
    let body_text = body_text.trim_start();
    if body_text.starts_with('/') {
        return None;
    }
    if !body_text.starts_with('{') {
        return Some(None);
    }
    let body = Argument {
        text: body_text.to_string(),
        kinds: vec![SyntaxKind::TOKEN_TREE],
    };
    Some(Some((param.to_string(), body)))
}

/// Binds the closure-callback matcher to the invocation's arguments. The
/// outer `None` means a fragment cannot be decided (the expander refuses);
/// `Some(None)` means rustc would reject this arm and try the next one. The
/// closure parameter is any identifier: it is substituted with the actual
/// name the invocation wrote.
fn closure_callback_bindings(
    matcher: &ClosureCallbackMatcher,
    arguments: &[Argument],
) -> Option<Option<BTreeMap<String, (String, Argument)>>> {
    let expected = matcher.variables.len() + 1;
    if arguments.len() != expected {
        return Some(None);
    }
    let Some((param, body)) = closure_callback_tail(arguments.get(matcher.variables.len())?)?
    else {
        return Some(None);
    };
    let mut bindings = BTreeMap::new();
    for ((name, fragment), argument) in matcher.variables.iter().zip(arguments) {
        if !argument_fits(fragment, argument)? {
            return Some(None);
        }
        bindings.insert(name.clone(), (fragment.clone(), argument.clone()));
    }
    bindings.insert(
        matcher.param.clone(),
        (
            "ident".to_string(),
            Argument {
                text: param,
                kinds: vec![SyntaxKind::IDENT],
            },
        ),
    );
    bindings.insert(matcher.body.clone(), ("block".to_string(), body));
    Some(Some(bindings))
}

/// A matcher of comma-separated `$name:fragment` metavariables, as
/// `(name, fragment)` pairs; `None` for any other matcher.
pub(super) fn simple_matcher(matcher: &SyntaxNode) -> Option<Vec<(String, String)>> {
    let elements = inner_elements(matcher);
    let mut variables = Vec::new();
    let mut index = 0;
    while index < elements.len() {
        let dollar = elements.get(index)?;
        let name = elements.get(index + 1)?;
        let colon = elements.get(index + 2)?;
        let fragment = elements.get(index + 3)?;
        if dollar.kind() != SyntaxKind::DOLLAR
            || !is_identifier(name.kind())
            || colon.kind() != SyntaxKind::COLON
            || !is_identifier(fragment.kind())
        {
            return None;
        }
        variables.push((element_text(name), element_text(fragment)));
        index += 4;
        match elements.get(index) {
            None => break,
            // A comma after the last metavariable is a literal the
            // invocation must carry, which this reader does not model.
            Some(separator) if separator.kind() == SyntaxKind::COMMA => {
                index += 1;
                if index == elements.len() {
                    return None;
                }
            }
            Some(_) => return None,
        }
    }
    Some(variables)
}

fn is_identifier(kind: SyntaxKind) -> bool {
    kind == SyntaxKind::IDENT || kind.is_keyword(ra_ap_syntax::Edition::CURRENT)
}

fn element_text(element: &NodeOrToken<SyntaxNode, SyntaxToken>) -> String {
    match element {
        NodeOrToken::Node(node) => node.text().to_string(),
        NodeOrToken::Token(token) => token.text().to_string(),
    }
}

/// Whether rustc would match `argument` against `fragment`: `Some(false)`
/// moves on to the next arm, as rustc does; `None` means ripr cannot tell,
/// and the invocation is refused rather than guessing an arm.
pub(super) fn argument_fits(fragment: &str, argument: &Argument) -> Option<bool> {
    match fragment {
        "ident" => match argument.single() {
            Some(SyntaxKind::IDENT) => Some(true),
            Some(kind) if kind.is_keyword(ra_ap_syntax::Edition::CURRENT) => None,
            _ => Some(false),
        },
        "literal" => Some(match argument.kinds.as_slice() {
            [kind] => is_literal_fragment(*kind),
            [SyntaxKind::MINUS, kind] => kind.is_literal(),
            _ => false,
        }),
        "block" => Some(
            argument.single() == Some(SyntaxKind::TOKEN_TREE) && argument.text.starts_with('{'),
        ),
        // The token-tree parser splits joint punctuation (`..`, `::`, `->`)
        // that rustc reads as one `tt`, so several elements are uncertain.
        "tt" => argument.single().is_some().then_some(true),
        "expr" => Some(is_expression(&argument.text)),
        _ => None,
    }
}

fn is_literal_fragment(kind: SyntaxKind) -> bool {
    kind.is_literal() || matches!(kind, SyntaxKind::TRUE_KW | SyntaxKind::FALSE_KW)
}

fn is_expression(text: &str) -> bool {
    parse_clean_source_file(&format!("fn __ripr_fragment() {{ let _ = {text}; }}")).is_some()
}

/// Selects the first arm the arguments fit, refusing when an earlier arm
/// is outside the bounded shape, then substitutes into its transcriber.
fn expand(
    definition: &ast::MacroRules,
    invocation: &ast::TokenTree,
    arguments: Option<&[Argument]>,
    local_macros: &BTreeSet<String>,
) -> Option<String> {
    let body = definition.token_tree()?;
    let elements = inner_elements(body.syntax());
    let mut index = 0;
    while index < elements.len() {
        let matcher = elements.get(index)?.as_node()?.clone();
        let eq = elements.get(index + 1)?;
        let gt = elements.get(index + 2)?;
        let transcriber = elements.get(index + 3)?.as_node()?.clone();
        if eq.kind() != SyntaxKind::EQ || gt.kind() != SyntaxKind::R_ANGLE {
            return None;
        }
        index += 4;
        if elements
            .get(index)
            .is_some_and(|separator| separator.kind() == SyntaxKind::SEMICOLON)
        {
            index += 1;
        }
        if let Some(repetition) = repetition_matcher(&matcher) {
            // The arm is the one rustc picks only when every row fits; a
            // row that does not could mean a later arm, which this
            // expander does not guess.
            let rows = match_rows(&repetition, invocation)?;
            let arrow_rows = repetition
                .row
                .iter()
                .any(|item| matches!(item, RowItem::Separator(RowSeparator::FatArrow)));
            return expand_rows(&transcriber, &rows, local_macros, arrow_rows);
        }
        if let Some(callback) = closure_callback_matcher(&matcher) {
            let arguments = arguments?;
            if invocation_ends_with_comma(invocation) {
                return None;
            }
            // A shape mismatch is rustc moving to the next arm, not a
            // reason to abandon the whole expansion.
            let Some(bindings) = closure_callback_bindings(&callback, arguments)? else {
                continue;
            };
            let tree = ast::TokenTree::cast(transcriber.clone())?;
            if !has_test_attribute(&tree) || invokes_local_macro(&tree, local_macros) {
                return None;
            }
            let text = substitute(&transcriber, |name| {
                bindings
                    .get(name)
                    .map(|(fragment, argument)| (fragment.as_str(), argument))
            })?;
            return (!text_invokes_local_macro(&text, local_macros)
                && !text_has_conditional_attribute(&text))
            .then_some(text);
        }
        if let Some(single) = single_row_matcher(&matcher) {
            // rustc would try a later arm when the row does not fit, but a
            // row ripr cannot split is not evidence of that, so any miss
            // refuses the whole invocation, as for a table.
            let [bindings] = match_rows(&single, invocation)?.try_into().ok()?;
            return expand_single_row(&transcriber, &bindings, local_macros);
        }
        let ArgumentMatcher {
            labels,
            variables,
            trailing_comma,
        } = argument_matcher(&matcher)?;
        // `top_level_arguments` drops a trailing comma, which a matcher
        // without one would not accept: rustc moves to the next arm.
        if !trailing_comma.accepts(invocation_ends_with_comma(invocation)) {
            return None;
        }
        let arguments = arguments?;
        if variables.len() != arguments.len() {
            continue;
        }
        let Some(arguments) = argument_matcher::without_labels(&labels, arguments)? else {
            continue;
        };
        let arguments = arguments.as_slice();
        let mut fits = true;
        for ((_, fragment), argument) in variables.iter().zip(arguments) {
            fits &= argument_fits(fragment, argument)?;
        }
        if !fits {
            continue;
        }
        let tree = ast::TokenTree::cast(transcriber.clone())?;
        // A file-local macro in the transcriber (a discarding catch-all,
        // a helper, the generator itself) changes what the expansion runs,
        // and the expansion is parsed without the file's definitions.
        if !has_test_attribute(&tree) || invokes_local_macro(&tree, local_macros) {
            return None;
        }
        // Arguments are spliced in too, so a local macro named or passed
        // in an argument is refused the same way.
        let text = substitute(&transcriber, |name| {
            let position = variables
                .iter()
                .position(|(variable, _)| variable == name)?;
            Some((variables[position].1.as_str(), arguments.get(position)?))
        })?;
        return (!text_invokes_local_macro(&text, local_macros)
            && !text_has_conditional_attribute(&text))
        .then_some(text);
    }
    None
}

fn invokes_local_macro(tree: &ast::TokenTree, local_macros: &BTreeSet<String>) -> bool {
    let tokens = code_tokens(tree.syntax());
    tokens.windows(2).any(|window| {
        window[1].kind() == SyntaxKind::BANG && local_macros.contains(window[0].text())
    })
}

pub(super) fn text_invokes_local_macro(text: &str, local_macros: &BTreeSet<String>) -> bool {
    let Some(parse) = parse_clean_source_file(text) else {
        return true;
    };
    let tokens = code_tokens(parse.tree().syntax());
    tokens.windows(2).any(|window| {
        window[1].kind() == SyntaxKind::BANG && local_macros.contains(window[0].text())
    })
}

/// Whether the expansion carries a `cfg` or `cfg_attr` attribute other
/// than `cfg(test)`. Whether a `#[cfg(any())] #[test] fn` or a cfg'd
/// generated module exists in a test build is a configuration question
/// this expander does not answer, so such an expansion indexes nothing.
pub(super) fn text_has_conditional_attribute(text: &str) -> bool {
    let Some(parse) = parse_clean_source_file(text) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .any(|attr| {
            let text: String = attr
                .syntax()
                .text()
                .to_string()
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            let inner = text
                .trim_start_matches("#!")
                .trim_start_matches('#')
                .trim_start_matches('[')
                .trim_end_matches(']');
            inner.starts_with("cfg_attr") || (inner.starts_with("cfg") && inner != "cfg(test)")
        })
}

/// How many macros of each name a file defines, and the names a `use`
/// brings into scope.
pub(super) fn local_macro_names(root: &SyntaxNode) -> (BTreeMap<String, usize>, BTreeSet<String>) {
    let mut counts = BTreeMap::<String, usize>::new();
    for node in root.descendants() {
        let name = ast::MacroRules::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::MacroDef::cast(node).and_then(|item| item.name()));
        if let Some(name) = name {
            *counts.entry(name.text().to_string()).or_default() += 1;
        }
    }
    (counts, imported_names(root))
}

/// Names a `use` item in the file brings into scope. A named import of a
/// generator's name makes the invocation ambiguous for rustc (E0659), so
/// the expander does not guess which macro runs.
pub(super) fn imported_names(root: &SyntaxNode) -> BTreeSet<String> {
    root.descendants()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| {
            if let Some(rename) = tree.rename() {
                return rename.name().map(|name| name.text().to_string());
            }
            if tree.use_tree_list().is_some() || tree.star_token().is_some() {
                return None;
            }
            tree.path()
                .and_then(|path| path.segment())
                .map(|segment| segment.syntax().text().to_string())
        })
        .collect()
}

/// Replaces each `$name` in a transcriber's body (its delimiters
/// stripped) with the argument `lookup` binds it to, with that argument's
/// fragment kind.
pub(super) fn substitute<'a>(
    transcriber: &SyntaxNode,
    lookup: impl Fn(&str) -> Option<(&'a str, &'a Argument)>,
) -> Option<String> {
    let mut tokens: Vec<SyntaxToken> = transcriber
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .collect();
    if tokens.len() < 2 {
        return None;
    }
    tokens.remove(0);
    tokens.pop();
    let mut text = String::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind() != SyntaxKind::DOLLAR {
            text.push_str(token.text());
            index += 1;
            continue;
        }
        let name = tokens.get(index + 1)?;
        if name.text() == "crate" {
            text.push_str("crate");
        } else {
            let (fragment, argument) = lookup(name.text())?;
            // A one-token argument needs no grouping; wrapping it would
            // hide a literal from the value readers.
            if matches!(fragment, "expr" | "literal") && argument.single().is_none() {
                text.push('(');
                text.push_str(&argument.text);
                text.push(')');
            } else {
                text.push_str(&argument.text);
            }
        }
        index += 2;
    }
    Some(text)
}

/// The most rows one repetition invocation may expand to.
const MAX_REPETITION_ROWS: usize = 512;

/// The most expansion text one table invocation may produce. Rows are
/// bounded, but rows times a large body is not: every generated test is
/// parsed and kept, so a big table of big bodies is refused whole.
const MAX_EXPANSION_BYTES: usize = 128 * 1024;

/// One element of a repetition matcher's row.
enum RowItem {
    /// `$name:fragment` outside any delimiter.
    Variable { name: String, fragment: String },
    /// A literal `,`, `;`, `:` or `=>` between row elements.
    Separator(RowSeparator),
    /// A delimited group of comma-separated metavariables, as in
    /// `name($value:expr, $want:expr)`.
    Group {
        open: char,
        variables: Vec<(String, String)>,
    },
}

/// A literal token between row elements.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowSeparator {
    Token(SyntaxKind),
    /// `=>`, which a token tree keeps as the two puncts `=` and `>`.
    FatArrow,
}

/// Whether `elements[position..]` starts a `=>` token: an `=` and a `>` with
/// nothing between them, not the tail of a longer punct (`==>`, `+=>`,
/// `<=>`) that rustc lexes differently.
fn fat_arrow_at(elements: &[NodeOrToken<SyntaxNode, SyntaxToken>], position: usize) -> bool {
    let (Some(equals), Some(greater)) = (
        elements
            .get(position)
            .and_then(|element| element.as_token()),
        elements
            .get(position + 1)
            .and_then(|element| element.as_token()),
    ) else {
        return false;
    };
    let adjacent_before = |at: usize| {
        let token = at
            .checked_sub(1)
            .and_then(|before| elements.get(before))
            .and_then(|element| element.as_token())?;
        let start = elements.get(at)?.as_token()?.text_range().start();
        (token.text_range().end() == start).then(|| token.kind())
    };
    // Only the puncts that lex with a following `=` into one token (`==`,
    // `!=`, `<=`, `>=`, `+=`, `..=` and the rest) swallow the arrow's `=`;
    // `?`, `;`, `,` and `:` leave a standalone `=>`.
    let joint_before = match adjacent_before(position) {
        Some(SyntaxKind::DOT) => adjacent_before(position - 1) == Some(SyntaxKind::DOT),
        Some(kind) => matches!(
            kind,
            SyntaxKind::EQ
                | SyntaxKind::BANG
                | SyntaxKind::L_ANGLE
                | SyntaxKind::R_ANGLE
                | SyntaxKind::PLUS
                | SyntaxKind::MINUS
                | SyntaxKind::STAR
                | SyntaxKind::SLASH
                | SyntaxKind::PERCENT
                | SyntaxKind::CARET
                | SyntaxKind::AMP
                | SyntaxKind::PIPE
        ),
        None => false,
    };
    equals.kind() == SyntaxKind::EQ
        && greater.kind() == SyntaxKind::R_ANGLE
        && equals.text_range().end() == greater.text_range().start()
        && !joint_before
}

/// Whether `elements[position]` is a punct with another punct directly after
/// it, so rustc may lex the two as one multi-character token.
fn punct_fused_to_next(elements: &[NodeOrToken<SyntaxNode, SyntaxToken>], position: usize) -> bool {
    let (Some(first), Some(second)) = (
        elements
            .get(position)
            .and_then(|element| element.as_token()),
        elements
            .get(position + 1)
            .and_then(|element| element.as_token()),
    ) else {
        return false;
    };
    first.kind().is_punct()
        && second.kind().is_punct()
        && first.text_range().end() == second.text_range().start()
}

/// Whether the `:` at `position` is directly followed by another `:`.
fn colon_joined_to_next(
    elements: &[NodeOrToken<SyntaxNode, SyntaxToken>],
    position: usize,
) -> bool {
    punct_fused_to_next(elements, position)
        && elements
            .get(position + 1)
            .is_some_and(|next| next.kind() == SyntaxKind::COLON)
}

/// `$( row ) sep? *` or `+` as a whole matcher, the shape of a test table.
struct RepetitionMatcher {
    row: Vec<RowItem>,
    separator: Option<SyntaxKind>,
    /// The `,` or `;` a `$(,)?` or `$(;)?` after the repetition lets the
    /// invocation end in (#20304).
    trailing: Option<SyntaxKind>,
    /// The matcher is one row and not a repetition (#18064): the invocation
    /// is exactly that row, and a last `expr` runs to the invocation's end.
    single_row: bool,
}

/// What each row binds: variable name to (fragment kind, argument).
type RowBindings = BTreeMap<String, (String, Argument)>;

fn repetition_matcher(matcher: &SyntaxNode) -> Option<RepetitionMatcher> {
    let elements = inner_elements(matcher);
    let (elements, trailing) = split_optional_trailing_separator(&elements);
    let [dollar, row, rest @ ..] = elements else {
        return None;
    };
    if dollar.kind() != SyntaxKind::DOLLAR
        || row.kind() != SyntaxKind::TOKEN_TREE
        || !element_text(row).starts_with('(')
    {
        return None;
    }
    let (separator, repeat) = match rest {
        [repeat] => (None, repeat),
        [separator, repeat]
            if matches!(separator.kind(), SyntaxKind::COMMA | SyntaxKind::SEMICOLON) =>
        {
            (Some(separator.kind()), repeat)
        }
        _ => return None,
    };
    if !matches!(repeat.kind(), SyntaxKind::STAR | SyntaxKind::PLUS) {
        return None;
    }
    let items = row_items(row.as_node()?)?;
    Some(RepetitionMatcher {
        row: items,
        separator,
        trailing,
        single_row: false,
    })
}

/// Splits `$(,)?` or `$(;)?` off the end of a matcher's elements (#20304).
/// Any other ending, such as `$(,)*` or `$(, $x:expr)?`, stays in place and
/// the matcher keeps its refusal.
fn split_optional_trailing_separator(
    elements: &[NodeOrToken<SyntaxNode, SyntaxToken>],
) -> (&[NodeOrToken<SyntaxNode, SyntaxToken>], Option<SyntaxKind>) {
    let [rest @ .., dollar, group, question] = elements else {
        return (elements, None);
    };
    if dollar.kind() != SyntaxKind::DOLLAR || question.kind() != SyntaxKind::QUESTION {
        return (elements, None);
    }
    let Some(group) = group
        .as_node()
        .filter(|_| element_text(group).starts_with('('))
    else {
        return (elements, None);
    };
    match inner_elements(group).as_slice() {
        [separator] if matches!(separator.kind(), SyntaxKind::COMMA | SyntaxKind::SEMICOLON) => {
            (rest, Some(separator.kind()))
        }
        _ => (elements, None),
    }
}

/// A whole matcher that is one row of `$name:fragment` variables with one
/// literal `,`, `;`, `:` or `=>` between each pair and at least one that is
/// not a comma, such as heck's `($t:ident : $s1:expr => $s2:expr)` (#18064).
/// A comma-only matcher stays with [`simple_matcher`]; groups, a leading or
/// trailing separator and two separators in a row are refused.
fn single_row_matcher(matcher: &SyntaxNode) -> Option<RepetitionMatcher> {
    let items = row_items(matcher)?;
    let mut expect_variable = true;
    let mut any_other_separator = false;
    for item in &items {
        match (item, expect_variable) {
            (RowItem::Variable { .. }, true) => expect_variable = false,
            (RowItem::Separator(separator), false) => {
                any_other_separator |= *separator != RowSeparator::Token(SyntaxKind::COMMA);
                expect_variable = true;
            }
            _ => return None,
        }
    }
    (!expect_variable && any_other_separator).then_some(RepetitionMatcher {
        row: items,
        separator: None,
        trailing: None,
        single_row: true,
    })
}

fn row_items(row: &SyntaxNode) -> Option<Vec<RowItem>> {
    let elements = inner_elements(row);
    let mut items = Vec::new();
    let mut names = BTreeSet::new();
    let mut index = 0;
    while index < elements.len() {
        let element = elements.get(index)?;
        match element.kind() {
            SyntaxKind::DOLLAR => {
                let name = elements.get(index + 1)?;
                let colon = elements.get(index + 2)?;
                let fragment = elements.get(index + 3)?;
                if !is_identifier(name.kind())
                    || colon.kind() != SyntaxKind::COLON
                    || !is_identifier(fragment.kind())
                    || !names.insert(element_text(name))
                {
                    return None;
                }
                items.push(RowItem::Variable {
                    name: element_text(name),
                    fragment: element_text(fragment),
                });
                index += 4;
            }
            SyntaxKind::TOKEN_TREE => {
                let variables = simple_matcher(element.as_node()?)?;
                if variables.is_empty()
                    || !variables.iter().all(|(name, _)| names.insert(name.clone()))
                {
                    return None;
                }
                items.push(RowItem::Group {
                    open: element_text(element).chars().next()?,
                    variables,
                });
                index += 1;
            }
            kind @ (SyntaxKind::COMMA | SyntaxKind::SEMICOLON | SyntaxKind::COLON) => {
                // A matcher `::` is one token that `: :` does not match.
                if kind == SyntaxKind::COLON && colon_joined_to_next(&elements, index) {
                    return None;
                }
                items.push(RowItem::Separator(RowSeparator::Token(kind)));
                index += 1;
            }
            SyntaxKind::EQ if fat_arrow_at(&elements, index) => {
                items.push(RowItem::Separator(RowSeparator::FatArrow));
                index += 2;
            }
            _ => return None,
        }
    }
    (!items.is_empty()).then_some(items)
}

/// Splits the invocation into the rows the matcher describes. `None` when
/// any element is left over or any fragment is uncertain: a table that
/// rustc might read differently registers nothing.
fn match_rows(
    matcher: &RepetitionMatcher,
    invocation: &ast::TokenTree,
) -> Option<Vec<RowBindings>> {
    let elements = inner_elements(invocation.syntax());
    // The one optional trailing separator belongs to no row, so it is taken
    // off before the rows are split.
    if let Some(trailing) = matcher.trailing
        && elements.last().map(|element| element.kind()) == Some(trailing)
        && let Some((_, rows)) = elements.split_last()
    {
        let read = rows_of(matcher, rows);
        // A row that ends in that token or in `$end:tt` may take it itself.
        let may_end_a_row = match matcher.row.last() {
            Some(RowItem::Separator(RowSeparator::Token(kind))) => *kind == trailing,
            Some(RowItem::Variable { fragment, .. }) => fragment == "tt",
            _ => false,
        };
        return if may_end_a_row {
            match (read, rows_of(matcher, &elements)) {
                (Some(rows), None) | (None, Some(rows)) => Some(rows),
                _ => None,
            }
        } else {
            read
        };
    }
    rows_of(matcher, &elements)
}

/// The rows of a table whose optional trailing separator is taken off.
fn rows_of(
    matcher: &RepetitionMatcher,
    elements: &[NodeOrToken<SyntaxNode, SyntaxToken>],
) -> Option<Vec<RowBindings>> {
    let mut rows = Vec::new();
    let mut position = 0;
    while position < elements.len() {
        // A one-row matcher leaves nothing for a second row to take.
        if matcher.single_row && !rows.is_empty() {
            return None;
        }
        if !rows.is_empty()
            && let Some(separator) = matcher.separator
        {
            if elements.get(position)?.kind() != separator {
                return None;
            }
            position += 1;
            // `$(..),*` takes no trailing separator.
            if position >= elements.len() {
                return None;
            }
        }
        if rows.len() == MAX_REPETITION_ROWS {
            return None;
        }
        let mut bindings = RowBindings::new();
        for (index, item) in matcher.row.iter().enumerate() {
            match item {
                RowItem::Separator(RowSeparator::Token(kind)) => {
                    if elements.get(position)?.kind() != *kind {
                        return None;
                    }
                    // A `:` joined to the next `:` is rustc's one `::`
                    // token, which is not this separator.
                    if *kind == SyntaxKind::COLON && colon_joined_to_next(elements, position) {
                        return None;
                    }
                    position += 1;
                }
                RowItem::Separator(RowSeparator::FatArrow) => {
                    if !fat_arrow_at(elements, position) {
                        return None;
                    }
                    position += 2;
                }
                RowItem::Variable { name, fragment } => {
                    let width = match fragment.as_str() {
                        "ident" | "block" => 1,
                        // A token tree keeps `::`, `->` and `..=` as single
                        // puncts, but rustc binds each as one `tt`; a punct
                        // fused to the next cannot be bound as one element.
                        "tt" => {
                            if punct_fused_to_next(elements, position) {
                                return None;
                            }
                            1
                        }
                        "literal" => {
                            if elements.get(position)?.kind() == SyntaxKind::MINUS {
                                2
                            } else {
                                1
                            }
                        }
                        // An expression ends where rustc's follow set
                        // does; only an explicit row separator after it
                        // makes that visible.
                        "expr" => {
                            let end = match matcher.row.get(index + 1) {
                                Some(RowItem::Separator(end)) => Some(*end),
                                // The last `expr` of a one-row matcher takes
                                // the rest of the invocation.
                                None if matcher.single_row => None,
                                None => Some(RowSeparator::Token(matcher.separator?)),
                                Some(_) => return None,
                            };
                            match end {
                                // rustc rejects a macro whose `expr` is
                                // followed by anything but `=>`, `,` or `;`.
                                Some(RowSeparator::Token(SyntaxKind::COLON)) => return None,
                                // rustc ends the invocation's last `expr` at
                                // a top-level `;` or `,` and then has nothing
                                // to match them, so either refuses the row.
                                None => {
                                    if elements[position..].iter().any(|element| {
                                        matches!(
                                            element.kind(),
                                            SyntaxKind::SEMICOLON | SyntaxKind::COMMA
                                        )
                                    }) {
                                        return None;
                                    }
                                    elements.len() - position
                                }
                                Some(end) => (position..elements.len())
                                    .find(|&at| match end {
                                        RowSeparator::Token(kind) => elements[at].kind() == kind,
                                        RowSeparator::FatArrow => fat_arrow_at(elements, at),
                                    })
                                    .map_or(elements.len() - position, |at| at - position),
                            }
                        }
                        _ => return None,
                    };
                    let argument = argument(elements.get(position..position + width)?)?;
                    if !argument_fits(fragment, &argument)? {
                        return None;
                    }
                    bindings.insert(name.clone(), (fragment.clone(), argument));
                    position += width;
                }
                RowItem::Group { open, variables } => {
                    let element = elements.get(position)?;
                    if element.kind() != SyntaxKind::TOKEN_TREE
                        || !element_text(element).starts_with(*open)
                    {
                        return None;
                    }
                    let tree = ast::TokenTree::cast(element.as_node()?.clone())?;
                    // A group matcher has no trailing comma, so `(10,)` is
                    // not `($v:expr)`; rustc would try a later arm.
                    if invocation_ends_with_comma(&tree) {
                        return None;
                    }
                    let arguments = top_level_arguments(&tree)?;
                    if arguments.len() != variables.len() {
                        return None;
                    }
                    for ((name, fragment), argument) in variables.iter().zip(arguments) {
                        if !argument_fits(fragment, &argument)? {
                            return None;
                        }
                        bindings.insert(name.clone(), (fragment.clone(), argument));
                    }
                    position += 1;
                }
            }
        }
        rows.push(bindings);
    }
    (!rows.is_empty()).then_some(rows)
}

/// Words that can bring another callable named like the changed owner into
/// scope: a module, an import, a binding, a pattern, an item or a second
/// function. A `|` (closure parameters, which bind a name) is refused too.
const SCOPE_WORDS: &[&str] = &[
    "mod",
    "use",
    "let",
    "static",
    "const",
    "type",
    "struct",
    "enum",
    "trait",
    "impl",
    "extern",
    "macro_rules",
    "for",
    "match",
];

/// Standard assertion macros, the only macro calls an arrow row may make. Any
/// other `name!` could be defined in another module or file and expand to a
/// `fn` or `let` that never appears in the row text. Macro name resolution is
/// not modeled, so a crate that redefines one of these names is out of scope.
const NON_BINDING_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether the text invokes a macro that is not a standard assertion macro.
/// Comments between the name and the `!` are skipped, as rustc does.
fn text_invokes_unknown_macro(text: &str) -> bool {
    let bytes = text.as_bytes();
    let is_ident = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    let mut index = 0;
    while index < bytes.len() {
        if !is_ident(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_ident(bytes[index]) {
            index += 1;
        }
        let mut after = index;
        loop {
            match bytes.get(after) {
                Some(byte) if byte.is_ascii_whitespace() => after += 1,
                Some(b'/') if bytes.get(after + 1) == Some(&b'*') => {
                    match text[after + 2..].find("*/") {
                        Some(end) => after += end + 4,
                        None => return true,
                    }
                }
                Some(b'/') if bytes.get(after + 1) == Some(&b'/') => {
                    match text[after..].find('\n') {
                        Some(end) => after += end + 1,
                        None => return true,
                    }
                }
                _ => break,
            }
        }
        let bang = bytes.get(after) == Some(&b'!') && bytes.get(after + 1) != Some(&b'=');
        if bang && !NON_BINDING_MACROS.contains(&&text[start..index]) {
            return true;
        }
    }
    false
}

/// Whether one substituted arrow row is exactly one `#[test] fn name() { .. }`
/// whose statements are all standard assertion macro calls. This is parsed, not
/// scanned: an item-position macro invocation beside the test, a macro name the
/// lexical scan could misread (nested comments, non-ASCII identifiers), or any
/// other statement can inject or rebind the callee the assertions name.
fn is_assertion_only_test(row: &str) -> bool {
    let Some(parse) = parse_clean_source_file(row) else {
        return false;
    };
    let items: Vec<ast::Item> = parse.tree().items().collect();
    let [ast::Item::Fn(function)] = items.as_slice() else {
        return false;
    };
    let attributes: Vec<String> = function
        .attrs()
        .map(|attribute| attribute.syntax().text().to_string())
        .collect();
    if attributes != ["#[test]"]
        || function.generic_param_list().is_some()
        || function.where_clause().is_some()
        || function.ret_type().is_some()
        || function
            .param_list()
            .is_none_or(|params| params.params().next().is_some() || params.self_param().is_some())
    {
        return false;
    }
    let Some(statements) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    let is_assertion = |expr: Option<ast::Expr>| match expr {
        Some(ast::Expr::MacroExpr(call)) => call
            .macro_call()
            .and_then(|call| call.path())
            .is_some_and(|path| {
                NON_BINDING_MACROS.contains(&path.syntax().text().to_string().as_str())
            }),
        _ => false,
    };
    // A macro call nested in an assertion's arguments stays an opaque token
    // tree, so it is found by token: an identifier, `!`, then a delimiter.
    let tokens: Vec<SyntaxToken> = statements
        .syntax()
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .collect();
    let nested_macro = tokens.windows(3).any(|window| {
        window[0].kind() == SyntaxKind::IDENT
            && window[1].kind() == SyntaxKind::BANG
            && matches!(
                window[2].kind(),
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
            )
    });
    if nested_macro {
        // Only the statement-level assertion macros themselves are allowed;
        // they are counted below by their statement.
        let statement_macros =
            statements.statements().count() + usize::from(statements.tail_expr().is_some());
        let macro_calls = tokens
            .windows(3)
            .filter(|window| {
                window[0].kind() == SyntaxKind::IDENT
                    && window[1].kind() == SyntaxKind::BANG
                    && matches!(
                        window[2].kind(),
                        SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
                    )
            })
            .count();
        if macro_calls != statement_macros {
            return false;
        }
    }
    statements.statements().all(|statement| match statement {
        ast::Stmt::ExprStmt(statement) => is_assertion(statement.expr()),
        _ => false,
    }) && statements
        .tail_expr()
        .is_none_or(|tail| is_assertion(Some(tail)))
}

/// Whether the text declares a scope word or more than one `fn`.
fn text_defines_nested_scope(text: &str) -> bool {
    if text.contains('|') {
        return true;
    }
    if text_invokes_unknown_macro(text) {
        return true;
    }
    let mut functions = 0;
    for word in text.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_')) {
        if SCOPE_WORDS.contains(&word) {
            return true;
        }
        if word == "fn" {
            functions += 1;
        }
    }
    functions > 1
}

/// Whether a transcriber body declares a scope word or more than one `fn`.
fn defines_nested_scope(body: &ast::TokenTree) -> bool {
    text_defines_nested_scope(&text_without_string_contents(body.syntax()))
}

/// Whether one substituted arrow row (of a table or of a one-row matcher)
/// declares a scope word or more than one `fn`. A row that does not parse is
/// refused.
fn row_defines_nested_scope(row: &str) -> bool {
    parse_clean_source_file(row).is_none_or(|parse| {
        text_defines_nested_scope(&text_without_string_contents(parse.tree().syntax()))
    })
}

/// The node's text with every string literal token replaced by `""`. The
/// scope scan reads words and punctuation, and a string literal's content
/// (`"ABCD!"`, `"let it be"`, `"a|b"`) is data that can name no macro and
/// bind no name (#18979). Character literals and comments are kept as
/// written.
fn text_without_string_contents(node: &SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .map(|token| match token.kind() {
            SyntaxKind::STRING | SyntaxKind::BYTE_STRING | SyntaxKind::C_STRING => {
                "\"\"".to_string()
            }
            _ => token.text().to_string(),
        })
        .collect()
}

/// The transcriber of a [`single_row_matcher`] arm, substituted once. It
/// keeps the arrow-row table's refusals: the expansion must be exactly one
/// assertion-only `#[test] fn` that declares no scope (#9967).
fn expand_single_row(
    transcriber: &SyntaxNode,
    bindings: &RowBindings,
    local_macros: &BTreeSet<String>,
) -> Option<String> {
    let tree = ast::TokenTree::cast(transcriber.clone())?;
    if !has_test_attribute(&tree)
        || invokes_local_macro(&tree, local_macros)
        || defines_nested_scope(&tree)
    {
        return None;
    }
    let text = substitute(transcriber, |name| {
        bindings
            .get(name)
            .map(|(fragment, argument)| (fragment.as_str(), argument))
    })?;
    (!row_defines_nested_scope(&text)
        && is_assertion_only_test(&text)
        && !text_invokes_local_macro(&text, local_macros)
        && !text_has_conditional_attribute(&text))
    .then_some(text)
}

/// A transcriber that is exactly one separator-free repetition
/// `$( body )*` over the matcher's variables, emitted once per row.
fn expand_rows(
    transcriber: &SyntaxNode,
    rows: &[RowBindings],
    local_macros: &BTreeSet<String>,
    arrow_rows: bool,
) -> Option<String> {
    let elements = inner_elements(transcriber);
    let [dollar, body, repeat] = elements.as_slice() else {
        return None;
    };
    if dollar.kind() != SyntaxKind::DOLLAR
        || body.kind() != SyntaxKind::TOKEN_TREE
        || !element_text(body).starts_with('(')
        || !matches!(repeat.kind(), SyntaxKind::STAR | SyntaxKind::PLUS)
    {
        return None;
    }
    let body = ast::TokenTree::cast(body.as_node()?.clone())?;
    if !has_test_attribute(&body) || invokes_local_macro(&body, local_macros) {
        return None;
    }
    // The registered test keeps no generated lexical scope, so a module or a
    // second `fn` in the body could define the callee the test names. Arrow
    // rows are refused whole until that scope is carried (#9967).
    if arrow_rows && defines_nested_scope(&body) {
        return None;
    }
    let mut text = String::new();
    for row in rows {
        let expanded = substitute(body.syntax(), |name| {
            row.get(name)
                .map(|(fragment, argument)| (fragment.as_str(), argument))
        })?;
        // A `tt` row element can supply the `fn`, `mod` or `use` the authored
        // body lacks, so the scope refusal also reads each substituted row.
        if arrow_rows && (row_defines_nested_scope(&expanded) || !is_assertion_only_test(&expanded))
        {
            return None;
        }
        text.push_str(&expanded);
        text.push('\n');
        if text.len() > MAX_EXPANSION_BYTES {
            return None;
        }
    }
    (!text_invokes_local_macro(&text, local_macros) && !text_has_conditional_attribute(&text))
        .then_some(text)
}

mod argument_matcher;

#[cfg(test)]
mod tests;
