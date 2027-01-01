//! `#[test]` functions written inside a verbatim pass-through item macro
//! (#8999 item 5, RIPR-SPEC-0117).
//!
//! A test file can wrap hand-written tests in a same-file macro that only
//! re-emits its input:
//!
//! ```text
//! macro_rules! suite {
//!     ($($t:tt)*) => { $($t)* };
//! }
//! suite! {
//!     #[test]
//!     fn adults() { assert!(is_adult(18)); }
//! }
//! ```
//!
//! The parser sees an opaque token tree, so the wrapped tests were never
//! indexed. An arbitrary item-position macro may drop, rename, gate or
//! wrap its input, so this pass checks the macro is the identity before it
//! reads the invocation's own tokens as source, and refuses everything
//! else:
//!
//! - the macro is defined once in the file, directly in the file or an
//!   inline module, before the invocation and in an enclosing scope, with
//!   no `use` importing its name and no `cfg` on the definition;
//! - the definition has exactly one arm, whose matcher is
//!   `$($name:tt)*` or `$($name:item)*` and whose transcriber is exactly
//!   `$($name)*`;
//! - the invocation is at item position, has no attribute, and carries no
//!   `$` metavariable, raw identifier, `include!`, file-local macro call,
//!   `cfg`/`cfg_attr` (other than `cfg(test)`) or macro definition;
//! - the tokens parse cleanly as complete `fn` items, at least one with a
//!   literal `#[test]`.
//!
//! Any file-level binding of a mentioned identifier other than the file-root
//! item, and any other item-position macro call, could shadow a callee the
//! isolated expansion cannot see, so the proof is refused.
//!
//! The expansion is the invocation's own text, so the ordinary file-fact
//! producer extracts the calls and assertions of the literal bodies.

use ra_ap_syntax::ast::{HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, TextSize, ast};
use std::collections::{BTreeMap, BTreeSet};

use super::local_test_macros::{
    ExpandedLocalTestMacro, code_tokens, imported_names, in_definition_scope, inner_elements,
    is_item_position, local_macro_names, local_test_macro_definitions,
    text_has_conditional_attribute, text_invokes_local_macro,
};
use super::nesting::parse_clean_source_file;
use super::owner_pin::supported_item_context;
use super::ra::LineIndex;

pub(super) fn passthrough_item_expansions(
    root: &SyntaxNode,
    lines: &LineIndex,
    local_macros: &BTreeSet<String>,
) -> Vec<ExpandedLocalTestMacro> {
    identity_invocations(root, local_macros)
        .into_iter()
        .map(|(call, macro_name, text)| {
            let range = call.syntax().text_range();
            ExpandedLocalTestMacro {
                macro_name,
                start_line: lines.line(range.start()),
                end_line: lines.line_for_range_end(range.end()),
                text,
            }
        })
        .collect()
}

/// Start offsets of the invocations this pass accepts as the identity over
/// literal `fn` items. Such a call cannot define, import or rebind a macro
/// name, so the workspace macro-binding scan need not treat its mention of
/// `assert_eq` as a possible definition; the expansion is scanned as
/// ordinary source instead.
pub(super) fn passthrough_invocation_starts(root: &SyntaxNode) -> BTreeSet<TextSize> {
    // The same macro-name set expansion uses: one admission result.
    let (_, local_macros) = local_test_macro_definitions(root);
    identity_invocations(root, &local_macros)
        .into_iter()
        .filter(|(call, _, _)| {
            // A function-local `use`/`extern crate` can alias or rebind a
            // macro name (`use crate::weak::weak as assert_eq;`), and a
            // macro-scope attribute can change what resolves. The expansion
            // is still indexed, but the call keeps counting as a possible
            // binding site so the mention stays ambiguous.
            !call.syntax().descendants_with_tokens().any(|element| {
                element.as_token().is_some_and(|token| {
                    matches!(
                        token.text(),
                        "use" | "extern" | "macro_use" | "no_implicit_prelude"
                    )
                })
            })
        })
        .map(|(call, _, _)| call.syntax().text_range().start())
        .collect()
}

fn identity_invocations(
    root: &SyntaxNode,
    local_macros: &BTreeSet<String>,
) -> Vec<(ast::MacroCall, String, String)> {
    let (counts, _) = local_macro_names(root);
    let definitions = passthrough_definitions(root, &counts);
    if definitions.is_empty() {
        return Vec::new();
    }
    let imported = imported_names(root);
    // Any other item-position macro call may expand to an unseen binding. A
    // call is exempt only when its name has an identity definition in textual
    // scope before it and no import mentions the name: a same-spelled call
    // elsewhere may resolve to a different macro.
    let all_names: BTreeSet<String> = definitions.keys().cloned().collect();
    let foreign_macro = root
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|other| is_item_position(other.syntax()))
        .any(|other| {
            let Some(path) = other.path().map(|path| path.syntax().text().to_string()) else {
                return true;
            };
            match definitions.get(&path) {
                Some(definition) => {
                    imported.contains(&path)
                        || other.attrs().next().is_some()
                        || !supported_item_context(other.syntax())
                        || !in_definition_scope(&other, definition)
                        || other.syntax().text_range().start()
                            < definition.syntax().text_range().end()
                        || shadowed_between(root, definition, &other, &all_names)
                }
                None => true,
            }
        });
    let identity_names: BTreeSet<String> = definitions.keys().cloned().collect();
    let mut accepted = Vec::new();
    for call in root.descendants().filter_map(ast::MacroCall::cast) {
        if !is_item_position(call.syntax()) {
            continue;
        }
        let Some(name) = call.path().map(|path| path.syntax().text().to_string()) else {
            continue;
        };
        let Some(definition) = definitions.get(&name) else {
            continue;
        };
        if !in_definition_scope(&call, definition)
            || imported.contains(&name)
            || call.attrs().next().is_some()
            || !supported_item_context(call.syntax())
            || shadowed_between(root, definition, &call, &BTreeSet::from([name.clone()]))
        {
            continue;
        }
        let Some(text) = call
            .token_tree()
            .and_then(|tree| literal_test_items(tree.syntax(), local_macros))
        else {
            continue;
        };
        if shadowed_by_local_fn(&call, &identity_names, &text, foreign_macro) {
            continue;
        }
        accepted.push((call, name, text));
    }
    accepted
}

/// Attributes that cannot replace the item they annotate: the exact built-in
/// test attributes, `allow` lints, and attributes the shared authority proves
/// source-preserving.
fn inert_item_attribute(attr: &ast::Attr) -> bool {
    let text = attr.syntax().text().to_string();
    if crate::analysis::facts::cfg_predicates::attribute_preserves_source_items(&text) {
        return true;
    }
    attr.excl_token().is_none()
        && attr
            .path()
            .map(|path| path.syntax().text().to_string())
            .is_some_and(|name| {
                matches!(name.as_str(), "test" | "ignore" | "should_panic" | "allow")
            })
}

fn is_test_fn(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        attr.syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>()
            == "#[test]"
    })
}

/// Non-test `fn` names other than the one file-root item per name (the
/// probed owner's usual home, reached from a test module through
/// `use super::*`). Shared by pass-through binding collection and the
/// generator-path #9967 check. With `members` (the generator path), `impl`
/// and `trait` members go there instead of `names`: a bare-name call never
/// resolves to one, but a path call (`Probe::gate(..)`) may (#18064).
fn collect_fn_bindings(
    node: &SyntaxNode,
    at_file_root: bool,
    mut members: Option<&mut BTreeSet<String>>,
    names: &mut BTreeSet<String>,
) {
    for descendant in node.descendants() {
        // Bindings inside a function body are scoped to it; the expansion's
        // own summary already sees those.
        if descendant
            .ancestors()
            .skip(1)
            .any(|ancestor| ast::Fn::can_cast(ancestor.kind()))
        {
            continue;
        }
        let Some(function) = ast::Fn::cast(descendant.clone()) else {
            continue;
        };
        let direct_root = at_file_root
            && descendant
                .parent()
                .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()));
        if direct_root || is_test_fn(&function) {
            continue;
        }
        let Some(name) = function.name() else {
            continue;
        };
        let member = descendant
            .parent()
            .is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()));
        match members.as_deref_mut() {
            Some(members) if member => members.insert(plain(name.text())),
            _ => names.insert(plain(name.text())),
        };
    }
}

/// Names a file-level item or import binds, other than the one non-test `fn`
/// per name that sits directly at the file root (the probed owner's usual
/// home, reached from a test module through `use super::*`). A glob import
/// other than `super::*` contributes the sentinel `*`.
fn collect_bindings(node: &SyntaxNode, at_file_root: bool, names: &mut BTreeSet<String>) {
    collect_fn_bindings(node, at_file_root, None, names);
    for descendant in node.descendants() {
        if descendant
            .ancestors()
            .skip(1)
            .any(|ancestor| ast::Fn::can_cast(ancestor.kind()))
        {
            continue;
        }
        if ast::Fn::can_cast(descendant.kind()) {
            continue;
        } else if let Some(name) = declared_name(&descendant) {
            names.insert(name);
        } else if let Some(tree) = ast::UseTree::cast(descendant.clone()) {
            use_tree_names(&tree, names);
        }
    }
}

/// The identifier without a raw-identifier prefix: `r#gate` is `gate`.
fn plain(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_string()
}

fn declared_name(node: &SyntaxNode) -> Option<String> {
    let name = if let Some(item) = ast::Const::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Static::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Struct::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Enum::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Union::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::TypeAlias::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Trait::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Module::cast(node.clone()) {
        item.name()
    } else {
        None
    };
    name.map(|name| plain(name.text()))
}

fn use_tree_names(tree: &ast::UseTree, names: &mut BTreeSet<String>) {
    if tree.star_token().is_some() {
        let super_only = tree
            .path()
            .is_some_and(|path| path.syntax().text() == "super");
        if !super_only {
            names.insert("*".to_string());
        }
    } else if tree.use_tree_list().is_none() {
        if let Some(rename) = tree.rename() {
            match rename.name() {
                Some(name) => {
                    names.insert(plain(name.text()));
                }
                None => {
                    names.insert("*".to_string());
                }
            }
        } else if let Some(segment) = tree.path().and_then(|path| path.segment()) {
            names.insert(plain(&segment.syntax().text().to_string()));
        }
    }
}

/// Identity-macro names the pass-through proof admits in `root`.
fn passthrough_identity_names(root: &SyntaxNode) -> BTreeSet<String> {
    let (counts, _) = local_macro_names(root);
    passthrough_definitions(root, &counts).into_keys().collect()
}

/// Bindings declared by already-emitted source (an identity invocation's
/// tokens, or a generator expansion). `true` refuses the proof.
fn collect_emitted_source_bindings(
    source: &str,
    bound: &mut BTreeSet<String>,
    idents: &mut Vec<String>,
    test_names: &mut Vec<String>,
) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    let inner = parse.syntax_node();
    if inner
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|nested| is_item_position(nested.syntax()))
    {
        return true;
    }
    // An attribute outside the inert allowlist may rewrite the emitted item
    // into a different binding than the one it appears to declare.
    if inner
        .descendants()
        .filter_map(ast::Attr::cast)
        .filter(|attr| {
            !attr
                .syntax()
                .ancestors()
                .skip(2)
                .any(|ancestor| ast::Fn::can_cast(ancestor.kind()))
        })
        .any(|attr| !inert_item_attribute(&attr))
    {
        return true;
    }
    // Test-named siblings are exempt from binding collection only while
    // no emitted token mentions their name beyond the declaration: a
    // `#[test] fn gate` beside a call to `gate` is a rebinding.
    for token in inner
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT)
    {
        idents.push(plain(token.text()));
    }
    test_names.extend(
        inner
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(is_test_fn)
            .filter_map(|function| function.name())
            .map(|name| plain(name.text())),
    );
    collect_bindings(&inner, false, bound);
    false
}

/// Non-test `fn` names declared by already-substituted generator or identity
/// tokens. `true` refuses when the tokens do not parse cleanly.
fn collect_emitted_fn_bindings(
    source: &str,
    members: &mut BTreeSet<String>,
    bound: &mut BTreeSet<String>,
) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    collect_fn_bindings(&parse.syntax_node(), false, Some(members), bound);
    false
}

/// Whether the generator expansion `text` mentions a name a local `fn`
/// binds: a free `fn` (`bound`) by any spelling but a member name, or an
/// `impl`/`trait` member (`members`) as a path segment (`Probe::gate(..)`).
/// A name right after a single `.` (`$s1.shout()`, a method call or a field)
/// never reaches a free `fn`, so it is not a mention of one (#18064). The
/// check reads tokens, because an assertion's arguments stay an unparsed
/// token tree; `..` is two puncts there, so a range bound (`0..shout(x)`) is
/// still a mention. The pass-through path passes `skip_member_names` false
/// and keeps reading every spelling as a mention.
fn expansion_mentions_bound_name(
    text: &str,
    bound: &BTreeSet<String>,
    members: &BTreeSet<String>,
    skip_member_names: bool,
) -> bool {
    parse_clean_source_file(text).is_some_and(|parse| {
        let tokens: Vec<_> = parse
            .syntax_node()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        tokens.iter().enumerate().any(|(at, token)| {
            if token.kind() != SyntaxKind::IDENT {
                return false;
            }
            let kind = |back: usize| {
                at.checked_sub(back)
                    .and_then(|index| tokens.get(index))
                    .map(|token| token.kind())
            };
            let name = plain(token.text());
            let member_name = skip_member_names
                && kind(1) == Some(SyntaxKind::DOT)
                && kind(2) != Some(SyntaxKind::DOT);
            let path_segment = matches!(kind(1), Some(SyntaxKind::COLON | SyntaxKind::COLON2));
            (bound.contains(&name) && !member_name) || (members.contains(&name) && path_segment)
        })
    })
}

/// Whether anything in the file could bind an identifier the wrapped tests
/// mention to something other than the glob-imported file-root item: any
/// non-root `fn`, `const`, `static`, type, module or import of that name
/// (here or inside a pass-through invocation's own tokens), a glob other than
/// `super::*`, or any unexpanded item-position macro call, whose expansion is
/// unseen. The expansion is summarised alone, so this file-level refusal is
/// the only shadow authority for pass-through tests.
pub(super) fn shadowed_by_local_fn(
    call: &ast::MacroCall,
    identity_names: &BTreeSet<String>,
    text: &str,
    foreign_macro: bool,
) -> bool {
    if foreign_macro {
        return true;
    }
    let Some(root) = call.syntax().ancestors().last() else {
        return true;
    };
    let mut bound = BTreeSet::new();
    let mut idents: Vec<String> = Vec::new();
    let mut test_names: Vec<String> = Vec::new();
    collect_bindings(&root, true, &mut bound);
    // Every identity invocation in the file, whatever its macro name, is
    // inspected: its tokens are items in this file. A nested item-position
    // macro call inside them has an unseen expansion, so refuse.
    let Some(emitted) = identity_invocation_tokens(&root, identity_names) else {
        return true;
    };
    for tokens in &emitted {
        if collect_emitted_source_bindings(tokens, &mut bound, &mut idents, &mut test_names) {
            return true;
        }
    }
    if test_names.iter().any(|name| {
        idents.iter().filter(|ident| *ident == name).count()
            > test_names.iter().filter(|other| *other == name).count()
    }) {
        return true;
    }
    // A hand-written `#[test] fn` (outside any macro tree) is likewise a
    // binding of its name in the module: refuse when an emitted token mentions it.
    if root
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(is_test_fn)
        .filter_map(|function| function.name())
        .any(|name| idents.contains(&plain(name.text())))
    {
        return true;
    }
    if bound.contains("*") {
        return true;
    }
    // A local item spelled like the macro may be a rebinding of its name.
    if let Some(macro_name) = call.path().map(|path| path.syntax().text().to_string())
        && (bound.contains(&macro_name)
            || root
                .descendants()
                .filter_map(ast::Fn::cast)
                .any(|function| function.name().is_some_and(|n| n.text() == macro_name)))
    {
        return true;
    }
    // The pass-through path keeps its every-spelling reading (#18064 narrows
    // only the generator path).
    expansion_mentions_bound_name(text, &bound, &BTreeSet::new(), false)
}

/// The tokens each item-position invocation of an identity macro hands back as
/// items of this file. `None` when one has no readable token tree.
fn identity_invocation_tokens(
    root: &SyntaxNode,
    identity_names: &BTreeSet<String>,
) -> Option<Vec<String>> {
    root.descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|other| {
            other
                .path()
                .is_some_and(|path| identity_names.contains(&path.syntax().text().to_string()))
                && is_item_position(other.syntax())
        })
        .map(|other| {
            let full = other.token_tree()?.syntax().text().to_string();
            full.get(1..full.len().saturating_sub(1))
                .map(str::to_string)
        })
        .collect()
}

/// The names a file's non-test `fn`s bind (#9967): those written in it, those
/// an identity invocation hands back, and those its generator expansions
/// declare. Only a `fn` refuses a generated test. Imports, globs, a rebound
/// `#[test]` attribute and other item-position macros stay pass-through
/// authority. Read once per file, because every invocation asks the same
/// question of the same names.
pub(super) struct LocalFnBindings {
    free: BTreeSet<String>,
    members: BTreeSet<String>,
}

impl LocalFnBindings {
    /// `None` when tokens one of the macros emits cannot be read; every
    /// generated test of the file is then refused.
    pub(super) fn read<'a>(
        root: &SyntaxNode,
        mut expansions: impl Iterator<Item = &'a str>,
    ) -> Option<Self> {
        let mut free = BTreeSet::new();
        let mut members = BTreeSet::new();
        collect_fn_bindings(root, true, Some(&mut members), &mut free);
        let emitted = identity_invocation_tokens(root, &passthrough_identity_names(root))?;
        let mut refused =
            |source: &str| collect_emitted_fn_bindings(source, &mut members, &mut free);
        if emitted.iter().any(|source| refused(source)) || expansions.any(refused) {
            return None;
        }
        Some(Self { free, members })
    }

    /// Whether the generated `text` mentions one of the names.
    pub(super) fn shadow(&self, text: &str) -> bool {
        expansion_mentions_bound_name(text, &self.free, &self.members, true)
    }
}

/// Whether another item-position macro call sits between the definition and
/// this call. Its expansion is unseen and could define a macro of the same
/// name, so the identity proof does not extend past it. Calls of the same
/// identity macro do not count.
fn shadowed_between(
    root: &SyntaxNode,
    definition: &ast::MacroRules,
    call: &ast::MacroCall,
    exempt: &BTreeSet<String>,
) -> bool {
    let from = definition.syntax().text_range().end();
    let to = call.syntax().text_range().start();
    // An out-of-line `mod x;` (a `#[macro_use]` one in particular) pulls in
    // an unseen file that could redefine the name.
    let out_of_line_mod = root
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| {
            let start = module.syntax().text_range().start();
            module.item_list().is_none() && start >= from && start < to
        });
    out_of_line_mod
        || root
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter(|other| is_item_position(other.syntax()))
            .filter(|other| {
                let start = other.syntax().text_range().start();
                start >= from && start < to
            })
            .any(|other| {
                other
                    .path()
                    .map(|path| path.syntax().text().to_string())
                    .is_none_or(|path| !exempt.contains(&path))
            })
}

/// Unique same-file definitions that re-emit their input unchanged.
fn passthrough_definitions(
    root: &SyntaxNode,
    counts: &BTreeMap<String, usize>,
) -> BTreeMap<String, ast::MacroRules> {
    let mut definitions = BTreeMap::new();
    for rule in root.descendants().filter_map(ast::MacroRules::cast) {
        let Some(name) = rule.name().map(|name| name.text().to_string()) else {
            continue;
        };
        if name.starts_with("r#")
            || counts.get(&name) != Some(&1)
            || !is_item_position(rule.syntax())
            || !supported_item_context(rule.syntax())
            || !rule
                .token_tree()
                .is_some_and(|tree| is_identity_arm(tree.syntax()))
        {
            continue;
        }
        definitions.insert(name, rule);
    }
    definitions
}

/// Whether the macro body is exactly one `($($x:tt)*) => { $($x)* }` arm
/// (the fragment may also be `item`), with an optional trailing `;`.
fn is_identity_arm(body: &SyntaxNode) -> bool {
    let elements = inner_elements(body);
    let (matcher, eq, gt, transcriber) = match elements.as_slice() {
        [matcher, eq, gt, transcriber] => (matcher, eq, gt, transcriber),
        [matcher, eq, gt, transcriber, separator] if separator.kind() == SyntaxKind::SEMICOLON => {
            (matcher, eq, gt, transcriber)
        }
        _ => return false,
    };
    if eq.kind() != SyntaxKind::EQ || gt.kind() != SyntaxKind::R_ANGLE {
        return false;
    }
    let (Some(matcher), Some(transcriber)) = (matcher.as_node(), transcriber.as_node()) else {
        return false;
    };
    let Some(matcher) = delimited_text(matcher) else {
        return false;
    };
    let Some(transcriber) = delimited_text(transcriber) else {
        return false;
    };
    // Matcher `$($name:tt)*`, transcriber `$($name)*`, same `name`.
    let Some(rest) = matcher.strip_prefix("$($") else {
        return false;
    };
    let Some((name, fragment)) = rest
        .strip_suffix(")*")
        .and_then(|inner| inner.split_once(':'))
    else {
        return false;
    };
    is_plain_identifier(name)
        && matches!(fragment, "tt" | "item")
        && transcriber == format!("$(${name})*")
}

/// A token tree's code tokens between its delimiters, concatenated without
/// trivia. `None` unless the tree is a delimited group.
fn delimited_text(tree: &SyntaxNode) -> Option<String> {
    let tokens = code_tokens(tree);
    let (first, rest) = tokens.split_first()?;
    let (last, middle) = rest.split_last()?;
    let matched = matches!(
        (first.kind(), last.kind()),
        (SyntaxKind::L_PAREN, SyntaxKind::R_PAREN)
            | (SyntaxKind::L_BRACK, SyntaxKind::R_BRACK)
            | (SyntaxKind::L_CURLY, SyntaxKind::R_CURLY)
    );
    matched.then(|| middle.iter().map(|token| token.text()).collect())
}

fn is_plain_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
        && name != "crate"
}

/// The invocation's tokens as source text when they are complete `fn`
/// items, at least one carrying a literal `#[test]`, and nothing in them
/// could generate, gate or rename an item.
fn literal_test_items(tree: &SyntaxNode, local_macros: &BTreeSet<String>) -> Option<String> {
    let tokens = code_tokens(tree);
    if tokens.iter().any(|token| {
        token.kind() == SyntaxKind::DOLLAR
            || token.text().starts_with("r#")
            || token.text().starts_with("br#")
    }) {
        return None;
    }
    // `include!` splices unseen items; a file-local macro changes what the
    // body runs and the text is parsed without the file's definitions.
    let spliced = tokens.windows(2).any(|window| {
        window[1].kind() == SyntaxKind::BANG
            && matches!(window[0].text(), "include" | "macro_rules")
    });
    if spliced {
        return None;
    }
    let full = tree.text().to_string();
    let text = full.get(1..full.len().checked_sub(1)?)?.to_string();
    if text_invokes_local_macro(&text, local_macros) || text_has_conditional_attribute(&text) {
        return None;
    }
    let parse = parse_clean_source_file(&text)?;
    let file = parse.tree();
    let mut has_test = false;
    let mut items = 0;
    for item in file.items() {
        let ast::Item::Fn(function) = item else {
            return None;
        };
        items += 1;
        // Allowlist: any other attribute (a proc-macro attribute can rewrite
        // the emitted item into a binding such as `fn gate`) refuses the proof.
        if function.attrs().any(|attr| !inert_item_attribute(&attr)) {
            return None;
        }
        has_test |= function.attrs().any(|attr| {
            attr.syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect::<String>()
                == "#[test]"
        });
    }
    (items > 0 && has_test).then_some(text)
}

#[cfg(test)]
mod tests;
