//! Changed attributes that can change behavior and seed no probe (#21700).
//!
//! The probe loop skips attribute lines, so editing `#[error("..")]`,
//! `#[serde(rename = "..")]`, `#[arg(long = "..")]`, a `derive` list or a
//! `cfg` predicate read as "no changed line is behavior ripr checks". ripr
//! cannot judge what an attribute makes the compiler or a macro generate, so
//! such an edit is disclosed as unjudged. Only the closed set in
//! [`inert_meta`] is treated as no behavior.
//!
//! An attribute counts when it sits on a changed line and the other side of
//! the diff has no equal attribute on the same item, so reformatting,
//! reordering a `derive` list and moving an item report nothing. Not
//! reported: adding or removing the std `Clone` and `Copy` derives, which
//! write no output and change no result; attributes of an item the diff wholly adds or removes, of items
//! that are test code on both sides, inside `macro_rules!` (which has its own
//! finding) and on verification-only lines (which have their own disclosure).

use super::verification_erased::verification_only_lines;
use crate::analysis::facts::attributes_define_test;
use crate::analysis::facts::cfg_predicates::attributes_require_test;
use ra_ap_syntax::{
    AstNode, Edition, NodeOrToken, SourceFile, SyntaxKind, SyntaxNode,
    ast::{self, HasName},
};
use std::collections::{BTreeMap, BTreeSet};

/// One changed attribute ripr did not judge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnjudgedAttribute {
    /// New-side line for an added or edited attribute, old-side line for one
    /// the diff only removes.
    pub(crate) line: usize,
    /// The attribute's name, such as `error`, `serde` or `derive(Clone)`.
    pub(crate) name: String,
    pub(crate) removed: bool,
}

/// Where an attribute sits: the item path, then the attribute's tokens.
type Key = (String, String);

struct Occurrence {
    key: Key,
    name: String,
    first_line: usize,
    last_line: usize,
    test_gated: bool,
    /// Path and line span of the nearest enclosing item.
    item: Option<(String, usize, usize)>,
}

#[derive(Default)]
struct Side {
    occurrences: Vec<Occurrence>,
    /// Every item path, with whether it is test code.
    items: BTreeMap<String, bool>,
    lines: Vec<String>,
}

/// The changed attributes of one file. `added` and `removed` are the diff's
/// new-side and old-side line numbers.
pub(crate) fn unjudged_attribute_edits(
    new_source: &str,
    old_source: &str,
    added: &BTreeSet<usize>,
    removed: &BTreeSet<usize>,
) -> Vec<UnjudgedAttribute> {
    let new = read_side(new_source);
    let old = read_side(old_source);
    let mut found = surplus(&new, &old, added, false);
    // An edited attribute is surplus on both sides; report it once.
    let edited = found
        .iter()
        .map(|(key, attribute)| (key.0.clone(), attribute.name.clone()))
        .collect::<BTreeSet<_>>();
    found.extend(
        surplus(&old, &new, removed, true)
            .into_iter()
            .filter(|(key, attribute)| !edited.contains(&(key.0.clone(), attribute.name.clone()))),
    );
    found.into_iter().map(|(_, attribute)| attribute).collect()
}

/// Attributes on `changed` lines of `side` that `other` has fewer of.
fn surplus(
    side: &Side,
    other: &Side,
    changed: &BTreeSet<usize>,
    removed: bool,
) -> Vec<(Key, UnjudgedAttribute)> {
    let count = |of: &Side| {
        let mut counts = BTreeMap::<Key, usize>::new();
        for occurrence in &of.occurrences {
            *counts.entry(occurrence.key.clone()).or_default() += 1;
        }
        counts
    };
    let (mine, theirs) = (count(side), count(other));
    let mut left = mine
        .into_iter()
        .map(|(key, n)| {
            let spare = n.saturating_sub(theirs.get(&key).copied().unwrap_or(0));
            (key, spare)
        })
        .collect::<BTreeMap<_, _>>();
    let mut out = Vec::new();
    for occurrence in &side.occurrences {
        let Some(line) = changed
            .range(occurrence.first_line..=occurrence.last_line)
            .next()
            .copied()
        else {
            continue;
        };
        let Some(spare) = left.get_mut(&occurrence.key).filter(|spare| **spare > 0) else {
            continue;
        };
        if occurrence.test_gated && other.items.get(&occurrence.key.0).copied().unwrap_or(true) {
            continue;
        }
        if wholly_changed_item(side, other, changed, occurrence) {
            continue;
        }
        *spare -= 1;
        out.push((
            occurrence.key.clone(),
            UnjudgedAttribute {
                line,
                name: occurrence.name.clone(),
                removed,
            },
        ));
    }
    out
}

/// A line a diff can leave as context inside a wholly added or removed item,
/// because a neighbouring item spells it too: blanks, closers, comments and
/// one-line attributes (`#[derive(..)]` above two items).
fn shared_line(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("//")
        || (text.starts_with("#[") && text.ends_with(']'))
        || text.chars().all(|ch| "{}()[];, ".contains(ch))
}

/// Whether the attribute belongs to an item the diff adds (or removes) whole:
/// the other side has no such item and every line of it is in the diff, save
/// the [`shared_line`]s. A renamed item keeps unchanged lines, so it does not qualify.
fn wholly_changed_item(
    side: &Side,
    other: &Side,
    changed: &BTreeSet<usize>,
    occurrence: &Occurrence,
) -> bool {
    let Some((path, first, last)) = &occurrence.item else {
        return false;
    };
    !other.items.contains_key(path)
        && (*first..=*last).all(|line| {
            changed.contains(&line)
                || side
                    .lines
                    .get(line - 1)
                    .is_none_or(|text| shared_line(text))
        })
}

fn read_side(source: &str) -> Side {
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect::<Vec<_>>();
    let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
    let verification = verification_only_lines(source);
    let std_markers = !rebinds_clone_or_copy(&tree);
    let mut side = Side {
        lines: source.lines().map(str::to_string).collect(),
        ..Side::default()
    };
    for node in tree.syntax().descendants() {
        if ast::Item::can_cast(node.kind()) {
            // Items sharing a path (`cfg` twins) are test code only if all are.
            let gated = test_gated(&node);
            *side.items.entry(item_path(&node)).or_insert(gated) &= gated;
        }
        for (first, last, tokens) in attributes_at(&node) {
            if node
                .ancestors()
                .any(|a| ast::MacroRules::can_cast(a.kind()))
            {
                continue;
            }
            let (first_line, last_line) = (line_of(first), line_of(last));
            if verification.contains(&first_line) || inert(&tokens, std_markers) {
                continue;
            }
            // The item the attribute is on, or the macro call whose tokens
            // hold it.
            let holder = if ast::Attr::can_cast(node.kind()) {
                node.parent().unwrap_or_else(|| node.clone())
            } else {
                node.clone()
            };
            let path = item_path(&holder);
            let item = holder
                .ancestors()
                .find(|ancestor| ast::Item::can_cast(ancestor.kind()))
                .map(|item| {
                    let range = item.text_range();
                    (
                        item_path(&item),
                        line_of(usize::from(range.start())),
                        line_of(usize::from(range.end()).saturating_sub(1)),
                    )
                });
            let gated = test_gated(&holder);
            for (name, spelling) in entries(&tokens, std_markers) {
                side.occurrences.push(Occurrence {
                    key: (path.clone(), spelling),
                    name,
                    first_line,
                    last_line,
                    test_gated: gated,
                    item: item.clone(),
                });
            }
        }
    }
    side
}

/// The attributes `node` spells: itself when it is an attribute, or the
/// `#[..]` groups directly inside a macro call's token tree. Each is its first
/// and last byte offset and its tokens without trivia or trailing commas.
fn attributes_at(node: &SyntaxNode) -> Vec<(usize, usize, Vec<String>)> {
    let span = |start: usize, end: usize| (start, end.saturating_sub(1));
    if ast::Attr::can_cast(node.kind()) {
        let range = node.text_range();
        let (first, last) = span(range.start().into(), range.end().into());
        return vec![(first, last, tokens_of(node))];
    }
    let mut out = Vec::new();
    if node.kind() != SyntaxKind::TOKEN_TREE
        || node
            .ancestors()
            .any(|ancestor| ast::Attr::can_cast(ancestor.kind()))
    {
        return out;
    }
    let children = node
        .children_with_tokens()
        .filter(|child| !child.kind().is_trivia())
        .collect::<Vec<_>>();
    for (at, child) in children.iter().enumerate() {
        if child.kind() != SyntaxKind::POUND {
            continue;
        }
        let bang = children
            .get(at + 1)
            .is_some_and(|next| next.kind() == SyntaxKind::BANG);
        let Some(NodeOrToken::Node(group)) = children.get(at + 1 + usize::from(bang)) else {
            continue;
        };
        if group.first_token().map(|token| token.kind()) != Some(SyntaxKind::L_BRACK) {
            continue;
        }
        let mut tokens = vec!["#".to_string()];
        if bang {
            tokens.push("!".to_string());
        }
        tokens.extend(tokens_of(group));
        let (first, last) = span(
            child.text_range().start().into(),
            group.text_range().end().into(),
        );
        out.push((first, last, tokens));
    }
    out
}

fn tokens_of(node: &SyntaxNode) -> Vec<String> {
    let mut tokens = Vec::<String>::new();
    for token in node
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
    {
        let text = token.text();
        if matches!(text, ")" | "]" | "}") && tokens.last().is_some_and(|last| last == ",") {
            tokens.pop();
        }
        tokens.push(text.to_string());
    }
    tokens
}

/// The meta inside `#[..]` or `#![..]`, and whether it is an inner attribute.
fn meta_of(tokens: &[String]) -> (&[String], bool) {
    let inner = tokens.get(1).is_some_and(|token| token == "!");
    let start = if inner { 3 } else { 2 };
    let end = tokens.len().saturating_sub(1);
    (tokens.get(start..end).unwrap_or_default(), inner)
}

fn inert(tokens: &[String], std_markers: bool) -> bool {
    let (meta, inner) = meta_of(tokens);
    inert_meta(meta, inner, std_markers)
}

/// Whether `derived` is the std `Clone` or `Copy` derive. No other derive is
/// exempt: `Debug` writes `{:?}` output, and the comparison, hashing and
/// `Default` derives produce values a test can read.
fn clone_or_copy(derived: &[String]) -> bool {
    let path = derived.concat();
    matches!(
        path.trim_start_matches("::"),
        "Clone"
            | "Copy"
            | "std::clone::Clone"
            | "core::clone::Clone"
            | "std::marker::Copy"
            | "core::marker::Copy"
    )
}

/// Whether an import in the file could give `Clone` or `Copy` to a derive
/// macro outside std, so the names prove nothing.
fn rebinds_clone_or_copy(file: &SourceFile) -> bool {
    file.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|item| {
            let tokens = item
                .use_tree()
                .map(|tree| tokens_of(tree.syntax()))
                .unwrap_or_default();
            let std_rooted = tokens
                .iter()
                .find(|token| *token != ":")
                .is_some_and(|root| matches!(root.as_str(), "std" | "core"));
            !std_rooted
                && tokens
                    .iter()
                    .any(|token| token == "Clone" || token == "Copy")
        })
}

/// The closed set of attributes whose arguments no test can observe: docs,
/// lint levels, tool attributes and compiler hints. Everything else counts as
/// behavior, `repr`, `cfg`, `path`, `track_caller` and every derive helper
/// included.
fn inert_meta(meta: &[String], inner: bool, std_markers: bool) -> bool {
    let Some(name) = meta.first().map(String::as_str) else {
        return false;
    };
    let segmented = meta.get(1).is_some_and(|token| token == ":");
    if segmented {
        return matches!(
            name,
            "rustfmt" | "clippy" | "rustdoc" | "diagnostic" | "rust_analyzer"
        );
    }
    match name {
        "doc"
        | "allow"
        | "warn"
        | "deny"
        | "forbid"
        | "expect"
        | "must_use"
        | "deprecated"
        | "inline"
        | "cold"
        | "non_exhaustive"
        | "automatically_derived" => true,
        // Crate-level compiler switches.
        "no_std" | "no_main" | "feature" | "recursion_limit" => inner,
        // Inert only when everything it introduces is.
        "cfg_attr" => {
            let mut parts = arguments(meta).into_iter().skip(1).peekable();
            parts.peek().is_some() && parts.all(|part| inert_meta(part, inner, std_markers))
        }
        "derive" => {
            let derived = arguments(meta);
            std_markers && !derived.is_empty() && derived.into_iter().all(clone_or_copy)
        }
        _ => false,
    }
}

/// The comma-separated arguments of `name(a, b(c, d))`.
fn arguments(meta: &[String]) -> Vec<&[String]> {
    let Some(open) = meta.iter().position(|token| token == "(") else {
        return Vec::new();
    };
    let body = meta
        .get(open + 1..meta.len().saturating_sub(1))
        .unwrap_or_default();
    let mut depth = 0usize;
    let mut parts = Vec::new();
    let mut from = 0;
    for (at, token) in body.iter().enumerate() {
        match token.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                parts.push(&body[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    if from < body.len() {
        parts.push(&body[from..]);
    }
    parts
}

/// The comparable entries of one attribute: one per name in a `derive` list,
/// so reordering or splitting the list changes nothing; otherwise the whole
/// attribute.
fn entries(tokens: &[String], std_markers: bool) -> Vec<(String, String)> {
    let (meta, _) = meta_of(tokens);
    let path_end = meta
        .iter()
        .position(|token| matches!(token.as_str(), "(" | "=" | "[" | "{"))
        .unwrap_or(meta.len());
    let name = meta[..path_end].concat();
    if name == "derive" {
        return arguments(meta)
            .into_iter()
            .filter(|derived| !(std_markers && clone_or_copy(derived)))
            .map(|derived| {
                let entry = format!("derive({})", derived.concat());
                (entry.clone(), entry)
            })
            .collect();
    }
    vec![(name, tokens.join(" "))]
}

/// Names of the items, fields, variants, parameters and macro calls around
/// `node`, outermost first.
fn item_path(node: &SyntaxNode) -> String {
    let mut segments = node
        .ancestors()
        .filter_map(|ancestor| segment(&ancestor))
        .collect::<Vec<_>>();
    segments.reverse();
    segments.join("::")
}

fn segment(node: &SyntaxNode) -> Option<String> {
    let compact = |node: &SyntaxNode| tokens_of(node).join(" ");
    let named = |name: Option<ast::Name>| name.map(|name| name.text().to_string());
    let label = match node.kind() {
        SyntaxKind::FN => named(ast::Fn::cast(node.clone())?.name()),
        SyntaxKind::STRUCT => named(ast::Struct::cast(node.clone())?.name()),
        SyntaxKind::ENUM => named(ast::Enum::cast(node.clone())?.name()),
        SyntaxKind::UNION => named(ast::Union::cast(node.clone())?.name()),
        SyntaxKind::TRAIT => named(ast::Trait::cast(node.clone())?.name()),
        SyntaxKind::MODULE => named(ast::Module::cast(node.clone())?.name()),
        SyntaxKind::CONST => named(ast::Const::cast(node.clone())?.name()),
        SyntaxKind::STATIC => named(ast::Static::cast(node.clone())?.name()),
        SyntaxKind::TYPE_ALIAS => named(ast::TypeAlias::cast(node.clone())?.name()),
        SyntaxKind::VARIANT => named(ast::Variant::cast(node.clone())?.name()),
        SyntaxKind::RECORD_FIELD => named(ast::RecordField::cast(node.clone())?.name()),
        SyntaxKind::TUPLE_FIELD => Some(
            node.parent()?
                .children()
                .position(|sibling| sibling == *node)?
                .to_string(),
        ),
        SyntaxKind::IMPL => {
            let item = ast::Impl::cast(node.clone())?;
            Some(format!(
                "{} for {}",
                item.trait_()
                    .map(|ty| compact(ty.syntax()))
                    .unwrap_or_default(),
                item.self_ty()
                    .map(|ty| compact(ty.syntax()))
                    .unwrap_or_default(),
            ))
        }
        SyntaxKind::PARAM => ast::Param::cast(node.clone())?
            .pat()
            .map(|pattern| compact(pattern.syntax())),
        SyntaxKind::LET_STMT => ast::LetStmt::cast(node.clone())?
            .pat()
            .map(|pattern| compact(pattern.syntax())),
        SyntaxKind::MATCH_ARM => ast::MatchArm::cast(node.clone())?
            .pat()
            .map(|pattern| compact(pattern.syntax())),
        SyntaxKind::MACRO_CALL => ast::MacroCall::cast(node.clone())?
            .path()
            .map(|path| compact(path.syntax())),
        SyntaxKind::USE => ast::Use::cast(node.clone())?
            .use_tree()
            .map(|tree| compact(tree.syntax())),
        SyntaxKind::EXTERN_CRATE => Some(compact(&node.children().last()?)),
        _ => return None,
    };
    Some(format!("{:?} {}", node.kind(), label.unwrap_or_default()))
}

/// Whether `node` or an enclosing node is test code by its attributes.
fn test_gated(node: &SyntaxNode) -> bool {
    node.ancestors().any(|ancestor| {
        let attributes = ancestor
            .children()
            .filter_map(ast::Attr::cast)
            .map(|attribute| attribute.syntax().text().to_string())
            .collect::<Vec<_>>();
        !attributes.is_empty()
            && (attributes_require_test(&attributes)
                || attributes_define_test(attributes.iter().map(String::as_str)))
    })
}
