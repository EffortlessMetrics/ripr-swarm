//! One closed authority for source-visible Rust `cfg` / `cfg_attr`
//! test-gate classification (#3530, RIPR-SPEC-0153 family).
//!
//! Before this module the parser producer (`analysis::syntax::ra`) and the
//! facts normalizer (`super::test_styles`) each carried a partial copy of the
//! cfg-term rules, and the copies drifted: whitespace and multi-line
//! attribute spellings were demoted by the normalizer's line walk, and nested
//! `all(test, ...)` conjunctions were unrecognized everywhere. This module is
//! now the sole predicate authority both sides consume.
//!
//! The classification is a closed result (see [`CfgTestRequirement`]) over
//! structural token shapes only:
//!
//! - `cfg(test)` and `cfg(all(..., test, ...))` — at any nesting depth, any
//!   conjunct order — structurally require a test build;
//! - `any(...)` alternatives admit a test build among non-test builds
//!   ([`CfgTestRequirement::MayIncludeTest`]), `not(...)` and key-value
//!   predicates are provably independent of test;
//! - `cfg_attr` conditionally introduces attributes: it never gates the item
//!   itself on test, so it classifies at most
//!   [`CfgTestRequirement::MayIncludeTest`];
//! - comments, string/raw-string/byte-string literals, and lookalike
//!   identifiers (`test_support`, feature values containing `test`) cannot
//!   influence the result;
//! - unsupported, malformed, or unbalanced input is
//!   [`CfgTestRequirement::Unknown`] and never guesses from substrings.
//!
//! The result intentionally says nothing about which Cargo features or
//! targets are active; feature activation is not established statically.

/// Identifier spelling with one optional raw-identifier prefix removed.
/// `path` and `r#path` both yield `path`; other names are unchanged.
pub(crate) fn rust_ident_name(spelling: &str) -> &str {
    spelling.strip_prefix("r#").unwrap_or(spelling)
}

/// Closed classification of one source-visible configuration attribute's
/// effect on an item's test-build requirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CfgTestRequirement {
    /// A structurally test-required gate: the item only exists in test
    /// builds.
    RequiresTest,
    /// A test build may include the item, but a non-test build can too.
    MayIncludeTest,
    /// The attribute provably does not make the item test-only.
    IndependentOfTest,
    /// Unsupported, malformed, or structurally ambiguous input.
    Unknown,
}

use CfgTestRequirement::{
    IndependentOfTest as Independent, MayIncludeTest as MayInclude, RequiresTest, Unknown,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// An identifier or keyword (`cfg`, `all`, `test`, `target_os`, ...).
    Word(String),
    /// One ASCII punctuation character from the bounded allowed set.
    Punct(char),
    /// An opaque string, raw string, byte string, or numeric literal. Its
    /// text is deliberately unavailable so literal content can never
    /// manufacture a `test` term.
    Literal,
}

struct PositionedToken {
    offset: usize,
    token: Token,
}

/// Classifies one full attribute's text (`#[cfg(test)]`,
/// `#[cfg_attr(test, allow(dead_code))]`, `#![cfg(test)]`, `#[allow(...)]`).
///
/// Any well-formed attribute that is not `cfg`/`cfg_attr` is
/// [`CfgTestRequirement::IndependentOfTest`]: it does not gate item
/// availability. Malformed input is [`CfgTestRequirement::Unknown`].
pub(crate) fn classify_attribute(attr_text: &str) -> CfgTestRequirement {
    let Some(tokens) = positioned_tokens(attr_text) else {
        return Unknown;
    };
    let plain: Vec<Token> = tokens
        .into_iter()
        .map(|positioned| positioned.token)
        .collect();
    let body = match plain.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        // The caller's contract is attribute text, so an unrecognizable
        // envelope fails closed instead of guessing.
        _ => return Unknown,
    };
    if !body_is_balanced(body) {
        return Unknown;
    }
    match body {
        [
            Token::Word(path),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if body_is_balanced(inner) => {
            match path.as_str() {
                "cfg" => classify_predicate(inner),
                "cfg_attr" => classify_cfg_attr_arguments(inner),
                // Any other well-formed attribute cannot gate availability
                // on test.
                _ => Independent,
            }
        }
        // cfg-shaped but unparseable: fail closed.
        [Token::Word(path), ..] if path == "cfg" || path == "cfg_attr" => Unknown,
        _ => Independent,
    }
}

/// True when the attribute's classification is
/// [`CfgTestRequirement::RequiresTest`] — the shared answer the parser
/// producer and the facts normalizer both consume for "does this attribute
/// gate the item on test?".
pub(crate) fn attribute_requires_test(attr_text: &str) -> bool {
    classify_attribute(attr_text) == RequiresTest
}

/// The plain outer test gate, without conditional attribute introductions or
/// additional predicates. Consumers needing this closed spelling use the cfg
/// owner rather than deriving a source role from attribute text themselves.
pub(crate) fn attribute_is_plain_test_gate(attr_text: &str) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return false;
    };
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    matches!(
        tokens.as_slice(),
        [Token::Punct('#'), Token::Punct('['), Token::Word(cfg),
         Token::Punct('('), Token::Word(test), Token::Punct(')'), Token::Punct(']')]
            if cfg == "cfg" && test == "test"
    )
}

/// Conjunctively composes every attribute on one item. Rust applies multiple
/// `cfg` gates conjunctively, so a definitely test-required gate stays
/// test-required next to independent gates, and an unknown gate cannot
/// strengthen an otherwise non-test item by optimism.
pub(crate) fn attributes_require_test<I>(attributes: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    attributes
        .into_iter()
        .fold(Independent, |combined, attribute| {
            conjunctive(combined, classify_attribute(attribute.as_ref()))
        })
        == RequiresTest
}

/// Availability in a test build: `Some(true)` is enabled, `Some(false)`
/// disabled, and `None` unestablished. Unlike the test-only role query,
/// this evaluates `test = true`, `miri = false` (only the Miri interpreter
/// sets it) and empty Boolean combinators. Feature, target and custom atoms
/// stay unknown; no host configuration is guessed.
pub(crate) fn attribute_test_build_availability(attr_text: &str) -> Option<bool> {
    attribute_build_availability(attr_text, true)
}

/// Whether a `mod` declaration gate is an unevaluable plain `cfg` atom: a
/// direct `#[cfg(..)]` whose test-build availability is [`None`], or a
/// `#[cfg_attr(<P>, ..)]` whose `<P>` is known true in a test build and the
/// attributes it introduces carry only an unevaluable effective `cfg` gate
/// (for example `#[cfg_attr(all(), cfg(feature = ".."))]`).
///
/// `Some(true)` matches the `module_declaration_unestablished_gate` reader;
/// `Some(false)` means no unevaluable `cfg` gate; [`None`] means provably
/// off, malformed, an unestablished `cfg_attr` condition, or a nested or
/// non-`cfg` introduction ripr cannot treat as that atom.
pub(crate) fn attribute_carries_unestablished_cfg_gate(attr_text: &str) -> Option<bool> {
    let compact: String = attr_text.chars().filter(|c| !c.is_whitespace()).collect();
    let gated_shape = compact.starts_with("#[cfg(")
        || compact.starts_with("#![cfg(")
        || compact.starts_with("#[cfg_attr(")
        || compact.starts_with("#![cfg_attr(");
    match attribute_test_build_availability(attr_text) {
        Some(true) => return gated_shape.then_some(false),
        Some(false) => return None,
        None => {}
    }
    if compact.starts_with("#[cfg(") || compact.starts_with("#![cfg(") {
        return Some(true);
    }
    if gated_shape {
        return cfg_attr_evaluable_unestablished_cfg_gate(attr_text);
    }
    None
}

/// Availability with the test atom fixed and target, feature and custom atoms unknown.
pub(crate) fn attribute_build_availability(attr_text: &str, test: bool) -> Option<bool> {
    let tokens: Vec<_> = positioned_tokens(attr_text)?
        .into_iter()
        .map(|positioned| positioned.token)
        .collect();
    let body = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return None,
    };
    availability_attribute(body, 0, test).ok().flatten()
}

/// Whether the attribute is an outer `#[cfg(<predicate>)]` that no build
/// satisfies, whatever its features, target or test flag: the predicate is
/// false from empty combinators alone (`any()`, `not(all())`,
/// `all(unix, any())`). rustc strips such an item before it loads an
/// out-of-line module, so a `mod` it gates mounts nothing (#15877). Any atom
/// stays unknown, `cfg_attr` and malformed input answer `false`.
pub(crate) fn attribute_disables_every_build(attr_text: &str) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return false;
    };
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            Token::Word(cfg),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
            Token::Punct(']'),
        ] if cfg == "cfg" && body_is_balanced(inner) => match availability_arguments(inner) {
            // rustc accepts one predicate with an optional trailing comma
            // (`cfg(any(),)`).
            Ok(parts) if parts.len() == 1 => {
                matches!(
                    availability_predicate_with(parts[0], 1, None),
                    Ok(Some(false))
                )
            }
            _ => false,
        },
        _ => false,
    }
}

/// Availability of the item one attribute sits on, given the Cargo features
/// that may be enabled in a build (#17464): `Some(true)` compiled in,
/// `Some(false)` compiled out, `None` unestablished. A `feature = ".."` atom
/// naming a feature outside `may_be_enabled` is false (it cannot be on, so
/// `not(feature = "x")` is true); every other atom — a feature that may be
/// on, `test` (on for a unit test build, off when an integration test links
/// the library), target and custom atoms — stays unknown, so no default or
/// host configuration is guessed. An ordinary attribute imposes no gate
/// (`Some(true)`). A `cfg_attr` may introduce a gate and answers `None`, as
/// does malformed input. The caller owns the `may_be_enabled` proof.
pub(crate) fn attribute_availability_with_features_off(
    attr_text: &str,
    may_be_enabled: &std::collections::BTreeSet<String>,
) -> Option<bool> {
    let positioned = positioned_tokens(attr_text)?;
    // A feature atom whose literal names a feature that cannot be on is
    // rewritten to `any()`, the empty disjunction the evaluator already reads
    // as false; every other literal stays opaque.
    let mut tokens: Vec<Token> = Vec::with_capacity(positioned.len());
    let mut index = 0;
    while let Some(current) = positioned.get(index) {
        if let (Token::Word(key), Some(equals), Some(literal)) = (
            &current.token,
            positioned.get(index + 1),
            positioned.get(index + 2),
        ) && rust_ident_name(key) == "feature"
            && equals.token == Token::Punct('=')
            && literal.token == Token::Literal
        {
            let name = preservation_string_literal(attr_text, literal.offset)
                .and_then(preservation_string_value)?;
            if may_be_enabled.contains(&name) {
                tokens.extend([
                    current.token.clone(),
                    equals.token.clone(),
                    literal.token.clone(),
                ]);
            } else {
                tokens.extend([
                    Token::Word("any".to_string()),
                    Token::Punct('('),
                    Token::Punct(')'),
                ]);
            }
            index += 3;
            continue;
        }
        tokens.push(current.token.clone());
        index += 1;
    }
    let body = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return None,
    };
    match body {
        [
            Token::Word(cfg),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if cfg == "cfg" && body_is_balanced(inner) => match availability_arguments(inner) {
            Ok(parts) if parts.len() == 1 => availability_predicate_with(parts[0], 1, None)
                .ok()
                .flatten(),
            _ => None,
        },
        [Token::Word(name), ..] if name == "cfg" || name == "cfg_attr" || name == "r" => None,
        _ => Some(true),
    }
}

/// Whether one `#[cfg(<predicate>)]` / `#![cfg(<predicate>)]` attribute is
/// decided once every bare atom named in `off` is false (#19134): `Some(false)`
/// compiled out, `Some(true)` compiled in, `None` when the attribute is not a
/// plain `cfg`, is malformed, or still depends on another atom (`test`, a
/// feature, a target, a custom name outside `off`). The caller owns the proof
/// that the names in `off` are off.
pub(crate) fn cfg_attribute_decided_with_atoms_off(
    attr_text: &str,
    off: &std::collections::BTreeSet<String>,
) -> Option<bool> {
    let positioned = positioned_tokens(attr_text)?;
    let mut tokens: Vec<Token> = Vec::with_capacity(positioned.len());
    for (index, current) in positioned.iter().enumerate() {
        let bare_atom = !matches!(
            positioned.get(index + 1).map(|next| &next.token),
            Some(Token::Punct('=' | '('))
        );
        match &current.token {
            Token::Word(word) if bare_atom && off.contains(word) => tokens.extend([
                Token::Word("any".to_string()),
                Token::Punct('('),
                Token::Punct(')'),
            ]),
            token => tokens.push(token.clone()),
        }
    }
    let body = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return None,
    };
    match body {
        [
            Token::Word(cfg),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if cfg == "cfg" && body_is_balanced(inner) => match availability_arguments(inner) {
            Ok(parts) if parts.len() == 1 => availability_predicate_with(parts[0], 1, None)
                .ok()
                .flatten(),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `#[cfg_attr(<predicate>, test)]` makes the function a plain
/// `#[test]` in a test build: the predicate is known true there (`all()`,
/// `test`, `not(any())`) and `test` is the only attribute introduced. A
/// feature, target or custom predicate stays unknown and does not count, so
/// the function keeps whatever role it had without the attribute. A sibling
/// such as `ignore` or `should_panic` introduced beside `test` changes how
/// the test runs, and the readers of a test's attributes only see literal
/// `#[ignore]` / `#[should_panic]`, so it does not qualify either.
pub(crate) fn attribute_introduces_only_test(attr_text: &str) -> bool {
    true_cfg_attr_introduced(attr_text).is_some_and(|(count, has_test)| count == 1 && has_test)
}

/// Whether `#[cfg_attr(<predicate>, .., word, ..)]` introduces the bare
/// attribute `word` (`ignore`, `should_panic`) under a predicate known true in
/// a test build. A separate `#[cfg_attr(all(), ignore)]` beside a test must
/// count like a literal `#[ignore]` for the readers of a test's attributes.
pub(crate) fn attribute_introduces_bare(attr_text: &str, word: &str) -> bool {
    true_cfg_attr_introduced_with(attr_text, word).is_some_and(|(_, has_word)| has_word)
}

/// For a `cfg_attr` whose predicate is known true in a test build: how many
/// attributes it introduces and whether one of them is the bare `test`.
fn true_cfg_attr_introduced(attr_text: &str) -> Option<(usize, bool)> {
    true_cfg_attr_introduced_with(attr_text, "test")
}

fn true_cfg_attr_introduced_with(attr_text: &str, word: &str) -> Option<(usize, bool)> {
    let tokens: Vec<_> = positioned_tokens(attr_text)?
        .into_iter()
        .map(|positioned| positioned.token)
        .collect();
    let [
        Token::Punct('#'),
        Token::Punct('['),
        Token::Word(name),
        Token::Punct('('),
        inner @ ..,
        Token::Punct(')'),
        Token::Punct(']'),
    ] = tokens.as_slice()
    else {
        return None;
    };
    if name != "cfg_attr" || !body_is_balanced(inner) {
        return None;
    }
    let parts = availability_arguments(inner).ok()?;
    let (condition, introduced) = parts.split_first()?;
    if !matches!(availability_predicate(condition, 0), Ok(Some(true))) {
        return None;
    }
    let has_test = introduced.iter().any(|part| match part {
        [Token::Word(found)] => found == word,
        // `ignore = ".."` and `should_panic(expected = "..")` still introduce the attribute.
        [Token::Word(found), ..] => word != "test" && found == word,
        _ => false,
    });
    Some((introduced.len(), has_test))
}

/// Whether `attr_text` is a `cfg_attr` that may introduce `word` in a test
/// build: its predicate is not known false, and one of the attributes it
/// introduces is `word`, bare or with arguments (`ignore = ".."`). Comments
/// and string contents are not read as introductions. A `cfg_attr` ripr
/// cannot parse, or a nested `cfg_attr` holding the word, may introduce it:
/// callers that withhold credit on `true` fail closed (#16942).
pub(crate) fn attribute_may_introduce(attr_text: &str, word: &str) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return attr_text.contains("cfg_attr") && attr_text.contains(word);
    };
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    let [
        Token::Punct('#'),
        Token::Punct('['),
        Token::Word(name),
        Token::Punct('('),
        inner @ ..,
        Token::Punct(')'),
        Token::Punct(']'),
    ] = tokens.as_slice()
    else {
        return false;
    };
    if name != "cfg_attr" {
        return false;
    }
    let names_word = |part: &[Token]| {
        part.iter()
            .any(|token| matches!(token, Token::Word(found) if found == word))
    };
    if !body_is_balanced(inner) {
        return names_word(inner);
    }
    let Ok(parts) = availability_arguments(inner) else {
        return names_word(inner);
    };
    let Some((condition, introduced)) = parts.split_first() else {
        return false;
    };
    if matches!(availability_predicate(condition, 0), Ok(Some(false))) {
        return false;
    }
    introduced.iter().any(|part| match part {
        [Token::Word(found), ..] if found == word => true,
        [Token::Word(found), ..] if found == "cfg_attr" => names_word(part),
        _ => false,
    })
}

/// A flat inactive `cfg_attr` with bare prelude flags and supported lint metadata.
/// Unknown, malformed and nested introductions retain the existing boundary.
pub(crate) fn attribute_is_known_inactive_prelude_flags(attr_text: &str) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return false;
    };
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    let body = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return false,
    };
    let [
        Token::Word(name),
        Token::Punct('('),
        inner @ ..,
        Token::Punct(')'),
    ] = body
    else {
        return false;
    };
    if name != "cfg_attr" || !body_is_balanced(inner) {
        return false;
    }
    let Ok(parts) = availability_arguments(inner) else {
        return false;
    };
    let Some((condition, introduced)) = parts.split_first() else {
        return false;
    };
    let bare_flag = |part: &[Token]| matches!(part, [Token::Word(name)] if matches!(name.as_str(), "no_std" | "no_implicit_prelude"));
    if !introduced.iter().any(|part| bare_flag(part))
        || !matches!(availability_predicate(condition, 0), Ok(Some(false)))
    {
        return false;
    }
    use ra_ap_syntax::{AstNode, ast};
    let source = format!("{attr_text}\nfn __ripr_prelude_metadata() {{}}");
    let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(&source) else {
        return false;
    };
    let Some(attribute) = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::CfgAttrMeta::cast)
    else {
        return false;
    };
    let metas: Vec<_> = attribute.metas().collect();
    metas.len() == introduced.len()
        && metas
            .iter()
            .zip(introduced)
            .all(|(meta, tokens)| bare_flag(tokens) || inactive_prelude_lint_sibling(meta))
}

/// Lint lists are inert built-ins, but their token trees need metadata parsing.
fn inactive_prelude_lint_sibling(meta: &ra_ap_syntax::ast::Meta) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let ast::Meta::TokenTreeMeta(meta) = meta else {
        return false;
    };
    let Some(path) = meta.path() else {
        return false;
    };
    if !matches!(
        path.syntax().text().to_string().as_str(),
        "allow" | "warn" | "deny" | "forbid" | "expect"
    ) {
        return false;
    }
    let Some(tree) = meta.token_tree() else {
        return false;
    };
    let text = tree.syntax().text().to_string();
    let Some(inner) = text
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
    else {
        return false;
    };
    // cfg_attr's existing metadata grammar checks lint paths and value syntax.
    let source = format!("#[cfg_attr(test, {inner})] fn __ripr_lint_metadata() {{}}");
    let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(&source) else {
        return false;
    };
    let Some(list) = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::CfgAttrMeta::cast)
    else {
        return false;
    };
    let members: Vec<_> = list.metas().collect();
    let mut lint_count = 0;
    for (index, member) in members.iter().enumerate() {
        match member {
            ast::Meta::PathMeta(_) => lint_count += 1,
            ast::Meta::KeyValueMeta(value) if index + 1 == members.len() && lint_count > 0 => {
                if !value
                    .path()
                    .is_some_and(|path| path.syntax().text() == "reason")
                {
                    return false;
                }
                let Some(ast::Expr::Literal(literal)) = value.expr() else {
                    return false;
                };
                let ast::LiteralKind::String(string) = literal.kind() else {
                    return false;
                };
                if string.value().is_err() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    lint_count > 0
}

/// Whether an attribute can only preserve the source items it annotates.
/// This is narrower than configuration availability: a proc attribute may be
/// configuration-inert while replacing a module and its bindings entirely.
/// Only known built-ins and recursively inert cfg_attr introductions qualify.
pub(crate) fn attribute_preserves_source_items(attr_text: &str) -> bool {
    attribute_preserves_items_with(attr_text, false)
}

/// [`attribute_preserves_source_items`] widened for the inherent-entry
/// identity guards only (#19134): it also accepts, by spelling, the std
/// builtin derives (`Clone`, `Copy`, `Debug`, `Default`, `PartialEq`, `Eq`,
/// `PartialOrd`, `Ord`, `Hash`, bare or `core::`/`std::` qualified) and the
/// built-in attributes `non_exhaustive`, `track_caller`, `repr(..)`,
/// `inline`, `cold`, `must_use` and `automatically_derived`. Custom derives
/// and any unknown (proc-macro) attribute still refuse.
///
/// This reads text, not name resolution. A built-in attribute cannot be
/// rebound (rustc rejects the use, E0659), but `derive` and the derive names
/// are prelude macros an import can rebind, so the caller must separately
/// establish that they are std's
/// (`call_identity::entry_prelude_macros_are_std`). Other consumers keep the
/// narrower list because they answer different questions.
pub(crate) fn attribute_preserves_entry_items(attr_text: &str) -> bool {
    attribute_preserves_items_with(attr_text, true)
}

/// Whether a `cfg_attr` cannot gate the item it sits on away or rewrite it:
/// every introduced attribute is item-preserving under
/// [`attribute_preserves_entry_items`] (which includes `no_std`,
/// `feature(..)`, `doc(..)` and lint attributes), and none is `path` or
/// `macro_use`. A plain `cfg` or any other attribute is `false`.
pub(crate) fn cfg_attr_cannot_gate_item(attr_text: &str) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return false;
    };
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    let body = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return false,
    };
    matches!(body, [Token::Word(name), Token::Punct('('), .., Token::Punct(')')] if name == "cfg_attr")
        && !introduces_remapping(body, 0)
        && attribute_preserves_entry_items(attr_text)
}

fn introduces_remapping(tokens: &[Token], depth: usize) -> bool {
    if depth > MAX_PREDICATE_NESTING {
        return true;
    }
    match tokens {
        [Token::Word(name), ..] if matches!(name.as_str(), "path" | "macro_use") => true,
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg_attr" => availability_arguments(inner).map_or(true, |parts| {
            parts
                .iter()
                .skip(1)
                .any(|part| introduces_remapping(part, depth + 1))
        }),
        _ => false,
    }
}

fn attribute_preserves_items_with(attr_text: &str, entry: bool) -> bool {
    let Some(positioned) = positioned_tokens(attr_text) else {
        return false;
    };
    // Literal shape belongs only to preservation. CFG literals stay opaque.
    let strings: Vec<_> = positioned
        .iter()
        .map(|token| match token.token {
            Token::Literal => preservation_string_literal(attr_text, token.offset),
            _ => None,
        })
        .collect();
    let tokens: Vec<_> = positioned.into_iter().map(|token| token.token).collect();
    let (body, strings, inner_attribute) = match tokens.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => (body, &strings[2..strings.len() - 1], false),
        [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => (body, &strings[3..strings.len() - 1], true),
        _ => return false,
    };
    preserving_attribute(body, strings, inner_attribute, 0, entry)
}

fn preserving_attribute(
    tokens: &[Token],
    strings: &[Option<&str>],
    inner_attribute: bool,
    depth: usize,
    entry: bool,
) -> bool {
    if depth > MAX_PREDICATE_NESTING || !body_is_balanced(tokens) {
        return false;
    }
    match tokens {
        // #19134: item-preserving builtins, for the inherent-entry guards.
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if entry && name == "derive" => builtin_derive_arguments(inner),
        [Token::Word(name)] | [Token::Word(name), Token::Punct('='), Token::Literal]
            if entry
                && matches!(
                    name.as_str(),
                    "non_exhaustive"
                        | "track_caller"
                        | "inline"
                        | "cold"
                        | "must_use"
                        | "automatically_derived"
                ) =>
        {
            true
        }
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if entry
            && matches!(name.as_str(), "repr" | "inline")
            && inner.iter().all(|token| {
                matches!(token, Token::Word(_) | Token::Literal)
                    || matches!(token, Token::Punct('(' | ')' | ','))
            }) =>
        {
            true
        }
        // These crate built-ins change preludes, entry-point generation or
        // compiler limits/features, rather than replacing source items.
        // Keep their declared forms closed; this is not compiler admission
        // or proof that a libtest harness can run under an active feature.
        [Token::Word(name)] if matches!(name.as_str(), "no_std" | "no_main") => true,
        // Independent macro binding still refuses no_implicit_prelude.
        [Token::Word(name)] if name == "no_implicit_prelude" => true,
        [Token::Word(name)] if inner_attribute && name == "no_builtins" => true,
        [Token::Word(name), Token::Punct('='), Token::Literal]
            if matches!(name.as_str(), "recursion_limit" | "type_length_limit") =>
        {
            true
        }
        [Token::Word(name), Token::Punct('='), Token::Literal]
            if inner_attribute
                && matches!(
                    name.as_str(),
                    "crate_name" | "crate_type" | "windows_subsystem"
                ) =>
        {
            let Some(value) = strings[2].and_then(preservation_string_value) else {
                return false;
            };
            match name.as_str() {
                "crate_name" => {
                    !value.is_empty()
                        && value
                            .chars()
                            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                }
                "crate_type" => matches!(
                    value.as_str(),
                    "bin" | "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
                ),
                "windows_subsystem" => matches!(value.as_str(), "console" | "windows"),
                _ => false,
            }
        }
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "debugger_visualizer" => {
            let Ok(parts) = preservation_arguments(inner, &strings[2..2 + inner.len()]) else {
                return false;
            };
            matches!(parts.as_slice(), [([Token::Word(key), Token::Punct('='), Token::Literal], values)]
                if matches!(key.as_str(), "natvis_file" | "gdb_script_file")
                    && values[2].and_then(preservation_string_value).is_some_and(|value| !value.is_empty()))
        }
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "feature" => availability_arguments(inner)
            .is_ok_and(|parts| parts.iter().all(|part| matches!(part, [Token::Word(_)]))),
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg" => {
            matches!(availability_predicate(inner, depth + 1), Ok(Some(true)))
        }
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg_attr" => {
            let Ok(parts) = preservation_arguments(inner, &strings[2..2 + inner.len()]) else {
                return false;
            };
            let Some(((condition, _), introduced)) = parts.split_first() else {
                return false;
            };
            if introduced.is_empty() {
                return false;
            }
            // Forbidden even in inactive or nested cfg_attr introductions.
            if introduced
                .iter()
                .any(|(tokens, _)| introduces_crate_identity(tokens, 0))
            {
                return false;
            }
            match availability_predicate(condition, depth + 1) {
                Ok(Some(false)) => true,
                Ok(_) => introduced.iter().all(|(attribute, strings)| {
                    preserving_attribute(attribute, strings, inner_attribute, depth + 1, entry)
                }),
                Err(()) => false,
            }
        }
        [Token::Word(name)]
        | [Token::Word(name), Token::Punct('='), ..]
        | [Token::Word(name), Token::Punct('('), .., Token::Punct(')')] => matches!(
            name.as_str(),
            "allow"
                | "warn"
                | "deny"
                | "forbid"
                | "expect"
                | "doc"
                | "path"
                | "macro_use"
                | "deprecated"
        ),
        _ => false,
    }
}

type PreservationArgument<'a, 's> = (&'a [Token], &'a [Option<&'s str>]);

// Align the preservation-only string projection with existing comma slices.
fn preservation_arguments<'a, 's>(
    tokens: &'a [Token],
    strings: &'a [Option<&'s str>],
) -> Result<Vec<PreservationArgument<'a, 's>>, ()> {
    let mut offset = 0;
    availability_arguments(tokens)?
        .into_iter()
        .map(|part| {
            let values = &strings[offset..offset + part.len()];
            offset += part.len() + 1;
            Ok((part, values))
        })
        .collect()
}

/// `derive(..)` arguments: every path is a std builtin derivable trait,
/// bare or `core::`/`std::` qualified (`std::clone::Clone`, `core::fmt::Debug`).
fn builtin_derive_arguments(inner: &[Token]) -> bool {
    let Ok(parts) = availability_arguments(inner) else {
        return false;
    };
    !parts.is_empty()
        && parts.iter().all(|part| {
            let mut words = Vec::new();
            let mut expect_word = true;
            let mut index = 0;
            while index < part.len() {
                match (&part[index], expect_word) {
                    (Token::Word(word), true) => {
                        words.push(word.as_str());
                        expect_word = false;
                        index += 1;
                    }
                    (Token::Punct(':'), false)
                        if part.get(index + 1) == Some(&Token::Punct(':')) =>
                    {
                        expect_word = true;
                        index += 2;
                    }
                    _ => return false,
                }
            }
            if expect_word {
                return false;
            }
            let Some((last, qualifiers)) = words.split_last() else {
                return false;
            };
            let qualified_ok = match qualifiers {
                [] => true,
                [root, module @ ..] => {
                    matches!(*root, "core" | "std")
                        && module.len() == 1
                        && matches!(
                            (module[0], *last),
                            ("clone", "Clone")
                                | ("marker", "Copy")
                                | ("fmt", "Debug")
                                | ("default", "Default")
                                | ("cmp", "PartialEq" | "Eq" | "PartialOrd" | "Ord")
                                | ("hash", "Hash")
                        )
                }
            };
            qualified_ok
                && matches!(
                    *last,
                    "Clone"
                        | "Copy"
                        | "Debug"
                        | "Default"
                        | "PartialEq"
                        | "Eq"
                        | "PartialOrd"
                        | "Ord"
                        | "Hash"
                )
        })
}

fn introduces_crate_identity(tokens: &[Token], depth: usize) -> bool {
    if depth > MAX_PREDICATE_NESTING {
        return true;
    }
    match tokens {
        [Token::Word(name), ..] if matches!(name.as_str(), "crate_name" | "crate_type") => true,
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg_attr" => availability_arguments(inner).map_or(true, |parts| {
            parts
                .iter()
                .skip(1)
                .any(|part| introduces_crate_identity(part, depth + 1))
        }),
        _ => false,
    }
}

fn preservation_string_literal(text: &str, offset: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let end = match bytes.get(offset) {
        Some(b'"') => skip_regular_string(bytes, offset)?,
        Some(b'r') => {
            let (quote, hashes) = raw_string_start(bytes, offset)?;
            skip_raw_string(bytes, quote, hashes)?
        }
        _ => return None,
    };
    text.get(offset..end)
}

fn preservation_string_value(literal: &str) -> Option<String> {
    use ra_ap_syntax::{AstNode, AstToken, ast};
    let source = format!("const _: &str = {literal};");
    let parsed = crate::analysis::syntax::parse_clean_source_file(&source)?;
    let string = parsed
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .find_map(ast::String::cast)?;
    string.value().ok().map(|value| value.into_owned())
}

fn availability_attribute(tokens: &[Token], depth: usize, test: bool) -> Result<Option<bool>, ()> {
    if depth > MAX_PREDICATE_NESTING || !body_is_balanced(tokens) {
        return Err(());
    }
    match tokens {
        // Raw identifiers (and separated lookalikes) need lexical adjacency
        // authority that this token projection does not retain. They may name
        // cfg/cfg_attr, so never treat them as inert ordinary attributes.
        [Token::Word(raw), Token::Punct('#'), ..] if raw == "r" => Err(()),
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg" => availability_predicate_with(inner, depth + 1, Some(test)),
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg_attr" => {
            let parts = availability_arguments(inner)?;
            let Some((condition, introduced)) = parts.split_first() else {
                return Err(());
            };
            if introduced.is_empty() {
                return Err(());
            }
            let condition = availability_predicate_with(condition, depth + 1, Some(test))?;
            let introduced = introduced
                .iter()
                .map(|part| availability_attribute(part, depth + 1, test))
                .collect::<Result<Vec<_>, _>>()?;
            let introduced = availability_all(&introduced);
            Ok(match condition {
                Some(false) => Some(true),
                Some(true) => introduced,
                None if introduced == Some(true) => Some(true),
                None => None,
            })
        }
        [Token::Word(name), ..] if name == "cfg" || name == "cfg_attr" => Err(()),
        // Ordinary attributes do not impose a configuration predicate.
        _ => Ok(Some(true)),
    }
}

fn availability_predicate(tokens: &[Token], depth: usize) -> Result<Option<bool>, ()> {
    availability_predicate_with(tokens, depth, Some(true))
}

/// Evaluate a cfg predicate with the chosen test flag, or across every build.
fn availability_predicate_with(
    tokens: &[Token],
    depth: usize,
    test: Option<bool>,
) -> Result<Option<bool>, ()> {
    if depth > MAX_PREDICATE_NESTING || !body_is_balanced(tokens) {
        return Err(());
    }
    match tokens {
        [Token::Word(name)] if name == "test" => Ok(test),
        // Only the Miri interpreter sets `miri`; the build a reader of `test`
        // asks about is what Cargo compiles for `cargo test` or a library.
        [Token::Word(name)] if name == "miri" && test.is_some() => Ok(Some(false)),
        [Token::Word(_)] | [Token::Word(_), Token::Punct('='), Token::Literal] => Ok(None),
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] => {
            let parts = availability_arguments(inner)?;
            let values = parts
                .iter()
                .map(|part| availability_predicate_with(part, depth + 1, test))
                .collect::<Result<Vec<_>, _>>()?;
            match name.as_str() {
                "all" => Ok(availability_all(&values)),
                "any" if values.contains(&Some(true)) => Ok(Some(true)),
                "any" if values.iter().all(|value| *value == Some(false)) => Ok(Some(false)),
                "any" => Ok(None),
                "not" => match values.as_slice() {
                    [value] => Ok(value.map(|enabled| !enabled)),
                    _ => Err(()),
                },
                _ => Err(()),
            }
        }
        _ => Err(()),
    }
}

fn availability_all(values: &[Option<bool>]) -> Option<bool> {
    if values.contains(&Some(false)) {
        Some(false)
    } else if values.iter().all(|value| *value == Some(true)) {
        Some(true)
    } else {
        None
    }
}

fn attribute_envelope_body(tokens: &[Token]) -> Option<&[Token]> {
    match tokens {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ]
        | [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => Some(body),
        _ => None,
    }
}

fn cfg_attr_evaluable_unestablished_cfg_gate(attr_text: &str) -> Option<bool> {
    let tokens: Vec<_> = positioned_tokens(attr_text)?
        .into_iter()
        .map(|positioned| positioned.token)
        .collect();
    let body = attribute_envelope_body(tokens.as_slice())?;
    let [
        Token::Word(name),
        Token::Punct('('),
        inner @ ..,
        Token::Punct(')'),
    ] = body
    else {
        return None;
    };
    if name != "cfg_attr" || !body_is_balanced(inner) {
        return None;
    }
    let parts = availability_arguments(inner).ok()?;
    let (condition, introduced) = parts.split_first()?;
    if introduced.is_empty() {
        return None;
    }
    if availability_predicate(condition, 0) != Ok(Some(true)) {
        return None;
    }
    let introduced = introduced
        .iter()
        .map(|part| availability_attribute(part, 1, true))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    match availability_all(&introduced) {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}

/// Keep a trailing comma, but never silently discard an interior empty
/// predicate. A malformed operand is distinct from an unknown valid atom.
fn availability_arguments(tokens: &[Token]) -> Result<Vec<&[Token]>, ()> {
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = split_top_level_commas(tokens);
    if parts.last().is_some_and(|part| part.is_empty()) {
        parts.pop();
    }
    if parts.iter().any(|part| part.is_empty()) {
        Err(())
    } else {
        Ok(parts)
    }
}

/// Splits one line (or joined continuation lines) at the end of its leading
/// attribute, skipping strings, raw strings, and comments while matching
/// brackets. Returns the attribute text (including `#`/`#![` and `]`) and
/// the unconsumed remainder. `None` means no complete leading attribute is
/// present — callers treat that as no gate credit (fail closed).
pub(crate) fn split_leading_attribute(text: &str) -> Option<(&str, &str)> {
    let leading = text.trim_start();
    if !leading.starts_with("#[") && !leading.starts_with("#![") {
        return None;
    }
    let attribute_start = text.len() - leading.len();
    // The line often continues after the attribute (`#[cfg(test)] mod
    // módulos {`), and the remainder may hold non-ASCII Rust syntax the
    // fail-closed lexer cannot traverse. Bound the lexing to the attribute
    // itself: find its closing bracket with a string-aware byte scan, then
    // lex only those bytes.
    let end = attribute_start + leading_attribute_byte_len(leading)?;
    let attribute = text.get(attribute_start..end)?;
    let tokens = positioned_tokens(attribute)?;
    let mut depth = 0usize;
    for positioned in &tokens {
        match positioned.token {
            Token::Punct('[') => depth = depth.saturating_add(1),
            Token::Punct(']') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    // Token offsets are attribute-relative: the attribute
                    // slice is bounded by them, while the remainder stays
                    // anchored to the full line.
                    let end = positioned.offset + ']'.len_utf8();
                    return Some((attribute.get(..end)?, text.get(attribute_start + end..)?));
                }
            }
            _ => {}
        }
    }
    None
}

/// Byte length of the leading `#[...]` attribute, tracking bracket depth
/// with string-literal awareness (raw-string hashes are inert to depth).
/// Returns `None` when the brackets never balance.
fn leading_attribute_byte_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut depth = 0usize;
    let mut in_string: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(quote) = in_string {
            match byte {
                b'\\' => index += 2,
                _ if byte == quote => {
                    in_string = None;
                    index += 1;
                }
                _ => index += 1,
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                in_string = Some(byte);
                index += 1;
            }
            b'[' | b'(' => {
                depth += 1;
                index += 1;
            }
            b']' | b')' => {
                depth = depth.checked_sub(1)?;
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// Nesting depth bound for predicate recursion. Real cfg expressions nest a
/// handful of levels; anything past this bound is exotic input that fails
/// closed rather than risking unbounded recursion on the stack.
const MAX_PREDICATE_NESTING: usize = 64;

/// Classifies the token sequence inside `cfg(...)`.
fn classify_predicate(tokens: &[Token]) -> CfgTestRequirement {
    classify_predicate_at_depth(tokens, 0)
}

fn classify_predicate_at_depth(tokens: &[Token], depth: usize) -> CfgTestRequirement {
    if depth > MAX_PREDICATE_NESTING {
        return Unknown;
    }
    let depth = depth + 1;
    match tokens {
        [Token::Word(option)] if option == "test" => RequiresTest,
        // A bare custom option (`cfg(unix)`) is provably not a test gate.
        [Token::Word(_)] => Independent,
        // Key-value predicates (`cfg(target_os = "test")`) never require
        // test: the literal is opaque and cannot manufacture a term.
        [Token::Word(_), Token::Punct('='), Token::Literal] => Independent,
        [
            Token::Word(gate),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if body_is_balanced(inner) => {
            let branches: Vec<CfgTestRequirement> = split_top_level_commas(inner)
                .into_iter()
                .filter(|branch| !branch.is_empty())
                .map(|branch| classify_predicate_at_depth(branch, depth))
                .collect();
            if branches.is_empty() {
                // Empty combinators do not establish a test-only role.
                // Availability is a separate query: all() is true, any() false.
                return Unknown;
            }
            match gate.as_str() {
                "all" => branches.into_iter().fold(Independent, conjunctive),
                "any" => branches.into_iter().fold(Independent, disjunctive),
                "not" => {
                    // Negation can never structurally require test; an
                    // unreadable operand stays unknown. The operand shares
                    // this frame's depth budget so chained `not`s cannot
                    // restart the recursion counter.
                    //
                    // Reuse the operand's branch reading instead of
                    // classifying `inner` again: a second walk per `not`
                    // doubles the work at every level, so a 34-deep
                    // `not(not(...))` chain never finished. `inner` with a
                    // top-level comma never matched a readable shape, so
                    // anything but exactly one operand stays unknown.
                    if split_top_level_commas(inner).len() != 1 {
                        return Unknown;
                    }
                    match branches.as_slice() {
                        [Unknown] => Unknown,
                        [_] => Independent,
                        _ => Unknown,
                    }
                }
                _ => Unknown,
            }
        }
        _ => Unknown,
    }
}

/// Classifies the token sequence inside `cfg_attr(...)`.
///
/// `cfg_attr(condition, introduced...)` never gates the item itself on test:
/// when the condition fails the item stays present without the introduced
/// attributes. A conditional introduction of a test-requiring `cfg` gate
/// therefore classifies at most [`CfgTestRequirement::MayIncludeTest`] —
/// feature activation is not established statically.
fn classify_cfg_attr_arguments(arguments: &[Token]) -> CfgTestRequirement {
    let parts = split_top_level_commas(arguments);
    let Some((condition, introduced)) = parts.split_first() else {
        return Unknown;
    };
    let introduced: Vec<&[Token]> = introduced
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    if introduced.is_empty() {
        // `cfg_attr(P)` with no introduced attribute is malformed.
        return Unknown;
    }
    match classify_predicate(condition) {
        Unknown => Unknown,
        _ => {
            let introduces_test_gate = introduced.iter().any(|attribute| {
                matches!(
                    classify_introduced_cfg_gate(attribute),
                    Some(MayInclude | RequiresTest)
                )
            });
            if introduces_test_gate {
                MayInclude
            } else {
                Independent
            }
        }
    }
}

/// True when any attribute in the set is a `cfg_attr` that conditionally
/// introduces a `path` attribute on the item (#3533).
///
/// `#[cfg_attr(condition, path = "...")]` makes the item's module file target
/// configuration-dependent: the compiler loads the introduced target when the
/// condition holds and the default layout (or nothing) otherwise, so no
/// single static target exists. The module-path producer treats such
/// declarations as a typed unknown instead of resolving the default file,
/// which Rust would not compile under the conditional configuration.
///
/// Structural detection only: `path` must introduce an attribute at a
/// `cfg_attr` argument position. String contents are opaque tokens, so
/// `cfg(feature = "path")` conditions and comments cannot trigger it. Nested
/// `cfg_attr` introductions are followed (their conditions skipped, depth
/// bounded) because a missed conditional `path` would resolve the wrong
/// module file — the over-emission direction. Unreadable nesting beyond the
/// bound fails closed to `true`: unreadable input could hide a path
/// introduction.
pub(crate) fn attributes_conditionally_introduce_path<I>(attributes: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    attributes
        .into_iter()
        .any(|attribute| attribute_conditionally_introduces_path(attribute.as_ref()))
}

fn attribute_conditionally_introduces_path(attribute: &str) -> bool {
    let Some(tokens) = positioned_tokens(attribute) else {
        // The bounded ASCII lexer cannot read this attribute. Rust accepts
        // Unicode identifiers in predicate position (XID_Start/XID_Continue,
        // e.g. `#[cfg_attr(é, path = "alternate.rs")]`), so an unreadable
        // `cfg_attr` could hide a conditional `path` introduction that would
        // resolve the wrong module file. Fail closed only for attributes
        // whose head is recognizably `cfg_attr`; any other unlexable
        // attribute cannot introduce a module path.
        return unlexable_attribute_head_is_cfg_attr(attribute);
    };
    let plain: Vec<Token> = tokens
        .into_iter()
        .map(|positioned| positioned.token)
        .collect();
    let body = match plain.as_slice() {
        [
            Token::Punct('#'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        [
            Token::Punct('#'),
            Token::Punct('!'),
            Token::Punct('['),
            body @ ..,
            Token::Punct(']'),
        ] => body,
        _ => return false,
    };
    if !body_is_balanced(body) {
        return false;
    }
    match body {
        [
            Token::Word(name),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if name == "cfg_attr" && body_is_balanced(inner) => {
            cfg_attr_arguments_introduce_path(inner, 0)
        }
        _ => false,
    }
}

/// The files the `path = ".."` attributes a `cfg_attr` introduces can name, in
/// a build where its condition is not known false (#20309). `None` when the
/// attribute cannot be read, or when a `path` in it is not one plain string
/// literal, so the file it names is unknown.
///
/// Every `path = ".."` in the attribute counts, a `cfg` key of that name
/// included: a reader that asks which files may be loaded can take one too
/// many, never one too few.
pub(crate) fn conditional_path_literals(attribute: &str) -> Option<Vec<String>> {
    let tokens = positioned_tokens(attribute)?;
    let plain: Vec<Token> = tokens.iter().map(|token| token.token.clone()).collect();
    if let [
        Token::Punct('#'),
        Token::Punct('['),
        Token::Word(name),
        Token::Punct('('),
        inner @ ..,
        Token::Punct(')'),
        Token::Punct(']'),
    ] = plain.as_slice()
        && name == "cfg_attr"
        && let Some(condition) = split_top_level_commas(inner).first()
        && availability_predicate(condition, 0) == Ok(Some(false))
    {
        return Some(Vec::new());
    }
    let mut literals = Vec::new();
    for (at, token) in plain.iter().enumerate() {
        if !matches!(token, Token::Word(name) if rust_ident_name(name) == "path") {
            continue;
        }
        let (Some(Token::Punct('=')), Some(Token::Literal), Some(Token::Punct(',' | ')'))) =
            (plain.get(at + 1), plain.get(at + 2), plain.get(at + 3))
        else {
            return None;
        };
        let literal = preservation_string_literal(attribute, tokens.get(at + 2)?.offset)?;
        literals.push(preservation_string_value(literal)?);
    }
    (!literals.is_empty()).then_some(literals)
}

/// Walks `cfg_attr(condition, introduced...)` argument tokens at a bounded
/// depth: an introduced attribute whose head is the word `path` before `=`
/// marks a conditional module path. Nested `cfg_attr` introductions are
/// followed (their conditions skipped) for the same fail-closed reason.
fn cfg_attr_arguments_introduce_path(arguments: &[Token], depth: usize) -> bool {
    if depth > MAX_PREDICATE_NESTING {
        // Unreadable nesting could hide a `path` introduction: fail closed.
        return true;
    }
    for part in split_top_level_commas(arguments).into_iter().skip(1) {
        if introduced_attribute_is_path(part) {
            return true;
        }
        match part {
            [
                Token::Word(name),
                Token::Punct('('),
                inner @ ..,
                Token::Punct(')'),
            ] if name == "cfg_attr"
                && body_is_balanced(inner)
                && cfg_attr_arguments_introduce_path(inner, depth + 1) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// `path = "..."` / `path`, and the raw-identifier spellings `r#path = "..."` /
/// `r#path`. The ASCII lexer splits `r#path` into `r`, `#`, `path`.
fn introduced_attribute_is_path(part: &[Token]) -> bool {
    match part {
        [Token::Word(name), Token::Punct('='), ..] | [Token::Word(name)] => {
            rust_ident_name(name) == "path"
        }
        [
            Token::Word(raw),
            Token::Punct('#'),
            Token::Word(name),
            Token::Punct('='),
            ..,
        ]
        | [Token::Word(raw), Token::Punct('#'), Token::Word(name)]
            if raw == "r" =>
        {
            rust_ident_name(name) == "path"
        }
        _ => false,
    }
}

/// Recognizes a directly introduced `cfg(...)` attribute inside `cfg_attr`
/// and classifies its predicate. Nested `cfg_attr` introductions are a
/// documented bound: they are not credited as test gates here.
fn classify_introduced_cfg_gate(tokens: &[Token]) -> Option<CfgTestRequirement> {
    match tokens {
        [
            Token::Word(path),
            Token::Punct('('),
            inner @ ..,
            Token::Punct(')'),
        ] if path == "cfg" && body_is_balanced(inner) => Some(classify_predicate(inner)),
        _ => None,
    }
}

/// Bounded envelope check for attributes the ASCII lexer cannot read:
/// true only when the attribute head is recognizably `cfg_attr`
/// (`#[cfg_attr(` or `#![cfg_attr(`, whitespace-insensitive). This is a
/// byte-prefix shape test, not a parse: it never needs to traverse the
/// non-ASCII argument bytes that defeated the lexer, and `cfg_attr`-prefixed
/// lookalike heads (`cfg_attrs`, `my_cfg_attr`) do not match.
fn unlexable_attribute_head_is_cfg_attr(attribute: &str) -> bool {
    let body = attribute.trim_start();
    let body = body.strip_prefix('#').unwrap_or(body);
    let body = body.strip_prefix('!').unwrap_or(body);
    let Some(body) = body.strip_prefix('[') else {
        return false;
    };
    let Some(rest) = body.trim_start().strip_prefix("cfg_attr") else {
        return false;
    };
    rest.trim_start().starts_with('(')
}

/// Conjunction: a definitely test-required branch dominates; an unknown
/// branch blocks optimism; a possible-test branch keeps the possibility.
fn conjunctive(left: CfgTestRequirement, right: CfgTestRequirement) -> CfgTestRequirement {
    if left == RequiresTest || right == RequiresTest {
        RequiresTest
    } else if left == Unknown || right == Unknown {
        Unknown
    } else if left == MayInclude || right == MayInclude {
        MayInclude
    } else {
        Independent
    }
}

/// Disjunction: only an all-requiring alternative requires test; an
/// all-independent alternative is provably independent; anything else may
/// include a test build.
fn disjunctive(left: CfgTestRequirement, right: CfgTestRequirement) -> CfgTestRequirement {
    if left == RequiresTest && right == RequiresTest {
        RequiresTest
    } else if left == Independent && right == Independent {
        Independent
    } else {
        MayInclude
    }
}

/// Splits a predicate's tokens at top-level commas. Literal tokens are
/// opaque, so commas inside strings never split terms.
fn split_top_level_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Punct('(') | Token::Punct('[') => depth = depth.saturating_add(1),
            Token::Punct(')') | Token::Punct(']') => depth = depth.saturating_sub(1),
            Token::Punct(',') if depth == 0 => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts
}

/// True when brackets and parentheses never go negative and close fully.
fn body_is_balanced(body: &[Token]) -> bool {
    let mut brackets = 0isize;
    let mut parens = 0isize;
    for token in body {
        match token {
            Token::Punct('[') => brackets += 1,
            Token::Punct(']') => {
                brackets -= 1;
                if brackets < 0 {
                    return false;
                }
            }
            Token::Punct('(') => parens += 1,
            Token::Punct(')') => {
                parens -= 1;
                if parens < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    brackets == 0 && parens == 0
}

/// Lexes attribute text into bounded tokens, skipping whitespace and
/// comments and treating string-like literals as opaque. Character/lifetime
/// quotes and non-ASCII or control bytes fail closed (`None`) so exotic
/// spellings classify as `Unknown` instead of guessing.
fn positioned_tokens(text: &str) -> Option<Vec<PositionedToken>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let start = index;
        let Some(&byte) = bytes.get(index) else {
            break;
        };
        let pushed = match byte {
            b' ' | b'\t' | b'\r' | b'\n' => {
                index += 1;
                None
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while bytes.get(index).is_some_and(|current| *current != b'\n') {
                    index += 1;
                }
                None
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = skip_block_comment(bytes, index)?;
                None
            }
            b'"' => {
                index = skip_regular_string(bytes, index)?;
                Some(Token::Literal)
            }
            b'\'' => {
                // Character vs lifetime quotes are ambiguous without a
                // parser; the cfg shapes this authority supports never
                // contain them, so fail closed.
                return None;
            }
            _ if byte == b'b' && bytes.get(index + 1) == Some(&b'"') => {
                index = skip_regular_string(bytes, index + 1)?;
                Some(Token::Literal)
            }
            _ if raw_string_start(bytes, index).is_some() => {
                let (quote_index, hashes) = raw_string_start(bytes, index).unwrap_or((index, 0));
                index = skip_raw_string(bytes, quote_index, hashes)?;
                Some(Token::Literal)
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' => {
                let mut end = index;
                while bytes
                    .get(end)
                    .is_some_and(|current| current.is_ascii_alphanumeric() || *current == b'_')
                {
                    end += 1;
                }
                let word = text.get(index..end)?;
                index = end;
                Some(Token::Word(word.to_string()))
            }
            _ if byte.is_ascii_digit() => {
                let mut end = index;
                while bytes.get(end).is_some_and(|current| {
                    current.is_ascii_alphanumeric() || *current == b'_' || *current == b'.'
                }) {
                    end += 1;
                }
                index = end;
                Some(Token::Literal)
            }
            // Remaining ASCII graphics (code punctuation around the attribute
            // on a source line, e.g. `{`) become inert punctuation; the
            // structural classifiers only match exact cfg shapes.
            _ if byte.is_ascii_graphic() => {
                index += 1;
                Some(Token::Punct(byte as char))
            }
            // Any other byte (multi-byte UTF-8, control bytes) fails closed.
            _ => return None,
        };
        if let Some(token) = pushed {
            tokens.push(PositionedToken {
                offset: start,
                token,
            });
        }
    }
    Some(tokens)
}

/// Find an outer attribute's end while ignoring brackets in comments and literals.
/// An ambiguous or unterminated attribute returns None so callers can defer.
pub(crate) fn outer_attribute_end(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    if !source.starts_with("#[") {
        return None;
    }
    let mut index = 2;
    let mut depth = 1usize;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while bytes.get(index).is_some_and(|byte| *byte != b'\n') {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = skip_block_comment(bytes, index)?
            }
            b'"' => index = skip_regular_string(bytes, index)?,
            b'\'' => return None,
            _ if raw_string_start(bytes, index).is_some() => {
                let (quote, hashes) = raw_string_start(bytes, index)?;
                index = skip_raw_string(bytes, quote, hashes)?;
            }
            b'[' => {
                depth = depth.checked_add(1)?;
                index += 1;
            }
            b']' => {
                depth -= 1;
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// Returns the opening-quote offset and hash count when the bytes at `index`
/// start a raw string (`r"..."`, `r#"..."#`, `br##"..."##`), otherwise
/// `None`.
fn raw_string_start(bytes: &[u8], index: usize) -> Option<(usize, usize)> {
    let raw_index = match bytes.get(index) {
        Some(b'r') => index,
        Some(b'b') if bytes.get(index + 1) == Some(&b'r') => index + 1,
        _ => return None,
    };
    let mut hashes = 0usize;
    let mut cursor = raw_index + 1;
    while bytes.get(cursor) == Some(&b'#') {
        hashes += 1;
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'"') {
        Some((cursor, hashes))
    } else {
        None
    }
}

/// Returns the offset just past a `"..."` string whose opening quote is at
/// `index`. Escaped quotes do not close the string; EOF fails closed.
fn skip_regular_string(bytes: &[u8], index: usize) -> Option<usize> {
    let mut cursor = index.checked_add(1)?;
    while bytes.get(cursor).is_some() {
        match bytes.get(cursor) {
            Some(b'\\') => cursor = cursor.checked_add(2)?,
            Some(b'"') => return cursor.checked_add(1),
            Some(_) => cursor += 1,
            None => return None,
        }
    }
    None
}

/// Returns the offset just past a raw string whose opening quote is at
/// `index`, closed by `"` followed by exactly `hashes` `#` characters.
fn skip_raw_string(bytes: &[u8], index: usize, hashes: usize) -> Option<usize> {
    let mut cursor = index.checked_add(1)?;
    while bytes.get(cursor).is_some() {
        if bytes.get(cursor) == Some(&b'"') {
            let mut end = cursor.checked_add(1)?;
            let mut remaining = hashes;
            while remaining > 0 && bytes.get(end) == Some(&b'#') {
                end += 1;
                remaining -= 1;
            }
            if remaining == 0 {
                return Some(end);
            }
        }
        cursor += 1;
    }
    None
}

/// Returns the offset just past a (possibly nested) block comment starting
/// with `/*` at `index`. Unterminated comments fail closed.
fn skip_block_comment(bytes: &[u8], index: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut cursor = index.checked_add(2)?;
    while bytes.get(cursor).is_some() {
        if bytes.get(cursor) == Some(&b'/') && bytes.get(cursor + 1) == Some(&b'*') {
            depth += 1;
            cursor += 2;
        } else if bytes.get(cursor) == Some(&b'*') && bytes.get(cursor + 1) == Some(&b'/') {
            depth = depth.checked_sub(1)?;
            cursor += 2;
            if depth == 0 {
                return Some(cursor);
            }
        } else {
            cursor += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests;
