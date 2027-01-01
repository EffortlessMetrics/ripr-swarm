//! Changed attributes that can change behavior and seed no probe (#21700).
//!
//! The probe loop skips attribute lines, so editing `#[error("..")]`,
//! `#[serde(rename = "..")]`, `#[arg(long = "..")]`, a `derive` list or a
//! `cfg` predicate read as "no changed line is behavior ripr checks". ripr
//! cannot judge what an attribute makes the compiler or a macro generate, so
//! such an edit is disclosed as unjudged. Only the closed set in
//! [`inert_meta`] is treated as no behavior.
//!
//! An attribute counts when it, or the first line of what it is on, sits on a
//! changed line and the other side of the diff has no equal attribute on the
//! same holder, so reformatting, reordering a `derive` list and moving an item
//! report nothing. A holder is its item path; statements, expressions, match
//! arms and items that share a path (`cfg` twins) are also told apart by their
//! tokens, so a `cfg` moved between them is reported. Editing only the holder
//! reports nothing. Not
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
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

/// What tells one holder of attributes from another: the item path, then the
/// tokens that separate holders sharing that path (empty when the path is
/// enough).
type Holder = (String, String);

/// A holder, then the attribute's tokens.
type Key = (Holder, String);

/// One attribute as the source spells it, before anything costly is known.
struct Spelled {
    /// The attribute node, or the macro token tree that spells it.
    node: SyntaxNode,
    /// What the attribute is on; the token tree for a macro call's tokens.
    holder: SyntaxNode,
    first_line: usize,
    last_line: usize,
    /// First line of what the attribute is on, attributes aside.
    holder_line: Option<usize>,
    /// For a macro call's tokens, the tokens the attribute is written before.
    entry: Option<String>,
    tokens: Vec<String>,
}

impl Spelled {
    /// How the diff touches this attribute, if it does: one of its own lines,
    /// else the first line of its holder.
    fn touched(&self, changed: &BTreeSet<usize>) -> Option<Touch> {
        if let Some(line) = changed.range(self.first_line..=self.last_line).next() {
            return Some(Touch::Attribute(*line));
        }
        self.holder_line
            .filter(|line| changed.contains(line))
            .map(|_| Touch::Holder(self.first_line))
    }
}

/// The line to report for a touched attribute.
#[derive(Clone, Copy)]
enum Touch {
    /// A line of the attribute changed.
    Attribute(usize),
    /// Only its holder's line did, so the attribute counts when it moved.
    Holder(usize),
}

struct Parsed {
    tree: SourceFile,
    line_starts: Vec<usize>,
    std_markers: bool,
    attributes: Vec<Spelled>,
}

#[derive(Clone)]
struct EnclosingItem {
    holder: Holder,
    first_line: usize,
    last_line: usize,
}

struct Occurrence {
    key: Key,
    name: String,
    touch: Option<Touch>,
    /// Spelled in a macro call's tokens, whose holders cannot be enumerated.
    in_macro: bool,
    test_gated: bool,
    /// The nearest enclosing item.
    item: Option<EnclosingItem>,
}

#[derive(Default)]
struct Side {
    occurrences: Vec<Occurrence>,
    /// Every item path, with how many items have it and whether all of them
    /// are test code.
    items: BTreeMap<String, (usize, bool)>,
    /// Every holder of the kinds that carry an attribute on either side,
    /// attributed or not.
    holders: BTreeSet<Holder>,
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
    let new = parse_side(new_source);
    let old = parse_side(old_source);
    // Most edits touch no attribute: stop before walking any item.
    let touched = |side: &Parsed, changed: &BTreeSet<usize>| {
        side.attributes
            .iter()
            .any(|attribute| attribute.touched(changed).is_some())
    };
    if !touched(&new, added) && !touched(&old, removed) {
        return Vec::new();
    }
    // Paths that more than one node has on either side.
    let mut ambiguous = shared_paths(&new.tree);
    ambiguous.extend(shared_paths(&old.tree));
    let mut kinds = Vec::new();
    for attribute in new.attributes.iter().chain(&old.attributes) {
        let enclosing = attribute.holder.ancestors().find(is_item);
        for kind in [Some(&attribute.holder), enclosing.as_ref()]
            .into_iter()
            .flatten()
            .map(SyntaxNode::kind)
        {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    let new = read_side(new, new_source, added, &ambiguous, &kinds);
    let old = read_side(old, old_source, removed, &ambiguous, &kinds);
    let mut found = surplus(&new, &old, added, false);
    // An edited attribute is surplus on both sides; report it once.
    let edited = found
        .iter()
        .map(|(path, attribute)| (path.clone(), attribute.name.clone()))
        .collect::<BTreeSet<_>>();
    found.extend(
        surplus(&old, &new, removed, true)
            .into_iter()
            .filter(|(path, attribute)| !edited.contains(&(path.clone(), attribute.name.clone()))),
    );
    found.into_iter().map(|(_, attribute)| attribute).collect()
}

/// Touched attributes of `side` that `other` has no counterpart for, each with
/// its item path. Equal holders pair first. A holder the other side no longer
/// has was itself edited, so its attribute then pairs by path alone with one
/// from an edited holder there. An attribute whose own lines did not change
/// counts when it moved: the other side has its holder, or has the attribute
/// unpaired on a holder this side still has.
fn surplus(
    side: &Side,
    other: &Side,
    changed: &BTreeSet<usize>,
    removed: bool,
) -> Vec<(String, UnjudgedAttribute)> {
    let count = |of: &Side| {
        let mut counts = BTreeMap::<Key, usize>::new();
        for occurrence in &of.occurrences {
            *counts.entry(occurrence.key.clone()).or_default() += 1;
        }
        counts
    };
    let (mine, theirs) = (count(side), count(other));
    let spare_of = |from: &BTreeMap<Key, usize>, against: &BTreeMap<Key, usize>| {
        from.iter()
            .map(|(key, n)| {
                let spare = n.saturating_sub(against.get(key).copied().unwrap_or(0));
                (key.clone(), spare)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut left = spare_of(&mine, &theirs);
    let their_spare = spare_of(&theirs, &mine);
    // Unpaired attributes of edited holders on the other side, by path.
    let mut edited_holders = BTreeMap::<(&str, &str), usize>::new();
    for (key, spare) in &their_spare {
        if *spare > 0
            && !side.holders.contains(&key.0)
            && let Some(occurrence) = other
                .occurrences
                .iter()
                .find(|occurrence| occurrence.key == *key && !occurrence.in_macro)
        {
            *edited_holders
                .entry((occurrence.key.0.0.as_str(), occurrence.key.1.as_str()))
                .or_default() += spare;
        }
    }
    // Test code on both sides, by the item an occurrence is in.
    let stays_test = |occurrence: &Occurrence| {
        occurrence.item.as_ref().is_some_and(|item| {
            [side, other]
                .iter()
                .all(|of| of.items.get(&item.holder.0).is_none_or(|(_, gated)| *gated))
        })
    };
    // By spelling, where the other side still has an attribute that left a
    // holder: unpaired, on a holder both sides have. One outside test code
    // is preferred.
    let mut kept_elsewhere = BTreeMap::<&str, &Occurrence>::new();
    for occurrence in &other.occurrences {
        if !occurrence.in_macro
            && their_spare
                .get(&occurrence.key)
                .is_some_and(|spare| *spare > 0)
            && side.holders.contains(&occurrence.key.0)
        {
            let kept = kept_elsewhere
                .entry(occurrence.key.1.as_str())
                .or_insert(occurrence);
            if stays_test(kept) {
                *kept = occurrence;
            }
        }
    }
    // Untouched attributes take their counterparts first: they are never
    // reported, so a touched one pairs only with what is left over.
    let mut order = side.occurrences.iter().collect::<Vec<_>>();
    order.sort_by_key(|occurrence| occurrence.touch.is_some());
    let mut out = Vec::new();
    for occurrence in order {
        let Some(spare) = left.get_mut(&occurrence.key).filter(|spare| **spare > 0) else {
            continue;
        };
        if !occurrence.in_macro
            && !other.holders.contains(&occurrence.key.0)
            && let Some(pair) = edited_holders
                .get_mut(&(occurrence.key.0.0.as_str(), occurrence.key.1.as_str()))
                .filter(|pair| **pair > 0)
        {
            *pair -= 1;
            *spare -= 1;
            continue;
        }
        let path = &occurrence.key.0.0;
        // It moved only if the other side has this holder, or kept the
        // attribute on one this side still has.
        let (line, moved_to) = match occurrence.touch {
            Some(Touch::Attribute(line)) => (line, None),
            Some(Touch::Holder(line)) if other.holders.contains(&occurrence.key.0) => (line, None),
            Some(Touch::Holder(line)) => match kept_elsewhere.get(occurrence.key.1.as_str()) {
                Some(kept) => (line, Some(*kept)),
                None => continue,
            },
            None => continue,
        };
        match moved_to {
            // The holder it is on may be new or gone, so what matters is
            // whether the surviving one is test code on both sides.
            Some(kept) => {
                if occurrence.test_gated && stays_test(kept) {
                    continue;
                }
            }
            None => {
                if occurrence.test_gated && other.items.get(path).is_none_or(|(_, gated)| *gated) {
                    continue;
                }
                if wholly_changed_item(side, other, changed, occurrence) {
                    continue;
                }
            }
        }
        *spare -= 1;
        out.push((
            path.clone(),
            UnjudgedAttribute {
                line,
                name: occurrence.name.clone(),
                removed,
            },
        ));
    }
    out.sort_by_key(|(_, attribute)| attribute.line);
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
/// the other side has no such item (or, among items sharing a path, fewer and
/// none like it) and every line of it is in the diff, save the
/// [`shared_line`]s. A renamed item keeps unchanged lines, so it does not qualify.
fn wholly_changed_item(
    side: &Side,
    other: &Side,
    changed: &BTreeSet<usize>,
    occurrence: &Occurrence,
) -> bool {
    let Some(item) = &occurrence.item else {
        return false;
    };
    let path = &item.holder.0;
    let count = |of: &Side| of.items.get(path).map_or(0, |(count, _)| *count);
    let absent =
        count(other) == 0 || (count(side) > count(other) && !other.holders.contains(&item.holder));
    absent
        && (item.first_line..=item.last_line).all(|line| {
            changed.contains(&line)
                || side
                    .lines
                    .get(line - 1)
                    .is_none_or(|text| shared_line(text))
        })
}

fn line_of(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|start| *start <= offset)
}

fn is_item(node: &SyntaxNode) -> bool {
    ast::Item::can_cast(node.kind())
}

fn parse_side(source: &str) -> Parsed {
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect::<Vec<_>>();
    let std_markers = !rebinds_clone_or_copy(&tree);
    let mut attributes = Vec::new();
    for node in tree.syntax().descendants() {
        let found = attributes_at(&node);
        if found.is_empty()
            || node
                .ancestors()
                .any(|a| ast::MacroRules::can_cast(a.kind()))
        {
            continue;
        }
        for (first, last, tokens, entry) in found {
            if inert(&tokens, std_markers) {
                continue;
            }
            // The item the attribute is on, or the macro call whose tokens
            // hold it.
            let mut holder = node.clone();
            let mut holder_offset = None;
            let mut entry_text = None;
            if ast::Attr::can_cast(node.kind()) {
                holder = node.parent().unwrap_or_else(|| node.clone());
                if matches!(
                    holder.kind(),
                    SyntaxKind::ITEM_LIST | SyntaxKind::ASSOC_ITEM_LIST
                ) {
                    holder = holder.parent().unwrap_or(holder);
                }
                if !meta_of(&tokens).1 {
                    holder_offset = holder
                        .descendants_with_tokens()
                        .filter_map(NodeOrToken::into_token)
                        .find(|token| {
                            !token.kind().is_trivia()
                                && !token
                                    .parent_ancestors()
                                    .any(|a| ast::Attr::can_cast(a.kind()))
                        })
                        .map(|token| usize::from(token.text_range().start()));
                }
            } else if let Some((offset, text)) = entry {
                holder_offset = Some(offset);
                entry_text = Some(text);
            }
            attributes.push(Spelled {
                node: node.clone(),
                holder,
                first_line: line_of(&line_starts, first),
                last_line: line_of(&line_starts, last),
                holder_line: holder_offset.map(|offset| line_of(&line_starts, offset)),
                entry: entry_text,
                tokens,
            });
        }
    }
    Parsed {
        tree,
        line_starts,
        std_markers,
        attributes,
    }
}

/// Paths that more than one node of `tree` has.
fn shared_paths(tree: &SourceFile) -> BTreeSet<String> {
    let mut counts = BTreeMap::<String, usize>::new();
    for node in tree.syntax().descendants() {
        if segment(&node).is_some() {
            *counts.entry(item_path(&node)).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(path, n)| (n > 1).then_some(path))
        .collect()
}

/// The [`Holder`] of `node`. A named item, variant, field or parameter is told
/// by its path; anything else, and any that shares its path, also by its
/// tokens without attributes. Under items that share a path, their attributes
/// and headers tell the two apart too.
fn holder_of(node: &SyntaxNode, ambiguous: &BTreeSet<String>) -> Holder {
    let path = item_path(node);
    let mut apart = Vec::new();
    for above in node.ancestors().skip(1).filter(is_item) {
        if ambiguous.contains(&item_path(&above)) {
            apart.extend(
                above
                    .descendants_with_tokens()
                    .filter_map(NodeOrToken::into_token)
                    .filter(|token| !token.kind().is_trivia())
                    .take_while(|token| token.kind() != SyntaxKind::L_CURLY)
                    .map(|token| token.text().to_string()),
            );
        }
    }
    let named = is_item(node)
        || matches!(
            node.kind(),
            SyntaxKind::VARIANT
                | SyntaxKind::RECORD_FIELD
                | SyntaxKind::TUPLE_FIELD
                | SyntaxKind::PARAM
        );
    if node.kind() != SyntaxKind::SOURCE_FILE && (!named || ambiguous.contains(&path)) {
        apart.extend(
            node.descendants_with_tokens()
                .filter_map(NodeOrToken::into_token)
                .filter(|token| {
                    !token.kind().is_trivia()
                        && !token
                            .parent_ancestors()
                            .any(|a| ast::Attr::can_cast(a.kind()))
                })
                .map(|token| token.text().to_string()),
        );
    }
    (path, apart.join(" "))
}

/// Which nodes are test code by their own or an enclosing node's attributes,
/// each worked out once.
#[derive(Default)]
struct Gates {
    known: HashMap<SyntaxNode, bool>,
}

impl Gates {
    fn gated(&mut self, node: &SyntaxNode) -> bool {
        let mut unknown = Vec::new();
        let mut gated = false;
        for ancestor in node.ancestors() {
            if let Some(known) = self.known.get(&ancestor) {
                gated = *known;
                break;
            }
            unknown.push(ancestor);
        }
        for node in unknown.into_iter().rev() {
            gated = gated || gates_itself(&node);
            self.known.insert(node, gated);
        }
        gated
    }
}

fn read_side(
    parsed: Parsed,
    source: &str,
    changed: &BTreeSet<usize>,
    ambiguous: &BTreeSet<String>,
    kinds: &[SyntaxKind],
) -> Side {
    let verification = verification_only_lines(source);
    let mut gates = Gates::default();
    let mut side = Side {
        lines: source.lines().map(str::to_string).collect(),
        ..Side::default()
    };
    for node in parsed.tree.syntax().descendants() {
        if is_item(&node) {
            // Items sharing a path (`cfg` twins) are test code only if all are.
            let gated = gates.gated(&node);
            let item = side.items.entry(item_path(&node)).or_insert((0, true));
            item.0 += 1;
            item.1 &= gated;
        }
        if kinds.contains(&node.kind()) && node.kind() != SyntaxKind::TOKEN_TREE {
            side.holders.insert(holder_of(&node, ambiguous));
        }
    }
    let line_starts = &parsed.line_starts;
    for attribute in &parsed.attributes {
        if verification.contains(&attribute.first_line) {
            continue;
        }
        let in_macro = !ast::Attr::can_cast(attribute.node.kind());
        let holder = match &attribute.entry {
            // The tokens after the attribute, not the whole macro call.
            Some(entry) => (item_path(&attribute.holder), entry.clone()),
            None => holder_of(&attribute.holder, ambiguous),
        };
        let item = attribute.holder.ancestors().find(is_item).map(|item| {
            let range = item.text_range();
            EnclosingItem {
                holder: holder_of(&item, ambiguous),
                first_line: line_of(line_starts, range.start().into()),
                last_line: line_of(line_starts, usize::from(range.end()).saturating_sub(1)),
            }
        });
        let test_gated = gates.gated(&attribute.holder);
        let touch = attribute.touched(changed);
        for (name, spelling) in entries(&attribute.tokens, parsed.std_markers) {
            side.occurrences.push(Occurrence {
                key: (holder.clone(), spelling),
                name,
                touch,
                in_macro,
                test_gated,
                item: item.clone(),
            });
        }
    }
    side
}

/// A spelled attribute: its first and last byte offset, its tokens and, for a
/// macro call's tokens, the offset and tokens of what it is written before.
type Found = (usize, usize, Vec<String>, Option<(usize, String)>);

/// The attributes `node` spells: itself when it is an attribute, or the
/// `#[..]` groups directly inside a macro call's token tree. Tokens are
/// without trivia or trailing commas.
fn attributes_at(node: &SyntaxNode) -> Vec<Found> {
    let span = |start: usize, end: usize| (start, end.saturating_sub(1));
    if ast::Attr::can_cast(node.kind()) {
        let range = node.text_range();
        let (first, last) = span(range.start().into(), range.end().into());
        return vec![(first, last, tokens_of(node), None)];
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
    // The `[..]` of an attribute starting at `at`, and the index past it.
    let group_at = |at: usize| {
        if children.get(at)?.kind() != SyntaxKind::POUND {
            return None;
        }
        let bang = children
            .get(at + 1)
            .is_some_and(|next| next.kind() == SyntaxKind::BANG);
        let end = at + 1 + usize::from(bang);
        let NodeOrToken::Node(group) = children.get(end)? else {
            return None;
        };
        (group.first_token()?.kind() == SyntaxKind::L_BRACK).then(|| (bang, group, end + 1))
    };
    for (at, child) in children.iter().enumerate() {
        let Some((bang, group, mut next)) = group_at(at) else {
            continue;
        };
        let mut tokens = vec!["#".to_string()];
        if bang {
            tokens.push("!".to_string());
        }
        tokens.extend(tokens_of(group));
        let (first, last) = span(
            child.text_range().start().into(),
            group.text_range().end().into(),
        );
        while let Some((_, _, past)) = group_at(next) {
            next = past;
        }
        // What follows, up to its `;`, `,` or braced body.
        let mut entry = Vec::new();
        let mut offset = None;
        let body = children.get(next..children.len().saturating_sub(1));
        for following in body.unwrap_or_default() {
            offset.get_or_insert(usize::from(following.text_range().start()));
            match following {
                NodeOrToken::Node(group) => {
                    entry.extend(tokens_of(group));
                    if group.first_token().map(|token| token.kind()) == Some(SyntaxKind::L_CURLY) {
                        break;
                    }
                }
                NodeOrToken::Token(token) => {
                    entry.push(token.text().to_string());
                    if matches!(token.kind(), SyntaxKind::SEMICOLON | SyntaxKind::COMMA) {
                        break;
                    }
                }
            }
        }
        out.push((
            first,
            last,
            tokens,
            offset.map(|offset| (offset, entry.join(" "))),
        ));
    }
    out
}

/// The tokens of `node` without trivia or trailing commas. A macro's token
/// tree lexes `::` as two `:`; they are joined, as elsewhere.
fn tokens_of(node: &SyntaxNode) -> Vec<String> {
    let mut tokens = Vec::<String>::new();
    let mut colon_end = None;
    for token in node
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
    {
        let text = token.text();
        let joins = text == ":" && colon_end == Some(token.text_range().start());
        colon_end = (text == ":" && !joins).then(|| token.text_range().end());
        if joins && let Some(last) = tokens.last_mut() {
            last.push(':');
            continue;
        }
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
                .find(|token| *token != "::")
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
    let segmented = meta.get(1).is_some_and(|token| token == "::");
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

/// The path a meta starts with.
fn path_of(meta: &[String]) -> String {
    let end = meta
        .iter()
        .position(|token| matches!(token.as_str(), "(" | "=" | "[" | "{"))
        .unwrap_or(meta.len());
    meta[..end].concat()
}

/// The comparable entries of one attribute: one per name in a `derive` list,
/// so reordering or splitting the list changes nothing; otherwise the whole
/// attribute.
fn entries(tokens: &[String], std_markers: bool) -> Vec<(String, String)> {
    let (meta, _) = meta_of(tokens);
    let mut name = path_of(meta);
    // `unsafe(no_mangle)` is the `no_mangle` attribute.
    if name == "unsafe"
        && let Some(wrapped) = arguments(meta).first()
    {
        name = path_of(wrapped);
    }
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

/// Whether `node`'s own attributes make it test code.
fn gates_itself(node: &SyntaxNode) -> bool {
    #[cfg(test)]
    tests::GATE_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let attributes = node
        .children()
        .filter_map(ast::Attr::cast)
        .map(|attribute| attribute.syntax().text().to_string())
        .collect::<Vec<_>>();
    !attributes.is_empty()
        && (attributes_require_test(&attributes)
            || attributes_define_test(attributes.iter().map(String::as_str)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// Nodes this thread has read the attributes of to find test code.
        pub(super) static GATE_CHECKS: Cell<usize> = const { Cell::new(0) };
    }

    /// The test-code walk is the part that grew with the square of the file:
    /// it does not run when the diff touches no attribute, and otherwise reads
    /// each node once.
    #[test]
    fn the_test_code_walk_reads_each_node_at_most_once() {
        let functions = (0..500)
            .map(|at| format!("pub fn f{at}() -> u32 {{ {at} }}\n"))
            .collect::<String>();
        let old = format!("#[repr(C)]\npub struct S;\n{functions}");
        let run = |new: &str, line: usize| {
            GATE_CHECKS.with(|checks| checks.set(0));
            let lines = BTreeSet::from([line]);
            let found = unjudged_attribute_edits(new, &old, &lines, &lines);
            (found.len(), GATE_CHECKS.with(Cell::get))
        };
        let body = old.replace("{ 7 }", "{ 8 }");
        assert_eq!(run(&body, 10), (0, 0));
        let (found, checks) = run(&old.replace("repr(C)", "repr(u8)"), 1);
        assert_eq!(found, 1);
        // On each side the walk reads the file and its 501 items, once each.
        // Without the memo every item walks up to the file again.
        assert_eq!(checks, 2 * 502);
    }
}
