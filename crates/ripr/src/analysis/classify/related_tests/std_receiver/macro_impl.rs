//! Macro-spelled impls of the owner trait (#11113 remainder).
//!
//! A `macro_rules!` body or macro call is a token tree, so an `impl Trait for
//! Type` it spells is not an indexed impl. The std-receiver demotion used to
//! keep credit for every macro whose text held `impl`, the trait name and
//! `for`, which a bitflags-shaped crate always has: its macro declares the
//! flags type and implements the trait for it, and `Vec::contains` in a test
//! stayed `direct_owner_call` for `Flags::contains`.
//!
//! A macro CALL keeps that text gate, read on its tokens so a comment (a doc
//! comment saying "Flags for the impl") passes nothing. Its arguments are
//! input to the macro, not its expansion: `m!(struct Marker; impl Flags for
//! Marker {})` can expand to `impl Flags for Vec<Marker>` through a
//! definition that never spells the trait name.
//!
//! For a `macro_rules!` DEFINITION this reader removes the credit only when
//! both of these hold:
//!
//! 1. every token that could name the trait sits in an impl header whose
//!    self type is established:
//!
//!    ```text
//!    impl [path ::] Trait for Ident ( `{` | `<` | `where` )
//!    ```
//!
//! 2. every other `impl ... for Self` header in the definition, whatever
//!    trait it names, also has an established self type. The trait may be
//!    reachable under another name (`use Flags as CollectionOps;` outside the
//!    macro), so `impl CollectionOps for Vec<u8>` keeps the credit. Inherent
//!    impls (no `for` before the body) are ignored.
//!
//! A self type is established when it is either
//!
//! - a plain identifier (never a path, reference, slice or `dyn` type) that
//!   is not the std head, is not a single-letter type parameter, and names a
//!   `struct`/`enum`/`union` declared by the same macro or by an indexed
//!   file; or
//! - `$name` where every matcher binding of `name` in the definition is
//!   `:ident` (the real `bitflags` crate's `impl $crate::Flags for
//!   $PublicBitFlags`), and the std head reaches no local macro under any
//!   name. No call of a local macro (by name or `use ... as` rename) spells
//!   the head, a type alias that may denote it (`type Bytes = Vec<u8>;` in
//!   any scope, `type Bytes = V<u8>;` after `use std::vec::Vec as V;`, an
//!   alias reaching a path outside the crate), a rename of either, or a name
//!   imported from outside the crate; and no local definition spells the
//!   head or such an alias. An identifier is one name, so only such a call
//!   could make the expansion implement the trait for the std type.
//!
//! An impl whose generics are lifetimes only (`impl<'de>`) is read like one
//! without generics; any type or const parameter keeps the credit. The trait
//! named in a qualified path (`<$T as $crate::Flags>::FLAGS`) implements
//! nothing. A longer token holding the trait name is accounted for as an
//! established self type, a metavariable name (`$PublicBitFlags`), a type
//! the macro declares, or the trait of an established header.
//!
//! Anything else (a type-generic impl, a `ty`/`tt`/`path` metavariable self
//! type, trait generics on the owner trait, the trait named in a bound or a
//! nested macro argument, or the trait name inside a literal or another
//! longer identifier) keeps the credit, exactly as before.

use ra_ap_syntax::{AstNode, SyntaxNode, ast};

/// Whether the macro at `node` may implement `trait_name` for the std type
/// `head`. `declared` answers whether an indexed file declares an ADT of that
/// name. `definition` is true for a `macro_rules!` item and false for a macro
/// call, whose tokens are arguments and are never narrowed.
pub(super) fn macro_may_implement_for_std(
    node: &SyntaxNode,
    definition: bool,
    trait_name: &str,
    head: &str,
    declared: &dyn Fn(&str) -> bool,
    head_reaches_macro: &dyn Fn() -> bool,
) -> bool {
    let text = node.text().to_string();
    if !(text.contains("impl") && text.contains(trait_name) && text.contains("for")) {
        return false;
    }
    let tokens = macro_tokens(node);
    if !definition {
        // The text gate, read on the call's tokens: a comment is not a token,
        // so a doc comment that says "Flags for the impl" passes the macro no
        // `impl`, no `for` and no name.
        return tokens.iter().any(|token| token.contains(trait_name))
            && tokens.iter().any(|token| token == "impl")
            && tokens.iter().any(|token| token == "for");
    }
    tokens_may_implement_for_std(&tokens, trait_name, head, declared, head_reaches_macro)
}

fn tokens_may_implement_for_std(
    tokens: &[String],
    trait_name: &str,
    head: &str,
    declared: &dyn Fn(&str) -> bool,
    head_reaches_macro: &dyn Fn() -> bool,
) -> bool {
    let established = |self_type: SelfType<'_>| match self_type {
        SelfType::Named(name) => {
            name != head
                && !(name.len() == 1 && name.bytes().all(|byte| byte.is_ascii_uppercase()))
                && (macro_declares_adt(tokens, name) || declared(name))
        }
        // `$name` bound only as `:ident` expands to one identifier, so the
        // self type is a std type only when that identifier is the std head.
        // The head reaches no local macro under any name, so no expansion
        // binds it.
        SelfType::Metavariable(name) => {
            metavariable_binds_only_ident(tokens, name) && !head_reaches_macro()
        }
    };
    let mut self_types = Vec::new();
    // Token ranges of `impl ... for` headers whose self type is established:
    // a longer token there (`PublicFlags`) names a trait whose impl is
    // already accounted for, whatever that trait is.
    let mut header_ranges = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token == "impl" {
            // Any trait impl may be the owner trait under another name.
            match impl_for_self_type(tokens, at) {
                ImplHeader::Inherent => {}
                ImplHeader::For(Some((self_type, for_at))) if established(self_type) => {
                    header_ranges.push(at..for_at);
                }
                ImplHeader::For(_) => return true,
            }
        }
        if token != trait_name || qualified_trait_use(tokens, at) {
            continue;
        }
        let Some(self_type) = impl_header_self_type(tokens, at) else {
            return true;
        };
        if !established(self_type) {
            return true;
        }
        if let SelfType::Named(name) = self_type {
            self_types.push(name);
        }
    }
    // A longer token holding the trait name (`TestFlags` for `Flags`) is
    // accounted for only as one of those self types, as a metavariable name
    // (`$PublicBitFlags`, replaced on expansion) or as the trait of an
    // established header; any other could be an alias of the trait or a
    // literal the macro pastes into a name.
    tokens.iter().enumerate().any(|(at, token)| {
        token != trait_name
            && token.contains(trait_name)
            && !self_types.contains(&token.as_str())
            && !(at > 0 && tokens[at - 1] == "$")
            && !macro_declares_adt(tokens, token)
            && !header_ranges.iter().any(|range| range.contains(&at))
    })
}

/// Whether a non-trivia token of the macro at `node`, outside `#[...]`
/// attributes, not the name a `struct`/`enum`/`union` declares and not a
/// later path segment, is one of `names`.
pub(super) fn macro_spells_any(
    node: &SyntaxNode,
    names: &std::collections::BTreeSet<String>,
) -> bool {
    let tokens = macro_tokens(node);
    let mut attribute_depth: Option<usize> = None;
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "[" | "(" | "{" => {
                if token == "[" && attribute_depth.is_none() && at > 0 && tokens[at - 1] == "#" {
                    attribute_depth = Some(depth);
                }
                depth += 1;
            }
            "]" | ")" | "}" => {
                depth = depth.saturating_sub(1);
                if attribute_depth == Some(depth) {
                    attribute_depth = None;
                }
            }
            // `struct Flags` declares a fresh type of that name, which
            // shadows any import, so it cannot be an alias. `$crate::Bits` or
            // `m::Bytes` names an item through a path; it is not the bare
            // alias in scope.
            _ if attribute_depth.is_none()
                && names.contains(token)
                && !(at > 0
                    && matches!(
                        tokens[at - 1].as_str(),
                        "struct" | "enum" | "union" | "type"
                    ))
                && !(at > 1 && tokens[at - 1] == ":" && tokens[at - 2] == ":") =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The identifiers a call's `arguments` bind, through an arm of the
/// `macro_rules!` item `definition`, to an `$name:ident` that the arm uses as
/// the self type of `impl [path ::] trait_name for $name` (#17277). Only arms
/// whose matcher is a flat run of literal tokens and `$x:ident` bindings are
/// read: a repetition, `$crate` or any other fragment leaves that arm
/// unread, so a forwarding macro such as bitflags' binds nothing here. An
/// arm that declares `struct $name` (or `enum`, `union` or `type`) makes the
/// bound identifier a fresh type or a local alias, so it is skipped too.
pub(super) fn ident_self_type_bindings(
    definition: &SyntaxNode,
    arguments: &SyntaxNode,
    trait_name: &str,
) -> Vec<String> {
    flat_arm_bindings(definition, arguments, |transcriber| {
        transcriber
            .iter()
            .enumerate()
            .filter(|(at, token)| *token == trait_name && !qualified_trait_use(transcriber, *at))
            .filter_map(|(at, _)| match impl_header_self_type(transcriber, at)? {
                SelfType::Metavariable(name) => Some(name.to_string()),
                SelfType::Named(_) => None,
            })
            .filter(|name| !arm_declares(transcriber, name, &["struct", "enum", "union", "type"]))
            .collect()
    })
}

/// Whether some arm of the `macro_rules!` item `definition` declares a
/// `struct`, `enum` or `union` named by a metavariable (#17277).
pub(super) fn declares_metavariable_type(definition: &SyntaxNode) -> bool {
    ast::MacroRules::cast(definition.clone())
        .and_then(|rules| rules.token_tree())
        .is_some_and(|body| {
            macro_tokens(body.syntax()).windows(2).any(|window| {
                matches!(window[0].as_str(), "struct" | "enum" | "union") && window[1] == "$"
            })
        })
}

/// The plain identifiers among the tokens of `node`.
pub(super) fn plain_idents(node: &SyntaxNode) -> Vec<String> {
    macro_tokens(node)
        .into_iter()
        .filter(|token| is_plain_ident(token))
        .collect()
}

/// Whether `transcriber` declares `$name` after one of `keywords`.
fn arm_declares(transcriber: &[String], name: &str, keywords: &[&str]) -> bool {
    transcriber.windows(3).any(|window| {
        keywords.contains(&window[0].as_str()) && window[1] == "$" && window[2] == name
    })
}

/// For each arm of the `macro_rules!` item `definition`, the token `arguments`
/// binds to one of the metavariables `wanted` picks from that arm's
/// transcriber, when the arm's matcher is flat (see [`flat_ident_binding`]).
fn flat_arm_bindings(
    definition: &SyntaxNode,
    arguments: &SyntaxNode,
    wanted: impl Fn(&[String]) -> Vec<String>,
) -> Vec<String> {
    let Some(body) = ast::MacroRules::cast(definition.clone()).and_then(|rules| rules.token_tree())
    else {
        return Vec::new();
    };
    let call = macro_tokens(arguments);
    // A call's outer delimiter does not take part in matching.
    let Some(call) = call.get(1..call.len().saturating_sub(1)) else {
        return Vec::new();
    };
    let subtrees: Vec<SyntaxNode> = body
        .syntax()
        .children()
        .filter(|child| ast::TokenTree::can_cast(child.kind()))
        .collect();
    subtrees
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|arm| {
            let matcher = macro_tokens(&arm[0]);
            let Some(matcher) = matcher.get(1..matcher.len().saturating_sub(1)) else {
                return Vec::new();
            };
            wanted(&macro_tokens(&arm[1]))
                .iter()
                .filter_map(|name| flat_ident_binding(matcher, call, name))
                .collect()
        })
        .collect()
}

/// The token `call` binds to `$name` when `matcher` is a flat run of literal
/// tokens and `$x:ident` bindings that consumes `call` exactly.
fn flat_ident_binding(matcher: &[String], call: &[String], name: &str) -> Option<String> {
    let (mut at, mut next, mut bound) = (0, 0, None);
    while at < matcher.len() {
        if matcher[at] == "$" {
            let variable = matcher.get(at + 1)?;
            if !is_plain_ident(variable)
                || variable == "crate"
                || matcher.get(at + 2).map(String::as_str) != Some(":")
                || matcher.get(at + 3).map(String::as_str) != Some("ident")
            {
                return None;
            }
            let token = call.get(next)?;
            if !is_plain_ident(token) {
                return None;
            }
            if variable == name {
                bound = Some(token.clone());
            }
            at += 4;
        } else {
            if call.get(next)? != &matcher[at] {
                return None;
            }
            at += 1;
        }
        next += 1;
    }
    if next == call.len() { bound } else { None }
}

/// Non-trivia tokens of the macro, with punctuation split into single
/// characters: a token tree does not glue `::`, and a parsed call may.
fn macro_tokens(node: &SyntaxNode) -> Vec<String> {
    let mut tokens = Vec::new();
    for token in node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
    {
        let text = token.text();
        if text.starts_with(is_word_start) || text.starts_with(['"', '\'']) {
            tokens.push(text.to_string());
        } else {
            tokens.extend(text.chars().map(String::from));
        }
    }
    tokens
}

fn is_word_start(character: char) -> bool {
    crate::analysis::is_name_letter(character) || character == '_'
}

fn is_plain_ident(token: &str) -> bool {
    token
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && token.chars().all(is_word_start)
}

/// `< Type as [path ::] Trait >`: a qualified path that names the trait to
/// select its item, which implements nothing.
fn qualified_trait_use(tokens: &[String], at: usize) -> bool {
    if tokens.get(at + 1).map(String::as_str) != Some(">") {
        return false;
    }
    let mut start = at;
    while start >= 3 && tokens[start - 1] == ":" && tokens[start - 2] == ":" {
        start -= 3;
        if !is_plain_ident(&tokens[start]) {
            return false;
        }
        if start >= 1 && tokens[start - 1] == "$" {
            if tokens[start] != "crate" {
                return false;
            }
            start -= 1;
        }
    }
    start >= 1 && tokens[start - 1] == "as"
}

/// An impl's self type as the macro spells it.
#[derive(Clone, Copy)]
enum SelfType<'a> {
    /// A plain identifier.
    Named(&'a str),
    /// `$name`, replaced on expansion by what the matcher bound.
    Metavariable(&'a str),
}

/// `Ident` or `$ident` at `at`, followed by `{`, `<` or `where`; the index
/// after it.
fn self_type_at(tokens: &[String], at: usize) -> Option<(SelfType<'_>, usize)> {
    let (self_type, next) = match tokens.get(at).map(String::as_str) {
        Some("$") => {
            let name = tokens.get(at + 1)?;
            (is_plain_ident(name) && name != "crate")
                .then_some((SelfType::Metavariable(name.as_str()), at + 2))?
        }
        Some(name) if is_plain_ident(name) => (SelfType::Named(name), at + 1),
        _ => return None,
    };
    matches!(
        tokens.get(next).map(String::as_str),
        Some("{" | "<" | "where")
    )
    .then_some((self_type, next))
}

const FRAGMENT_SPECIFIERS: &[&str] = &[
    "block",
    "expr",
    "expr_2021",
    "ident",
    "item",
    "lifetime",
    "literal",
    "meta",
    "pat",
    "pat_param",
    "path",
    "stmt",
    "tt",
    "ty",
    "vis",
];

/// Every matcher binding of `$name` uses the `ident` fragment, and there is
/// at least one. Any other fragment (`ty`, `path`, `tt`) may carry a std type.
fn metavariable_binds_only_ident(tokens: &[String], name: &str) -> bool {
    let mut bound = false;
    for window in tokens.windows(4) {
        // A binding names a fragment specifier; `$name ::` (a path) and
        // `$name : $ty` (a field or argument in a transcriber) do not.
        if window[0] == "$"
            && window[1] == name
            && window[2] == ":"
            && FRAGMENT_SPECIFIERS.contains(&window[3].as_str())
        {
            if window[3] != "ident" {
                return false;
            }
            bound = true;
        }
    }
    bound
}

/// The self type of `impl [path ::] Trait for Ident` when the trait token at
/// `at` sits in exactly that header.
fn impl_header_self_type(tokens: &[String], at: usize) -> Option<SelfType<'_>> {
    let mut start = at;
    while start >= 2 && tokens[start - 1] == ":" && tokens[start - 2] == ":" {
        start -= 2;
        if start >= 1 && tokens[start - 1] != "impl" && is_plain_ident(&tokens[start - 1]) {
            start -= 1;
            if start >= 1 && tokens[start - 1] == "$" {
                if tokens[start] != "crate" {
                    return None;
                }
                start -= 1;
            }
        }
    }
    if start == 0 || tokens[start - 1] != "impl" {
        return None;
    }
    if tokens.get(at + 1).map(String::as_str) != Some("for") {
        return None;
    }
    self_type_at(tokens, at + 2).map(|(self_type, _)| self_type)
}

enum ImplHeader<'a> {
    /// No `for` between `impl` and the body: an inherent impl, or `impl
    /// Trait` in type position.
    Inherent,
    /// `impl ... for Self`; the self type and the index of `for` when the
    /// self type is a plain identifier or `$ident` followed by `{`, `<` or
    /// `where`, and the impl declares no generics other than lifetimes.
    For(Option<(SelfType<'a>, usize)>),
}

/// Reads the header that starts at the `impl` token at `at` and ends at the
/// first `{` or `;`.
fn impl_for_self_type(tokens: &[String], at: usize) -> ImplHeader<'_> {
    let rest = tokens.get(at + 1..).unwrap_or_default();
    let end = rest
        .iter()
        .position(|token| token == "{" || token == ";")
        .unwrap_or(rest.len());
    let Some(for_at) = rest[..end].iter().position(|token| token == "for") else {
        return ImplHeader::Inherent;
    };
    if rest.first().map(String::as_str) == Some("<") && !lifetime_only_generics(rest) {
        return ImplHeader::For(None);
    }
    let for_at = at + 1 + for_at;
    ImplHeader::For(self_type_at(tokens, for_at + 1).map(|(self_type, _)| (self_type, for_at)))
}

/// `< 'a , 'b : 'a >`: a lifetime cannot stand for a type, so such an impl
/// is no more generic over its self type than one without generics. Any
/// other parameter (a type, a const, a nested `<`) may be the self type.
fn lifetime_only_generics(rest: &[String]) -> bool {
    let Some(close) = rest.iter().position(|token| token == ">") else {
        return false;
    };
    rest[1..close]
        .iter()
        .all(|token| token.starts_with('\'') || matches!(token.as_str(), "," | ":" | "+"))
}

fn macro_declares_adt(tokens: &[String], name: &str) -> bool {
    tokens
        .windows(2)
        .any(|pair| matches!(pair[0].as_str(), "struct" | "enum" | "union") && pair[1] == name)
}

#[cfg(test)]
mod tests;
