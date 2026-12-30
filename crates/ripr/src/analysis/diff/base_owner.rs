//! The verified base-side counterpart of a changed function (#14852, #14815).
//!
//! A diff pairs lines, not items. When two modules or impls swap their
//! functions, or `cfg` twins trade attributes, an unchanged
//! `pub fn ready() -> bool {` line pairs with the *other* function's header,
//! and the old body read at the origin-mapped span belongs to a different
//! item. A claim that compares a function's old and new body must first know
//! that the base-side function is the same item. This module answers that
//! once, for every such claim; it returns `None` whenever identity is not
//! established.
//!
//! An out-of-line module's identity and gates also live in another file:
//! the parent's `mod name;` declaration, its attributes (`#[path]`,
//! `#[cfg]`) and the items enclosing it. [`ModuleDeclarations`] reads every
//! such declaration once per run, so a diff that swaps `#[path]` targets or
//! a `cfg`-gated `mod real;` twin of a test-only `mod fake;` is seen from
//! the owner's file, as are gates outside a `mod` declaration (#14952) and
//! the function's own inner attributes (#15003).

use super::{ChangedFile, reconstruct_old_lines_with_origins};
use crate::analysis::consumed_source::ConsumedRustSources;
use crate::analysis::rust_index::is_test_file;
use crate::analysis::seam_cache::RepoModuleReadingCache;
use ra_ap_syntax::{
    AstNode, AstToken, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasName, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

mod stored_reading;

/// Stack of the workers that read declaring files in parallel; the same
/// headroom the probe-classification pool gets.
const DECLARING_READ_STACK_BYTES: usize = 16 * 1024 * 1024;

/// How many files outside the index are read for their gates (#15037).
const OMITTED_GATE_SOURCE_BUDGET: usize = 64;

/// A function whose base-side item is verified to be the same item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BaseOwner {
    /// The new-side function item's text, outer attributes and doc comments
    /// included, and its 1-based first line in the new file.
    pub(crate) new_text: String,
    pub(crate) new_first_line: usize,
    /// The base-side function item's text (same extent) and its 1-based
    /// first line in the reconstructed old file.
    pub(crate) old_text: String,
    pub(crate) old_first_line: usize,
    /// A `cfg` or `cfg_attr` that may compile the function out or change it,
    /// on either side: on the function, an inner attribute of its body
    /// (#15003), an enclosing item or the owner file (an inner attribute);
    /// or, read from [`ModuleDeclarations`] on the new side, on any
    /// out-of-line `mod` declaration named like a component of the owner
    /// file's path, on an item enclosing it or on its declaring file; on a
    /// `use` that names the owner or whose path names a module named like a
    /// component of its path (#14952, #15035); or any `#[path]` declaration
    /// or `include!` of an unreadable path in the workspace (whose target
    /// the path cannot name). It is also set when
    /// the owner file's module chain is not established by plain `mod`
    /// declarations: no out-of-line declaration names its module, an
    /// `include!` resolves to its file, or a `macro_rules!` of its package
    /// (or an exported one) may emit an out-of-line module (#14952). Which
    /// `use` items, `include!` paths and macros count is narrowed in
    /// [`ModuleDeclarations`]. Identity holds regardless; a claim decides
    /// whether a gated function may be credited.
    pub(crate) cfg_gated: bool,
    /// #16197: [`Self::cfg_gated`] holds for no other reason than an
    /// `include!` whose file its tokens do not spell. A claim that credits
    /// still refuses it; one that only withholds credit may look past it.
    pub(crate) gated_by_unread_include_alone: bool,
}

/// The base-side counterpart of the function `name` whose new-side summary
/// spans lines `start_line..=end_line` of `new_source`, read through
/// `changed`. `Some` only when:
///
/// - both the new file and the reconstructed old file parse cleanly;
/// - exactly one function named `name` encloses that span on the new side,
///   and no other function of that name shares its qualified path;
/// - the item's first and last lines are unchanged, and exactly one old
///   function spans the old lines between their counterparts;
/// - that old function has the same name and the same qualified path
///   (every enclosing module, impl, trait and function header compared as
///   text, generics, self type, trait and outer attributes included), and
///   is unique under that path in the old file;
/// - no added line falls on an enclosing item's header or on the function's
///   attributes or signature;
/// - `modules` saw no change to a declaration or gate of `owner_file`'s
///   chain (see [`ModuleDeclarations`]) and read every changed file.
///
/// Names compare with any `r#` prefix removed.
pub(crate) fn verified_base_owner(
    new_source: &str,
    owner_file: &Path,
    changed: &ChangedFile,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
) -> Option<BaseOwner> {
    let name = unraw(name);
    let new_parse = crate::analysis::syntax::parse_clean_source_file(new_source)?;
    let new_root = new_parse.tree().syntax().clone();
    let mut enclosing = named_functions(&new_root, name).filter(|function| {
        node_lines(new_source, function.syntax())
            .is_some_and(|(first, last)| first <= start_line && end_line <= last)
    });
    // Innermost last: a nested function of the same name is the owner.
    let new_fn = enclosing.next_back()?;
    let chain = owner_chain(owner_file, &new_fn);
    let names = owner_names(&new_fn, name);
    if modules.chain_changed(owner_file, &chain, &names, false) {
        return None;
    }
    let new_path = qualified_path(new_source, &new_fn)?;
    let bare = bare_path(new_source, &new_fn)?;
    if !unique_under(new_source, &new_root, name, &bare) {
        return None;
    }
    let (new_first, new_last) = node_lines(new_source, new_fn.syntax())?;

    // No added line on an enclosing header or on the function's attributes
    // and signature (everything before its body).
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|line| line.line).collect();
    let signature_end = new_fn
        .body()
        .map(|body| line_of(new_source, usize::from(body.syntax().text_range().start())))
        .unwrap_or(Some(new_last))?;
    if (new_first..=signature_end).any(|line| added.contains(&line)) {
        return None;
    }
    for (first, last) in header_line_ranges(new_source, &new_fn)? {
        if (first..=last).any(|line| added.contains(&line)) {
            return None;
        }
    }

    let old_lines = reconstruct_old_lines_with_origins(new_source, changed)?;
    let old_first = old_lines
        .iter()
        .position(|(origin, _)| *origin == Some(new_first))?
        + 1;
    let old_last = old_lines
        .iter()
        .position(|(origin, _)| *origin == Some(new_last))?
        + 1;
    let old_source = old_lines
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let old_parse = crate::analysis::syntax::parse_clean_source_file(&old_source)?;
    let old_root = old_parse.tree().syntax().clone();
    // Compare offsets with the two lines' extents: numbering the lines of
    // every function counted newlines from the file's start each time, for
    // every changed function of the file (#17226).
    let first_line = line_extent(&old_source, old_first)?;
    let last_line = line_extent(&old_source, old_last)?;
    let mut spanning = old_root
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            let range = function.syntax().text_range();
            first_line.contains(&usize::from(range.start()))
                && last_line.contains(&usize::from(range.end()))
        });
    let old_fn = spanning.next()?;
    if spanning.next().is_some()
        || old_fn
            .name()
            .is_none_or(|old_name| unraw(old_name.text()) != name)
        || qualified_path(&old_source, &old_fn)? != new_path
        || !unique_under(&old_source, &old_root, name, &bare)
    {
        return None;
    }
    let gated_beside_unread_include = cfg_gated(&new_fn)
        || cfg_gated(&old_fn)
        || modules.chain_gated_beside_unread_include(owner_file, &chain, &names)
        || !modules.declares(owner_file);
    Some(BaseOwner {
        new_text: node_text(new_source, new_fn.syntax())?.to_string(),
        new_first_line: new_first,
        old_text: node_text(&old_source, old_fn.syntax())?.to_string(),
        old_first_line: old_first,
        cfg_gated: gated_beside_unread_include || modules.unread_include,
        gated_by_unread_include_alone: modules.unread_include && !gated_beside_unread_include,
    })
}

/// #15104: whether a test may run some other function in place of the
/// new-side function `name` spanning `start_line..=end_line` of
/// `new_source`. This is the new-side half of [`verified_base_owner`]'s
/// gate decision, for a claim that reads only the new item (no base-side
/// body): `true` when a `cfg` or `cfg_attr` sits on the function, an
/// enclosing item or the file, when another function of that name shares
/// its attribute-free path (a `cfg` twin), when `modules` reports a gated
/// or changed declaration on the owner file's module chain, or when any of
/// that cannot be read (fail closed).
///
/// #17464: a `cfg` gate settled by the package's features does not swap the
/// owner. `may_be_enabled` (asked only for a gated owner or one with twins)
/// returns every feature a default `cargo test` may enable, or `None` when
/// that is not established. With it, the owner is kept when every `cfg` on
/// it, its enclosing items and its own inner attributes is provably on, and
/// every twin carries a `cfg` there that is provably off (see
/// [`crate::analysis::facts::cfg_predicates::attribute_availability_with_features_off`]):
/// the `cfg(not(feature = "x"))` twin of a `cfg(feature = "x")` function
/// when nothing may enable `x`. Any `cfg_attr`, `test`, target or custom
/// atom, or feature that may be on leaves the gate undecided (swapped).
pub(crate) fn owner_may_be_swapped(
    new_source: &str,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let lines = (start_line, end_line);
    swaps(
        new_source,
        owner_file,
        modules,
        name,
        lines,
        false,
        may_be_enabled,
    )
}

/// [`owner_may_be_swapped`] for an owner the diff adds (#22220). A plain
/// `mod item;` the diff also adds declares a file that no declaration of
/// that name reached before, so it swaps nothing for such an owner. Every
/// other touched declaration still counts.
pub(crate) fn added_owner_may_be_swapped(
    new_source: &str,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let lines = (start_line, end_line);
    swaps(
        new_source,
        owner_file,
        modules,
        name,
        lines,
        true,
        may_be_enabled,
    )
}

/// The decision of [`owner_may_be_swapped`], or with `owner_added` of
/// [`added_owner_may_be_swapped`].
fn swaps(
    new_source: &str,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    (start_line, end_line): (usize, usize),
    owner_added: bool,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let name = unraw(name);
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(new_source) else {
        return true;
    };
    let root = parse.tree().syntax().clone();
    // Innermost last, as in `verified_base_owner`.
    let Some(function) = named_functions(&root, name).rfind(|function| {
        node_lines(new_source, function.syntax())
            .is_some_and(|(first, last)| first <= start_line && end_line <= last)
    }) else {
        return true;
    };
    // The gates outside `mod` declarations (#14952) apply here as in
    // `verified_base_owner`; its declaration check
    // (`ModuleDeclarations::declares`) is not applied here (#15037).
    let chain = owner_chain(owner_file, &function);
    let names = owner_names(&function, name);
    if modules.chain_changed(owner_file, &chain, &names, owner_added)
        || modules.chain_gated(owner_file, &chain, &names)
    {
        return true;
    }
    let Some(bare) = bare_path(new_source, &function) else {
        return true;
    };
    if !cfg_gated(&function) && unique_under(new_source, &root, name, &bare) {
        return false;
    }
    let Some(enabled) = may_be_enabled() else {
        return true;
    };
    !gates_settle(function.syntax(), &enabled, true)
        || named_functions(&root, name)
            .filter(|twin| twin.syntax() != function.syntax())
            .filter(|twin| bare_path(new_source, twin).as_deref() == Some(bare.as_slice()))
            .any(|twin| !gates_settle(twin.syntax(), &enabled, false))
}

/// Whether `source` holds another function with the attribute-free path of
/// the innermost function `name` spanning these lines (#15198): the `cfg`
/// twin a test may run in its place, visible in the file itself. A header is
/// compared without path qualifiers, so `impl From<A> for B` and
/// `impl From<crate::A> for B` are twins. An unparsable source or no such
/// function answers false.
pub(crate) fn owner_has_same_path_twin(
    source: &str,
    name: &str,
    start_line: usize,
    end_line: usize,
) -> bool {
    let name = unraw(name);
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let root = parse.tree().syntax().clone();
    let path = |function: &ast::Fn| -> Option<Vec<String>> {
        let bare = bare_path(source, function)?;
        Some(
            bare.iter()
                .map(|header| without_qualifiers(header))
                .collect(),
        )
    };
    let Some(owner) = named_functions(&root, name).rfind(|function| {
        node_lines(source, function.syntax())
            .is_some_and(|(first, last)| first <= start_line && end_line <= last)
    }) else {
        return false;
    };
    let Some(owner_path) = path(&owner) else {
        return false;
    };
    named_functions(&root, name).any(|function| {
        function.syntax() != owner.syntax() && path(&function).as_ref() == Some(&owner_path)
    })
}

/// `text` with every `name::` qualifier dropped (`From<crate::A>` reads
/// `From<A>`).
fn without_qualifiers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("::") {
        out.push_str(
            rest[..at].trim_end_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_'),
        );
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// #17464: with `on` true, whether every `cfg` on the innermost function
/// `name` spanning `line` of `source`, its enclosing items and its own inner
/// attributes is provably on when only `enabled` features may be on (see
/// [`owner_may_be_swapped`]): the function is compiled into the default
/// test build, so no complementary `cfg` item takes its place. With `on`
/// false, whether one of them is provably off: the function is compiled
/// out, so it cannot compete with another of its name. An unparsable
/// source, no such function, a `cfg_attr` (for `on`) or a gate the features
/// do not settle answers false.
pub(crate) fn function_gates_provably(
    source: &str,
    name: &str,
    line: usize,
    enabled: &BTreeSet<String>,
    on: bool,
) -> bool {
    let name = unraw(name);
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let root = parse.tree().syntax().clone();
    named_functions(&root, name)
        .rfind(|function| {
            node_lines(source, function.syntax())
                .is_some_and(|(first, last)| first <= line && line <= last)
        })
        .is_some_and(|function| gates_settle(function.syntax(), enabled, on))
}

/// #20462: whether every `cfg` on the innermost function `name` spanning
/// `line` of `source` and on its enclosing items holds in the plain
/// `cargo test` build: under the package's default features (`defaults`), or
/// because only `possible` features may be on, as in
/// [`function_gates_provably`]. A gate that names `test` is read by the
/// second rule only: the library an integration test links is built without
/// it. A `cfg_attr`, an unparsable source or no such function answers false.
pub(crate) fn function_gates_hold_by_default(
    source: &str,
    name: &str,
    line: usize,
    possible: Option<&BTreeSet<String>>,
    defaults: Option<&BTreeSet<String>>,
) -> bool {
    use crate::analysis::facts;
    let name = unraw(name);
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let root = parse.tree().syntax().clone();
    let Some(function) = named_functions(&root, name).rfind(|function| {
        node_lines(source, function.syntax())
            .is_some_and(|(first, last)| first <= line && line <= last)
    }) else {
        return false;
    };
    let settling: Vec<String> = gate_attributes(function.syntax()).collect();
    // Owner-pin nesting treats any `cfg_attr` as gated, but [`gate_attributes`]
    // drops hint-only `cfg_attr` payloads. Those predicates still settle when
    // provably on (`test`) or off (`feature = "inherent"`) in the default build.
    let attributes = if settling.is_empty() {
        hint_only_cfg_attr_attributes(function.syntax()).collect()
    } else {
        settling
    };
    if attributes.is_empty() {
        return false;
    }
    attributes.into_iter().all(|attribute| {
        possible.is_some_and(|possible| {
            facts::cfg_predicates::attribute_availability_with_features_off(&attribute, possible)
                == Some(true)
        }) || facts::cfg_attr_hint_only_holds_by_default(&attribute, defaults)
            || !has_word(&attribute, "test")
                && facts::test_gate_is_default_enabled(&attribute, defaults)
    })
}

/// The text of every `cfg`/`cfg_attr` on `node`, its enclosing items and its
/// own inner attributes.
fn gate_attributes(node: &SyntaxNode) -> impl Iterator<Item = String> + '_ {
    node.ancestors()
        .chain(own_inner_attribute_holders(node))
        .filter_map(ast::AnyHasAttrs::cast)
        .flat_map(|owner| ast::HasAttrs::attrs(&owner).collect::<Vec<_>>())
        .filter(is_cfg_attr)
        .map(|attr| attr.syntax().text().to_string())
}

fn hint_only_cfg_attr_attributes(node: &SyntaxNode) -> impl Iterator<Item = String> + '_ {
    node.ancestors()
        .chain(own_inner_attribute_holders(node))
        .filter_map(ast::AnyHasAttrs::cast)
        .flat_map(|owner| ast::HasAttrs::attrs(&owner).collect::<Vec<_>>())
        .filter(|attr| {
            matches!(attr.meta(), Some(ast::Meta::CfgAttrMeta(_)))
                && cfg_attr_only_lints_or_docs(attr)
        })
        .map(|attr| attr.syntax().text().to_string())
}

/// #17464: with `want` true, whether every `cfg`/`cfg_attr` [`cfg_gated_node`]
/// reads for `node` is provably on when only `enabled` features may be on
/// (vacuously true without one); with `want` false, whether one of them is
/// provably off.
fn gates_settle(node: &SyntaxNode, enabled: &BTreeSet<String>, want: bool) -> bool {
    let mut values = gate_attributes(node).map(|attribute| {
        crate::analysis::facts::cfg_predicates::attribute_availability_with_features_off(
            &attribute, enabled,
        )
    });
    if want {
        values.all(|value| value == Some(true))
    } else {
        values.any(|value| value == Some(false))
    }
}

fn named_functions<'a>(
    root: &'a SyntaxNode,
    name: &'a str,
) -> impl DoubleEndedIterator<Item = ast::Fn> + 'a {
    root.descendants()
        .filter_map(ast::Fn::cast)
        .filter(move |function| {
            function
                .name()
                .is_some_and(|found| unraw(found.text()) == name)
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Whether exactly one function named `name` has the attribute-free path
/// `bare`. Attributes are left out so `cfg` twins (`#[cfg(test)] fn f` and
/// `#[cfg(not(test))] fn f`, or twin modules) count as twins: a test may run
/// either one.
fn unique_under(source: &str, root: &SyntaxNode, name: &str, bare: &[String]) -> bool {
    named_functions(root, name)
        .filter(|function| bare_path(source, function).as_deref() == Some(bare))
        .count()
        == 1
}

fn node_text<'a>(source: &'a str, node: &SyntaxNode) -> Option<&'a str> {
    let range = node.text_range();
    source.get(usize::from(range.start())..usize::from(range.end()))
}

fn line_of(source: &str, offset: usize) -> Option<usize> {
    #[cfg(test)]
    LINE_NUMBERINGS.with(|count| count.set(count.get() + 1));
    Some(1 + source.get(..offset)?.matches('\n').count())
}

/// The offsets [`line_of`] puts on the 1-based `line`: from its first byte to
/// its newline, or to the end of `source` on the last line. `None` when
/// `source` has no such line.
fn line_extent(source: &str, line: usize) -> Option<std::ops::RangeInclusive<usize>> {
    let mut start = 0;
    for _ in 1..line {
        start += source.get(start..)?.find('\n')? + 1;
    }
    let len = source.get(start..)?.find('\n');
    Some(start..=len.map_or(source.len(), |len| start + len))
}

/// 1-based first and last line of `node` in `source`.
fn node_lines(source: &str, node: &SyntaxNode) -> Option<(usize, usize)> {
    let range = node.text_range();
    Some((
        line_of(source, usize::from(range.start()))?,
        line_of(source, usize::from(range.end()))?,
    ))
}

fn is_list(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::ITEM_LIST
            | SyntaxKind::ASSOC_ITEM_LIST
            | SyntaxKind::EXTERN_ITEM_LIST
            | SyntaxKind::STMT_LIST
            | SyntaxKind::BLOCK_EXPR
    )
}

/// Every item enclosing `function`, innermost first, with the byte range of
/// its header: from the node start (outer attributes included) to its item
/// list or body.
fn enclosing_headers(function: &ast::Fn) -> Vec<(SyntaxNode, usize, usize)> {
    function
        .syntax()
        .ancestors()
        .skip(1)
        .take_while(|node| node.kind() != SyntaxKind::SOURCE_FILE)
        .filter(|node| !is_list(node.kind()))
        .map(|node| {
            let start = usize::from(node.text_range().start());
            let end = node
                .children()
                .find(|child| is_list(child.kind()))
                .map_or(node.text_range().end(), |child| child.text_range().start());
            (node, start, usize::from(end))
        })
        .collect()
}

/// The whitespace-collapsed header of every enclosing item plus the
/// function's own name: module chain, impl self type and trait (with
/// generics and outer attributes), trait and outer function headers.
fn qualified_path(source: &str, function: &ast::Fn) -> Option<Vec<String>> {
    let mut path = Vec::new();
    for (node, start, end) in enclosing_headers(function) {
        let header = source.get(start..end)?;
        path.push(format!(
            "{:?} {}",
            node.kind(),
            header.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    path.push(format!("fn {}", unraw(function.name()?.text())));
    // The function's own outer attributes are part of its identity too.
    let attrs: Vec<String> = ast::HasAttrs::attrs(function)
        .map(|attr| {
            attr.syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    path.push(attrs.join(" "));
    Some(path)
}

/// [`qualified_path`] without any outer attribute or comment: each header
/// read from its first token after them.
fn bare_path(source: &str, function: &ast::Fn) -> Option<Vec<String>> {
    let mut path = Vec::new();
    for (node, _, end) in enclosing_headers(function) {
        let start = usize::from(bare_start(&node)?);
        let header = source.get(start..end.max(start))?;
        path.push(format!(
            "{:?} {}",
            node.kind(),
            header.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    path.push(format!("fn {}", unraw(function.name()?.text())));
    Some(path)
}

/// The offset of the first child of `node` that is not an attribute,
/// comment or whitespace.
fn bare_start(node: &SyntaxNode) -> Option<ra_ap_syntax::TextSize> {
    node.children_with_tokens()
        .find(|child| {
            !matches!(
                child.kind(),
                SyntaxKind::ATTR | SyntaxKind::COMMENT | SyntaxKind::WHITESPACE
            )
        })
        .map(|child| child.text_range().start())
}

/// 1-based line ranges of every enclosing item's header in `source`.
fn header_line_ranges(source: &str, function: &ast::Fn) -> Option<Vec<(usize, usize)>> {
    enclosing_headers(function)
        .into_iter()
        .map(|(_, start, end)| Some((line_of(source, start)?, line_of(source, end)?)))
        .collect()
}

/// Whether a `cfg` or `cfg_attr` attribute on the function, an inner
/// attribute of its body, an enclosing item or the file (an inner
/// attribute) may compile it out or change it.
fn cfg_gated(function: &ast::Fn) -> bool {
    cfg_gated_node(function.syntax())
}

fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Whether `source` still defines the qualified owner segment of a `gap:rust:`
/// id (`fee` or `m::fee`). `None` when `source` does not parse; callers treat
/// that as fail-closed for relocation (#20369).
pub(crate) fn rust_gap_qualified_owner_still_in_file_source(
    source: &str,
    owner_file: &Path,
    qualified_owner: &str,
) -> Option<bool> {
    let qualified_owner = unraw(qualified_owner);
    let name = qualified_owner
        .rsplit("::")
        .next()
        .unwrap_or(qualified_owner);
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let root = parse.tree().syntax().clone();
    Some(named_functions(&root, name).any(|function| {
        crate::analysis::language::rust_gap_qualified_owner_for_function(owner_file, &function)
            .as_deref()
            == Some(qualified_owner)
    }))
}

/// Every component of `file`'s path, extension removed: a superset of the
/// module names on its default declaration chain.
/// `owner_file`'s [`module_chain_names`] plus each inline module enclosing
/// `function`, which a gated glob may name like a file module (#15035).
fn owner_chain(owner_file: &Path, function: &ast::Fn) -> BTreeSet<String> {
    let mut chain = module_chain_names(owner_file);
    chain.extend(
        function
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .filter_map(|module| module.name())
            .map(|found| unraw(found.text()).to_string()),
    );
    chain
}

fn module_chain_names(file: &Path) -> BTreeSet<String> {
    file.iter()
        .filter_map(|component| component.to_str())
        .flat_map(|component| component.split(['/', '\\']))
        .map(|component| {
            component
                .strip_suffix(".rs")
                .unwrap_or(component)
                .to_string()
        })
        .filter(|component| !component.is_empty())
        .collect()
}

/// `file`'s path components (split on either separator), with the index of
/// its anchor directory: the last `src`, or with none the last `tests`,
/// `examples` or `benches`. `None` when no such directory is on the path.
fn anchored_components(file: &Path) -> Option<(Vec<String>, usize)> {
    let components: Vec<String> = file
        .iter()
        .filter_map(|component| component.to_str())
        .flat_map(|component| component.split(['/', '\\']))
        .filter(|component| !component.is_empty())
        .map(str::to_string)
        .collect();
    let anchor = components
        .iter()
        .rposition(|component| component == "src")
        .or_else(|| {
            components.iter().rposition(|component| {
                matches!(component.as_str(), "tests" | "examples" | "benches")
            })
        })?;
    Some((components, anchor))
}

/// The module path of `file` under its anchor directory (see
/// [`anchored_components`]): empty for a crate root, otherwise each
/// directory and the file stem, a final `mod` dropped; the crate-root
/// layout is in RIPR-SPEC-0001. `None` with no anchor directory.
fn module_path(file: &Path) -> Option<Vec<String>> {
    let (components, anchor) = anchored_components(file)?;
    let mut rest: Vec<String> = components
        .get(anchor + 1..)?
        .iter()
        .map(|component| {
            component
                .strip_suffix(".rs")
                .unwrap_or(component)
                .to_string()
        })
        .collect();
    let in_src = components
        .get(anchor)
        .is_some_and(|component| component == "src");
    // A target directory of its own: `src/bin`, or the anchor itself
    // outside `src`. `<dir>/x.rs` and `<dir>/x/main.rs` are roots;
    // `<dir>/x/a.rs` is module `a` of target `x`.
    // A library's `src/bin.rs` (`mod bin;`) is a module, not the `src/bin`
    // directory (#15035 round-7 review).
    let target_dir =
        !in_src || (rest.len() > 1 && rest.first().is_some_and(|component| component == "bin"));
    if in_src && target_dir {
        rest.drain(..1);
    }
    let root = match rest.as_slice() {
        [] => return None,
        [only] => target_dir || matches!(only.as_str(), "lib" | "main"),
        [_, second] => target_dir && second == "main",
        _ => false,
    };
    if root {
        return Some(Vec::new());
    }
    if target_dir && !matches!(rest.as_slice(), [_, second] if second == "mod") {
        rest.drain(..1);
    }
    if rest.last().is_some_and(|component| component == "mod") {
        rest.pop();
    }
    Some(rest)
}

/// The file stem of `file` when it sits below two `src` directories (a
/// crate root of a package nested under another `src`).
fn nested_root_stem(file: &Path) -> Option<String> {
    let (components, anchor) = anchored_components(file)?;
    components
        .get(..anchor)?
        .iter()
        .any(|component| component == "src")
        .then(|| file.file_stem()?.to_str().map(str::to_string))
        .flatten()
}

/// The package directory of `file`: the path components before its anchor
/// directory, joined with `/` (shared by every target of the package).
fn package_scope(file: &Path) -> Option<String> {
    let (components, anchor) = anchored_components(file)?;
    Some(components.get(..anchor)?.join("/"))
}

/// `file` as `/`-separated components with `.` dropped and `..` applied.
/// `None` when a `..` climbs above the path's first component, or the path
/// is absolute (a root, a drive or a `\\` prefix).
fn normalized_path(file: &Path) -> Option<Vec<String>> {
    let text = file.to_str()?;
    if text.starts_with(['/', '\\']) || text.contains(':') {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for component in text.split(['/', '\\']) {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts)
}

/// Where a `concat` shadow in `file` reaches: its package, or every package
/// when `source` mentions `macro_export` at all.
fn concat_scope(file: &Path, source: &str) -> MacroScope {
    concat_package(file, source.contains("macro_export"))
}

/// [`MacroScope::of`], but every package for a path with more than one
/// `src` component: `src/a/src/imp.rs` may be a module of the root package
/// (`mod src;` in `src/a.rs`), which a root macro reaches (#15035 round-10
/// review). A genuinely nested package then over-gates.
fn concat_package(file: &Path, exported: bool) -> MacroScope {
    let nested = file
        .components()
        .filter(|component| component.as_os_str() == "src")
        .nth(1)
        .is_some();
    if nested {
        MacroScope::Workspace
    } else {
        MacroScope::of(file, exported)
    }
}

/// Whether some scope in `a` reaches some scope in `b`.
fn scopes_meet(a: &BTreeSet<MacroScope>, b: &BTreeSet<MacroScope>) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (a.contains(&MacroScope::Workspace)
            || b.contains(&MacroScope::Workspace)
            || !a.is_disjoint(b))
}

/// Whether one normalized path is a component suffix of the other, so a
/// path read relative to another root still matches.
fn same_file(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && !b.is_empty() && (a.ends_with(b) || b.ends_with(a))
}

/// Where a module-emitting macro may emit modules (#14952 review R1): its
/// package, or any package when it is exported or has no package anchor.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MacroScope {
    Workspace,
    Package(String),
}

impl MacroScope {
    fn of(file: &Path, exported: bool) -> Self {
        match package_scope(file) {
            Some(package) if !exported => Self::Package(package),
            _ => Self::Workspace,
        }
    }
}

/// Whether some scope in `scopes` reaches `file`.
fn macro_scope_reaches(scopes: &BTreeSet<MacroScope>, file: &Path) -> bool {
    if scopes.contains(&MacroScope::Workspace) {
        return true;
    }
    match package_scope(file) {
        Some(package) => scopes.contains(&MacroScope::Package(package)),
        None => !scopes.is_empty(),
    }
}

/// What the workspace's out-of-line `mod` declarations, and the diff's
/// changes to them, say about every owner's module chain. Read once per run
/// by [`ModuleDeclarations::read`]; a run that never read them uses
/// [`ModuleDeclarations::unread`], under which every owner refuses.
///
/// File-to-module mapping is approximated by name: a declaration counts for
/// an owner when its name equals a component of the owner file's path. That
/// over-approximates the declaration chain, so among `mod` declarations it
/// can only gate or refuse more owners, never fewer. A `#[path]` declaration
/// breaks the name mapping, so its presence gates, and a change to one
/// refuses, every owner it may reach: the file its literal names (resolved
/// against the declaring file's directory, case-insensitively), any file
/// under that file's directory except a default crate root (`src/lib.rs`,
/// `src/main.rs`), and any file whose path spells the declaration's name.
/// A target that does not read as a literal on a top-level out-of-line
/// declaration (an inline module's `#[path]`, a `#[path]` declaration inside
/// an inline module, a non-literal value) reaches every owner
/// (#15104).
///
/// Gates outside `mod` declarations follow RIPR-SPEC-0001, "Base-owner cfg
/// gates" (#14952, #15035); a diff touching one, on either side, counts as
/// a change to what it gates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModuleDeclarations {
    /// Names of declarations with a `cfg`/`cfg_attr` on themselves, an
    /// enclosing item or their file; module names on a gated `use` path;
    /// file stems an unresolvable `include!` names.
    gated: BTreeSet<String>,
    /// Item names a gated `use` imports or renames to.
    gated_names: BTreeSet<String>,
    /// Normalized paths of files an `include!` names.
    gated_files: BTreeSet<Vec<String>>,
    /// Names of every out-of-line `mod` declaration.
    declared: BTreeSet<String>,
    /// Names of every module, inline or out-of-line.
    modules: BTreeSet<String>,
    /// Where some `macro_rules!` or `macro` body may emit a module.
    macro_scopes: BTreeSet<MacroScope>,
    /// Some declaration carries `#[path]` (directly or through `cfg_attr`).
    retargeted: bool,
    /// Some `include!` names a file that cannot be read from its tokens. It
    /// may compile any owner's file, so it reaches every owner.
    unread_include: bool,
    /// Module and item names a gated `use` rooted at a sysroot crate would
    /// gate, which count only when [`Self::sysroot_shadowed`].
    sysroot_gated: BTreeSet<String>,
    /// Some `extern crate .. as` renames a crate to a sysroot crate's name.
    sysroot_shadowed: bool,
    /// Files a `#[path]` literal on a read or changed declaration names,
    /// resolved against its declaring file's directory and normalized
    /// lexically (lowercase, so a case-insensitive file system cannot hide a
    /// match).
    retarget_targets: BTreeSet<PathBuf>,
    /// Names of `#[path]` declarations: a file whose path spells one may be
    /// the module that declaration replaced.
    retarget_names: BTreeSet<String>,
    /// A `#[path]` declaration's target could not be read as a literal.
    retarget_opaque: bool,
    /// Names of declarations the diff touched: an added or removed line on
    /// the declaration or its attributes, on the header of an inline module
    /// enclosing it, or on an inner attribute of its file.
    changed: BTreeSet<String>,
    /// Names that may have reached another module before the diff, read only
    /// for a chain that [`Self::changed`] touches: each one whose touched declaration is
    /// more than an added plain `mod name;`, the
    /// name of every module, inline or out-of-line, whose
    /// declaration the diff removes, and every word of a `use` it removes
    /// (#22220).
    changed_beyond_addition: BTreeSet<String>,
    /// The diff removes a line of a macro call at item position (`m!(item);`,
    /// `include!("old.rs");`), which may have supplied any module.
    removes_item_macro: bool,
    /// Item names a gated `use` the diff touched imports or renames to.
    changed_names: BTreeSet<String>,
    /// Normalized paths of files a touched `include!` names.
    changed_files: BTreeSet<Vec<String>>,
    /// Where a touched macro that may emit a module could emit it.
    changed_macro_scopes: BTreeSet<MacroScope>,
    /// The diff touched a `#[path]` declaration or an `include!` whose file
    /// cannot be read from its tokens.
    changed_retarget: bool,
    /// Module and item names a touched gated `use` rooted at a sysroot crate
    /// would gate, which count only when [`Self::sysroot_shadowed`].
    changed_sysroot: BTreeSet<String>,
    /// The diff touched an `extern crate .. as` naming a sysroot crate.
    changed_sysroot_shadow: bool,
    /// Where a read file defines or imports a macro named `concat`, which
    /// shadows the built-in wherever it is in scope (#15035 round-7 review):
    /// its package, or any package when the file exports macros.
    concat_shadowed: BTreeSet<MacroScope>,
    /// Where the diff touched such a definition.
    changed_concat_shadow: BTreeSet<MacroScope>,
    /// The packages of read `include!`s that trusted a bare `concat!`.
    bare_concat_include: BTreeSet<MacroScope>,
    /// The packages of such `include!`s the diff touched.
    changed_bare_concat_include: BTreeSet<MacroScope>,
    /// Some read `include!` trusted the literals of a `core::`/`std::`
    /// qualified `concat!`, which a crate renamed to a sysroot name may
    /// supply instead.
    qualified_concat_include: bool,
    /// The diff touched such an `include!`.
    changed_qualified_concat_include: bool,
    /// Some read file binds `core` or `std` itself (a `use` or `mod`).
    binds_sysroot: bool,
    /// The diff touched such a binding.
    changed_binds_sysroot: bool,
    /// A declaring source or a changed Rust file could not be read.
    unreadable: bool,
    /// The changed files before the diff.
    old_sources: OldSources,
    /// A path participated in more than one move or edit.
    ambiguous_rename: bool,
}

/// The changed production files before the diff. A path outside this map
/// still reads from the index.
pub(crate) type OldSources = BTreeMap<PathBuf, OldSource>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OldSource {
    Absent,
    /// The file existed but its contents are unavailable. Its module cannot
    /// be resolved, even when the other spelling of the module is present.
    Unread,
    Text(Arc<str>),
}

impl OldSource {
    pub(crate) fn existed(&self) -> bool {
        !matches!(self, Self::Absent)
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Absent | Self::Unread => None,
        }
    }
}

impl ModuleDeclarations {
    /// A reading under which every owner's chain counts as changed.
    pub(crate) fn unread() -> Self {
        Self {
            unreadable: true,
            ..Self::default()
        }
    }

    /// The changed files as they were (#5334); `None` when one could not be read.
    pub(crate) fn old_sources(&self) -> Option<&OldSources> {
        (!self.unreadable && !self.ambiguous_rename).then_some(&self.old_sources)
    }

    /// Put moved sources back where the old module tree read them (#22397).
    /// A pure rename has no changed lines, so only its indexed destination
    /// holds the text. For an edited rename the hunk was already undone there.
    pub(crate) fn with_renames(
        mut self,
        renames: &[(PathBuf, PathBuf)],
        indexed: impl Fn(&Path) -> Option<Arc<str>>,
    ) -> Self {
        let production =
            |file: &Path| file.extension().is_some_and(|ext| ext == "rs") && !is_test_file(file);
        let mut seen = BTreeSet::new();
        for (old, new) in renames {
            let was = production(old);
            let now = production(new);
            if !was && !now {
                continue;
            }
            if !seen.insert(old) || !seen.insert(new) {
                self.ambiguous_rename = true;
                break;
            }
            // `a.rs` and `a/mod.rs` hold the same module. Keep the spelling
            // used to find a changed owner in that module on both sides.
            let nested = |flat: &Path, dir: &Path| {
                dir.ends_with("mod.rs") && dir.parent() == Some(flat.with_extension("").as_path())
            };
            if was && now && (nested(old, new) || nested(new, old)) {
                continue;
            }
            // Remove the arriving binding from the old tree. Integration
            // tests stay at their current paths, as for other edits.
            let before = if now {
                let edited = self.old_sources.insert(new.clone(), OldSource::Absent);
                if !was {
                    continue;
                }
                edited.unwrap_or_else(|| indexed(new).map_or(OldSource::Unread, OldSource::Text))
            } else {
                OldSource::Unread
            };
            if self.old_sources.insert(old.clone(), before).is_some() {
                self.ambiguous_rename = true;
                break;
            }
        }
        self
    }

    /// A cheap lexical superset of the files in which [`OutsideGates`] can
    /// find a gate, so a caller need not parse every workspace file: with
    /// string literals and comments blanked (so a `;` in
    /// `#[cfg(feature = "x;y")]` or a comment cannot end the attribute,
    /// #15035 review F4), a `cfg` whose attribute runs into a `use` before
    /// the next `;` or `{`, or a `cfg` anywhere beside a `pub` or `pub(..)`
    /// `use`; a `cfg_if!` call; an `include!` (read on the blanked code too);
    /// an `extern` (a crate rename); or a
    /// `macro_rules!`/`macro` definition beside a `mod`, `include` or `path`
    /// token, beside both `cfg` and `use` (#15037), or beside a `concat` word
    /// (a macro that may shadow `concat!`). A file holding an out-of-line `mod` declaration is kept by the
    /// caller on its own.
    pub(crate) fn may_hold_outside_gate(source: &str) -> bool {
        let code = (source.contains("cfg") || source.contains("include"))
            .then(|| blank_literals_and_comments(source));
        let code = code.as_deref().unwrap_or_default();
        let cfg_if_call = has_word(code, "cfg_if");
        let gated_use = source.contains("cfg") && {
            let words_before = |offset: usize| code.get(..offset).unwrap_or_default().trim_end();
            code.split([';', '{']).any(cfg_runs_into_use)
                || word_offsets(code, "use").any(|offset| {
                    let before = words_before(offset);
                    // After any attribute: a `{` inside one (`#[doc =
                    // stringify!({})]`) splits the `cfg` from its `use`.
                    before.ends_with([')', ']']) || ends_with_word(before, "pub")
                })
        };
        // On the raw text and on the blanked code, so a comment between
        // `include` and its `!` (`include /* c */ !("real.rs")`, #15035
        // round-6 review) does not hide the call.
        let include = [source, code].into_iter().any(|text| {
            text.match_indices("include").any(|(start, word)| {
                text.get(start + word.len()..)
                    .unwrap_or_default()
                    .trim_start()
                    .starts_with('!')
            })
        });
        let macro_definition = (source.contains("macro_rules")
            || word_offsets(source, "macro").next().is_some())
            && (source.contains("mod")
                || source.contains("include")
                || source.contains("path")
                || (source.contains("cfg") && source.contains("use")));
        // A macro or import named `concat` shadows the built-in an
        // `include!` path may be spelled with (#15035 round-7 review); a
        // `#[macro_use] extern crate` is admitted by its `extern`.
        let concat_definition = has_word(source, "concat");
        // `core` or `std` bound by an item (`as core;`, `mod std`), not a
        // `core::` path.
        let sysroot_binding = ["core", "std"].into_iter().any(|name| {
            word_offsets(source, name).any(|offset| {
                !source
                    .get(offset + name.len()..)
                    .unwrap_or_default()
                    .trim_start()
                    .starts_with("::")
            })
        });
        gated_use
            || cfg_if_call
            || include
            || macro_definition
            || concat_definition
            || sysroot_binding
            || has_word(source, "extern")
    }

    /// Read each declaring file into its own partial reading. Every field is a
    /// set or a flag, merged by union or `||`, so the parts merge in any
    /// order to the same reading; they are still returned in input order.
    /// Files are read on a worker pool with the classification stack size
    /// (a parse and tree walk recurse over source nesting) when `parallel`
    /// and more than one file is given.
    /// A file whose reading `stored` holds is not parsed.
    fn read_declaring_parts(
        declaring: &[(&Path, &str)],
        parallel: bool,
        stored: Option<&RepoModuleReadingCache>,
    ) -> Vec<Self> {
        let read = |file: &Path, source: &str| match stored {
            Some(stored) => Self::read_declaring_file_stored(stored, file, source),
            None => Self::read_declaring_file(file, source),
        };
        if parallel && declaring.len() > 1 {
            let pool = rayon::ThreadPoolBuilder::new()
                .stack_size(DECLARING_READ_STACK_BYTES)
                .thread_name(|worker| format!("ripr-modread-{worker}"))
                .build();
            if let Ok(pool) = pool {
                use rayon::prelude::*;
                return pool.install(|| {
                    declaring
                        .par_iter()
                        .map(|(file, source)| read(file, source))
                        .collect()
                });
            }
        }
        declaring
            .iter()
            .map(|(file, source)| read(file, source))
            .collect()
    }

    /// The reading of one declaring file alone. It is a function of the
    /// file's path and text only, and every save reads every declaring file
    /// again, so a long-lived server keeps it by exact text and path
    /// (#13754).
    fn read_declaring_file(file: &Path, source: &str) -> Self {
        static KEPT: std::sync::LazyLock<
            crate::analysis::process_text_memo::ProcessTextMemo<PathBuf, ModuleDeclarations>,
        > = std::sync::LazyLock::new(Default::default);
        crate::analysis::process_text_memo::answer_through(
            crate::analysis::process_text_memo::enabled(&KEPT),
            source,
            &file.to_path_buf(),
            // The reading holds names and scopes the text spells.
            |_| source.len(),
            || Self::read_declaring_file_uncached(file, source),
        )
    }

    fn read_declaring_file_uncached(file: &Path, source: &str) -> Self {
        let mut reading = Self::default();
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            reading.unreadable = true;
            return reading;
        };
        let root = parse.tree().syntax().clone();
        // An inline module's `#[path]` moves its children's directory;
        // which files that reaches is not read, so it gates every owner.
        if inline_retargets(&root) {
            reading.retargeted = true;
            reading.retarget_opaque = true;
        }
        for module in root.descendants().filter_map(ast::Module::cast) {
            let Some(name) = module.name() else {
                reading.unreadable = true;
                continue;
            };
            let name = unraw(name.text()).to_string();
            reading.modules.insert(name.clone());
            if module.item_list().is_some() {
                continue;
            }
            reading.declared.insert(name.clone());
            if module_retargets(&module) {
                reading.retargeted = true;
                reading.note_retarget_targets(file, &module);
            }
            if cfg_gated_node(module.syntax()) {
                reading.gated.insert(name);
            }
        }
        let gates = OutsideGates::read(&root, file, |_| true);
        reading.macro_scopes.extend(gates.macro_scopes);
        reading.gated.extend(gates.modules);
        reading.gated_names.extend(gates.names);
        reading.gated_files.extend(gates.files);
        reading.sysroot_gated.extend(gates.sysroot);
        reading.unread_include |= gates.opaque_include;
        reading.sysroot_shadowed |= gates.shadows_sysroot;
        if gates.defines_concat {
            reading.concat_shadowed.insert(concat_scope(file, source));
        }
        if gates.bare_concat {
            reading
                .bare_concat_include
                .insert(concat_package(file, false));
        }
        reading.qualified_concat_include |= gates.qualified_concat;
        reading.binds_sysroot |= gates.binds_sysroot;
        reading
    }

    /// Fold the reading of one declaring file into this one.
    fn merge_declaring(&mut self, part: Self) {
        let Self {
            gated,
            gated_names,
            gated_files,
            declared,
            modules,
            macro_scopes,
            retargeted,
            unread_include,
            sysroot_gated,
            sysroot_shadowed,
            retarget_targets,
            retarget_names,
            retarget_opaque,
            changed,
            changed_beyond_addition,
            removes_item_macro,
            changed_names,
            changed_files,
            changed_macro_scopes,
            changed_retarget,
            changed_sysroot,
            changed_sysroot_shadow,
            concat_shadowed,
            changed_concat_shadow,
            bare_concat_include,
            changed_bare_concat_include,
            qualified_concat_include,
            changed_qualified_concat_include,
            binds_sysroot,
            changed_binds_sysroot,
            unreadable,
            // Only a changed file has an old side.
            old_sources: _,
            ambiguous_rename: _,
        } = part;
        self.gated.extend(gated);
        self.gated_names.extend(gated_names);
        self.gated_files.extend(gated_files);
        self.declared.extend(declared);
        self.modules.extend(modules);
        self.macro_scopes.extend(macro_scopes);
        self.retargeted |= retargeted;
        self.unread_include |= unread_include;
        self.sysroot_gated.extend(sysroot_gated);
        self.sysroot_shadowed |= sysroot_shadowed;
        self.retarget_targets.extend(retarget_targets);
        self.retarget_names.extend(retarget_names);
        self.retarget_opaque |= retarget_opaque;
        self.changed.extend(changed);
        self.changed_beyond_addition.extend(changed_beyond_addition);
        self.removes_item_macro |= removes_item_macro;
        self.changed_names.extend(changed_names);
        self.changed_files.extend(changed_files);
        self.changed_macro_scopes.extend(changed_macro_scopes);
        self.changed_retarget |= changed_retarget;
        self.changed_sysroot.extend(changed_sysroot);
        self.changed_sysroot_shadow |= changed_sysroot_shadow;
        self.concat_shadowed.extend(concat_shadowed);
        self.changed_concat_shadow.extend(changed_concat_shadow);
        self.bare_concat_include.extend(bare_concat_include);
        self.changed_bare_concat_include
            .extend(changed_bare_concat_include);
        self.qualified_concat_include |= qualified_concat_include;
        self.changed_qualified_concat_include |= changed_qualified_concat_include;
        self.binds_sysroot |= binds_sysroot;
        self.changed_binds_sysroot |= changed_binds_sysroot;
        self.unreadable |= unreadable;
    }

    /// Read `declaring_files` (each workspace file that may declare a module
    /// or hold a gate, as its path and new-side text; a superset is fine)
    /// and `changed_files` (each changed file with its new-side text, `None`
    /// when it is not available). A non-Rust changed file is skipped.
    pub(crate) fn read<'a>(
        declaring_files: impl IntoIterator<Item = (&'a Path, &'a str)>,
        changed_files: impl IntoIterator<Item = (&'a ChangedFile, Option<&'a str>)>,
    ) -> Self {
        Self::read_with_omitted(
            declaring_files,
            changed_files,
            &OmittedGateSources::default(),
        )
    }

    /// [`Self::read`], plus the gates of the package files the index left out
    /// (#15037). An omitted file only adds gates: its plain `mod`
    /// declarations establish no module chain, so reading it can refuse more
    /// owners than leaving it out, never fewer.
    pub(crate) fn read_with_omitted<'a>(
        declaring_files: impl IntoIterator<Item = (&'a Path, &'a str)>,
        changed_files: impl IntoIterator<Item = (&'a ChangedFile, Option<&'a str>)>,
        omitted: &OmittedGateSources,
    ) -> Self {
        Self::read_with(declaring_files, changed_files, omitted, true, None)
    }

    /// [`Self::read_with_omitted`], with the readings of unchanged files
    /// kept between runs in the cache of `workspace_root` (#11613).
    pub(crate) fn read_with_omitted_stored<'a>(
        declaring_files: impl IntoIterator<Item = (&'a Path, &'a str)>,
        changed_files: impl IntoIterator<Item = (&'a ChangedFile, Option<&'a str>)>,
        omitted: &OmittedGateSources,
        workspace_root: &Path,
    ) -> Self {
        let stored = RepoModuleReadingCache::at(workspace_root);
        Self::read_with(declaring_files, changed_files, omitted, true, Some(&stored))
    }

    /// [`Self::read_with_omitted`], with the declaring files read on a worker
    /// pool only when `parallel`, and from `stored` where it holds them. The
    /// reading is the same either way.
    fn read_with<'a>(
        declaring_files: impl IntoIterator<Item = (&'a Path, &'a str)>,
        changed_files: impl IntoIterator<Item = (&'a ChangedFile, Option<&'a str>)>,
        omitted: &OmittedGateSources,
        parallel: bool,
        stored: Option<&RepoModuleReadingCache>,
    ) -> Self {
        let declaring: Vec<(&Path, &str)> = declaring_files.into_iter().collect();
        let mut reading = Self::default();
        for part in Self::read_declaring_parts(&declaring, parallel, stored) {
            reading.merge_declaring(part);
        }
        let omitted_files: Vec<(&Path, &str)> = omitted
            .sources
            .iter()
            .map(|(path, text)| (path.as_path(), text.as_str()))
            .collect();
        for mut part in Self::read_declaring_parts(&omitted_files, parallel, stored) {
            part.declared.clear();
            part.modules.clear();
            reading.merge_declaring(part);
        }
        reading.unreadable |= omitted.incomplete;
        for (changed, new_source) in changed_files {
            if changed
                .path
                .extension()
                .is_none_or(|extension| extension != "rs")
            {
                continue;
            }
            if changed.added_lines.is_empty() && changed.removed_lines.is_empty() {
                continue;
            }
            let Some(new_source) = new_source else {
                reading.unreadable = true;
                continue;
            };
            let added: BTreeSet<usize> = changed.added_lines.iter().map(|line| line.line).collect();
            reading.note_touched(&changed.path, new_source, &added, DiffSide::Added);
            let old_source = super::reconstruct_old_source(new_source, changed);
            // The tests of a diff run against its old code as they are now.
            if !is_test_file(&changed.path) {
                reading.old_sources.insert(
                    changed.path.clone(),
                    match old_source.as_deref() {
                        None => OldSource::Unread,
                        Some("") => OldSource::Absent,
                        Some(text) => OldSource::Text(Arc::from(text)),
                    },
                );
            }
            if changed.removed_lines.is_empty() {
                continue;
            }
            let Some(old_source) = old_source else {
                reading.unreadable = true;
                continue;
            };
            let removed: BTreeSet<usize> =
                changed.removed_lines.iter().map(|line| line.line).collect();
            reading.note_touched(&changed.path, &old_source, &removed, DiffSide::Removed);
        }
        // With a user macro named `concat` anywhere, a bare `concat!` in an
        // `include!` may expand to any path, so such an `include!` reaches
        // every owner, as an opaque one does.
        // A shadow reaches only an `include!` of its own package, unless
        // its file exports macros (#15035 round-9: a `#[macro_use] extern
        // crate` in one member does not rebind `concat!` in another).
        // A `#[path]` may compile a shadow's file into another package, so
        // with any retarget every shadow reaches every package.
        let mut shadowed: BTreeSet<MacroScope> = reading
            .concat_shadowed
            .union(&reading.changed_concat_shadow)
            .cloned()
            .collect();
        if (reading.retargeted || reading.unread_include || reading.changed_retarget)
            && !shadowed.is_empty()
        {
            shadowed.insert(MacroScope::Workspace);
            if !reading.changed_concat_shadow.is_empty() {
                reading.changed_concat_shadow.insert(MacroScope::Workspace);
            }
        }
        if scopes_meet(&shadowed, &reading.bare_concat_include) {
            reading.retargeted = true;
            reading.retarget_opaque = true;
        }
        if scopes_meet(&shadowed, &reading.changed_bare_concat_include)
            || scopes_meet(&reading.changed_concat_shadow, &reading.bare_concat_include)
        {
            reading.changed_retarget = true;
            reading.retarget_opaque = true;
        }
        // A crate renamed to `core` or `std` may supply the qualified
        // `concat!` such an `include!` names.
        let renamed = reading.sysroot_shadowed
            || reading.changed_sysroot_shadow
            || reading.binds_sysroot
            || reading.changed_binds_sysroot;
        if renamed && reading.qualified_concat_include {
            reading.retargeted = true;
            reading.retarget_opaque = true;
        }
        if (renamed && reading.changed_qualified_concat_include)
            || ((reading.changed_sysroot_shadow || reading.changed_binds_sysroot)
                && reading.qualified_concat_include)
        {
            reading.changed_retarget = true;
            reading.retarget_opaque = true;
        }
        reading
    }

    /// Record what the diff removes that may have supplied a module without
    /// declaring it: `use legacy as item;`, `include!("old.rs");`.
    fn note_removed_suppliers(
        &mut self,
        root: &SyntaxNode,
        touches: impl Fn(usize, usize) -> bool,
    ) {
        for node in root.descendants() {
            let range = node.text_range();
            match node.kind() {
                SyntaxKind::USE | SyntaxKind::MACRO_CALL
                    if touches(usize::from(range.start()), usize::from(range.end())) => {}
                _ => continue,
            }
            if node.kind() == SyntaxKind::USE {
                self.changed_beyond_addition.extend(
                    node.text()
                        .to_string()
                        .split(|character: char| !character.is_alphanumeric() && character != '_')
                        .map(ToString::to_string),
                );
            } else if node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            }) {
                self.removes_item_macro = true;
            }
        }
    }

    /// Record every declaration of `source` (the text of `file`) that a line
    /// in `lines` touches. `source` is the new text for [`DiffSide::Added`]
    /// and the old text for [`DiffSide::Removed`].
    fn note_touched(&mut self, file: &Path, source: &str, lines: &BTreeSet<usize>, side: DiffSide) {
        if lines.is_empty() {
            return;
        }
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            self.unreadable = true;
            return;
        };
        let root = parse.tree().syntax().clone();
        // Line starts once, so each node's lines are a binary search rather
        // than a scan of the file (a large test module has many nodes).
        let newlines: Vec<usize> = source
            .match_indices('\n')
            .map(|(offset, _)| offset)
            .collect();
        let line_at = |offset: usize| -> Option<usize> {
            source.get(..offset)?;
            Some(1 + newlines.partition_point(|&newline| newline < offset))
        };
        let touches = |start: usize, end: usize| -> bool {
            match (line_at(start), line_at(end)) {
                (Some(first), Some(last)) => lines.range(first..=last).next().is_some(),
                _ => true,
            }
        };
        // An inner attribute of the file (`#![cfg(..)]`) gates every
        // declaration in it.
        let file_attrs_touched = ast::SourceFile::cast(root.clone()).is_some_and(|file| {
            ast::HasAttrs::attrs(&file)
                .filter(|attr| attr.excl_token().is_some())
                .any(|attr| {
                    let range = attr.syntax().text_range();
                    touches(usize::from(range.start()), usize::from(range.end()))
                })
        });
        if side == DiffSide::Removed {
            self.note_removed_suppliers(&root, touches);
        }
        for module in root.descendants().filter_map(ast::Module::cast) {
            let start = usize::from(module.syntax().text_range().start());
            let end = module
                .item_list()
                .map_or(module.syntax().text_range().end(), |list| {
                    list.syntax().text_range().start()
                });
            if !file_attrs_touched && !touches(start, usize::from(end)) {
                continue;
            }
            if module.item_list().is_some() && module_retargets(&module) {
                self.changed_retarget = true;
                self.retarget_opaque = true;
            }
            if side == DiffSide::Removed
                && let Some(name) = module.name()
            {
                self.changed_beyond_addition
                    .insert(unraw(name.text()).to_string());
            }
            // Under a touched inline header every declaration counts, so a
            // plain addition is the out-of-line declaration itself.
            let plain_addition = side == DiffSide::Added
                && !file_attrs_touched
                && module.item_list().is_none()
                && ast::HasAttrs::attrs(&module).next().is_none();
            // An out-of-line declaration itself, or every one an inline
            // module's header encloses.
            //
            // (Gates outside `mod` declarations are read below.)
            for declaration in std::iter::once(module.clone())
                .filter(|module| module.item_list().is_none())
                .chain(out_of_line_modules(module.syntax()))
            {
                if module_retargets(&declaration) {
                    self.changed_retarget = true;
                    self.note_retarget_targets(file, &declaration);
                }
                match declaration.name() {
                    Some(name) => {
                        let name = unraw(name.text()).to_string();
                        if !plain_addition {
                            self.changed_beyond_addition.insert(name.clone());
                        }
                        self.changed.insert(name);
                    }
                    None => self.unreadable = true,
                }
            }
        }
        // A gated `use`, an `include!` or a module-emitting macro the diff
        // touched, or one under an enclosing item whose attribute (outer, or
        // inner on its body) the diff touched: removing `#[cfg(..)]` from a
        // `mod api { pub use .. }` changes its unchanged re-export's gate
        // (#15035 round-7 review). Under a touched file attribute, every one.
        //
        // The items whose own attribute the diff touched are read once:
        // asking each node's ancestors for a touched attribute child walked
        // the file's top-level items for every node, quadratic in a file of
        // many items (#11738).
        let attr_touched_owners: std::collections::HashSet<SyntaxNode> = root
            .descendants()
            .filter(|node| {
                #[cfg(test)]
                ATTR_GATE_STEPS.with(|steps| steps.set(steps.get() + 1));
                node.kind() == SyntaxKind::ATTR
            })
            .filter(|attr| {
                let range = attr.text_range();
                touches(usize::from(range.start()), usize::from(range.end()))
            })
            .filter_map(|attr| attr.parent())
            .collect();
        let gates = OutsideGates::read(&root, file, |node| {
            let range = node.text_range();
            file_attrs_touched
                || touches(usize::from(range.start()), usize::from(range.end()))
                || (!attr_touched_owners.is_empty()
                    && node.ancestors().skip(1).any(|ancestor| {
                        #[cfg(test)]
                        ATTR_GATE_STEPS.with(|steps| steps.set(steps.get() + 1));
                        attr_touched_owners.contains(&ancestor)
                    }))
        });
        self.changed_beyond_addition
            .extend(gates.modules.iter().cloned());
        self.changed.extend(gates.modules);
        self.changed_names.extend(gates.names);
        self.changed_files.extend(gates.files);
        self.changed_macro_scopes.extend(gates.macro_scopes);
        self.changed_sysroot.extend(gates.sysroot);
        self.changed_retarget |= gates.opaque_include;
        self.retarget_opaque |= gates.opaque_include;
        self.changed_sysroot_shadow |= gates.shadows_sysroot;
        if gates.defines_concat {
            self.changed_concat_shadow
                .insert(concat_scope(file, source));
        }
        if gates.bare_concat {
            self.changed_bare_concat_include
                .insert(concat_package(file, false));
        }
        self.changed_qualified_concat_include |= gates.qualified_concat;
        self.changed_binds_sysroot |= gates.binds_sysroot;
    }

    /// Record the file each `#[path]` literal on `module` (declared in
    /// `declaring_file`) names, or that one could not be read.
    fn note_retarget_targets(&mut self, declaring_file: &Path, module: &ast::Module) {
        match module.name() {
            Some(name) => {
                self.retarget_names.insert(unraw(name.text()).to_string());
            }
            None => self.retarget_opaque = true,
        }
        // Inside an inline `mod outer { .. }` the target resolves under the
        // inline modules' directories (and a non-mod-rs file's stem), which
        // is not read here.
        let nested = module
            .syntax()
            .ancestors()
            .skip(1)
            .filter_map(ast::Module::cast)
            .any(|ancestor| ancestor.item_list().is_some());
        if nested {
            self.retarget_opaque = true;
            return;
        }
        let mut named = false;
        for attr in ast::HasAttrs::attrs(module) {
            if !matches!(attr_name(&attr).as_deref(), Some("path" | "cfg_attr")) {
                continue;
            }
            for literal in attr
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter_map(ast::String::cast)
            {
                match literal
                    .value()
                    .ok()
                    .and_then(|target| retarget_target(declaring_file, &target))
                {
                    Some(target) => {
                        named = true;
                        self.retarget_targets.insert(target);
                    }
                    None => self.retarget_opaque = true,
                }
            }
        }
        if !named {
            self.retarget_opaque = true;
        }
    }

    /// Whether a `#[path]` declaration may move, duplicate or replace
    /// `owner_file` (whose module chain names are `chain`): its target is the
    /// owner's file, the owner's file sits under the target's directory,
    /// where the target's own `mod` declarations resolve (a default crate
    /// root is never such a child module), or the owner's path spells the
    /// declaration's name, whose default file it replaced.
    fn retarget_reaches(&self, owner_file: &Path, chain: &BTreeSet<String>) -> bool {
        if self.retarget_opaque || self.unread_include || !self.retarget_names.is_disjoint(chain) {
            return true;
        }
        let Some(owner) = normalized(owner_file) else {
            return true;
        };
        let root = default_crate_root(owner_file);
        self.retarget_targets.iter().any(|target| {
            target.is_absolute() != owner.is_absolute()
                || *target == owner
                || (!root && target.parent().is_some_and(|dir| owner.starts_with(dir)))
        })
    }

    /// Whether the diff may have changed which module `chain` (the names on
    /// `owner_file`'s path) names, or how its declarations, its file, or a
    /// `use` naming one of the owner's `names` (see [`owner_names`]), are gated.
    /// For an owner the diff adds (`owner_added`), an added plain
    /// declaration is not such a change (#22220).
    fn chain_changed(
        &self,
        owner_file: &Path,
        chain: &BTreeSet<String>,
        names: &BTreeSet<String>,
        owner_added: bool,
    ) -> bool {
        let changed = !self.changed.is_disjoint(chain)
            && (!owner_added || !self.changed_beyond_addition.is_disjoint(chain));
        self.unreadable
            || (self.changed_retarget && self.retarget_reaches(owner_file, chain))
            || (self.changed_sysroot_shadow
                && (touches_chain(&self.sysroot_gated, chain, names)
                    || touches_chain(&self.changed_sysroot, chain, names)))
            || changed
            || (self.removes_item_macro && !self.changed.is_disjoint(chain))
            || !self.changed_names.is_disjoint(names)
            || self.sysroot_shadowed && touches_chain(&self.changed_sysroot, chain, names)
            || (macro_scope_reaches(&self.changed_macro_scopes, owner_file)
                && !self.crate_root(owner_file))
            || included(&self.changed_files, owner_file)
    }

    /// Whether a declaration on `chain`, `owner_file` itself, or a `use`
    /// naming one of the owner's `names`, may be compiled out or retargeted.
    fn chain_gated(
        &self,
        owner_file: &Path,
        chain: &BTreeSet<String>,
        names: &BTreeSet<String>,
    ) -> bool {
        self.unread_include || self.chain_gated_beside_unread_include(owner_file, chain, names)
    }

    /// [`Self::chain_gated`] for every reason but an unread `include!`.
    fn chain_gated_beside_unread_include(
        &self,
        owner_file: &Path,
        chain: &BTreeSet<String>,
        names: &BTreeSet<String>,
    ) -> bool {
        (self.retargeted && self.retarget_reaches(owner_file, chain))
            || !self.gated.is_disjoint(chain)
            || !self.gated_names.is_disjoint(names)
            || self.sysroot_shadowed && touches_chain(&self.sysroot_gated, chain, names)
            || included(&self.gated_files, owner_file)
    }

    /// Whether `file` is read as a crate root: [`module_path`] says so, and
    /// unless some module named `src` is declared, a root below another
    /// `src` directory (`src/tools/foo/src/lib.rs`, a workspace member) is
    /// one too; with one, it may be that module's child and is read as a
    /// module named by its stem (#15035 round-8 review).
    fn crate_root(&self, file: &Path) -> bool {
        module_path(file).is_some_and(|path| path.is_empty())
            && (nested_root_stem(file).is_none() || !self.modules.contains("src"))
    }

    /// Whether plain `mod` declarations establish `file`'s module chain: it
    /// is a crate root, or no macro of its package (or exported) may emit a
    /// module, an out-of-line declaration is named like its module, and
    /// some module is named like each directory above it. A file reached
    /// only through `include!` (or a macro) has no such declaration. Names
    /// approximate the chain, as in [`ModuleDeclarations::chain_gated`].
    pub(crate) fn declares(&self, file: &Path) -> bool {
        let Some(mut path) = module_path(file) else {
            return false;
        };
        if path.is_empty() && !self.crate_root(file) {
            path = nested_root_stem(file).into_iter().collect();
        }
        let Some((leaf, directories)) = path.split_last() else {
            return true;
        };
        !macro_scope_reaches(&self.macro_scopes, file)
            && self.declared.contains(leaf)
            && directories
                .iter()
                .all(|directory| self.modules.contains(directory))
    }
}

/// Whether `gated` holds one of the owner's `names` or a component of
/// `chain`.
fn touches_chain(
    gated: &BTreeSet<String>,
    chain: &BTreeSet<String>,
    names: &BTreeSet<String>,
) -> bool {
    !gated.is_disjoint(names) || !gated.is_disjoint(chain)
}

/// The names a `use` can swap the owner through: `name`, the names in each
/// enclosing `impl`'s self type and trait, and each enclosing `trait` and
/// inline module's name (#15035).
fn owner_names(function: &ast::Fn, name: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::from([name.to_string()]);
    for ancestor in function.syntax().ancestors().skip(1) {
        if let Some(block) = ast::Impl::cast(ancestor.clone()) {
            let types = block
                .self_ty()
                .map(|ty| ty.syntax().clone())
                .into_iter()
                .chain(block.trait_().map(|ty| ty.syntax().clone()));
            names.extend(types.flat_map(|ty| {
                ty.descendants()
                    .filter_map(ast::NameRef::cast)
                    .map(|found| unraw(found.text()).to_string())
                    .collect::<Vec<_>>()
            }));
        } else if let Some(definition) = ast::Trait::cast(ancestor.clone())
            && let Some(found) = definition.name()
        {
            names.insert(unraw(found.text()).to_string());
        } else if let Some(module) = ast::Module::cast(ancestor)
            && let Some(found) = module.name()
        {
            // An enclosing inline module, which a gated `use real_impl as
            // imp;` may alias like a file module (#15035 round-6 review).
            names.insert(unraw(found.text()).to_string());
        }
    }
    names
}

/// Whether some path in `files` names `owner_file`. An owner path that
/// cannot be normalized counts as named whenever any file is.
fn included(files: &BTreeSet<Vec<String>>, owner_file: &Path) -> bool {
    // Case-insensitively, as `#[path]` targets: a case-insensitive file
    // system may resolve another spelling to the owner file.
    let lower =
        |path: &[String]| -> Vec<String> { path.iter().map(|part| case_fold(part)).collect() };
    match normalized_path(owner_file) {
        Some(owner) => files
            .iter()
            .any(|file| same_file(&lower(file), &lower(&owner))),
        None => !files.is_empty(),
    }
}

/// `source` with the text of every comment and of every string, raw string
/// and character literal replaced by spaces (newlines kept), so a lexical
/// scan sees only code. An unterminated comment or literal blanks the rest
/// of the source.
fn blank_literals_and_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let at = |index: usize| bytes.get(index).copied();
    let mut code = bytes.to_vec();
    let mut blank = |from: usize, to: usize| {
        for byte in code.iter_mut().take(to).skip(from) {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let ident_before = |index: usize| {
        index
            .checked_sub(1)
            .and_then(at)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    let mut index = 0;
    while let Some(byte) = at(index) {
        let next = at(index + 1);
        let end = match (byte, next) {
            (b'/', Some(b'/')) => (index..bytes.len())
                .find(|&at_index| at(at_index) == Some(b'\n'))
                .unwrap_or(bytes.len()),
            (b'/', Some(b'*')) => {
                let mut depth = 0_usize;
                let mut cursor = index;
                loop {
                    match (at(cursor), at(cursor + 1)) {
                        (None, _) => break bytes.len(),
                        (Some(b'/'), Some(b'*')) => {
                            depth += 1;
                            cursor += 2;
                        }
                        (Some(b'*'), Some(b'/')) => {
                            depth = depth.saturating_sub(1);
                            cursor += 2;
                            if depth == 0 {
                                break cursor;
                            }
                        }
                        _ => cursor += 1,
                    }
                }
            }
            (b'"', _) => {
                let mut cursor = index + 1;
                loop {
                    match at(cursor) {
                        None => break bytes.len(),
                        Some(b'\\') => cursor += 2,
                        Some(b'"') => break cursor + 1,
                        Some(_) => cursor += 1,
                    }
                }
            }
            // `r"..."`, or the byte and C raw strings `br"..."` and
            // `cr"..."` (#15035 round-5 review).
            (b'r', Some(b'#' | b'"'))
                if !ident_before(index)
                    || (matches!(at(index.wrapping_sub(1)), Some(b'b' | b'c'))
                        && !ident_before(index.wrapping_sub(1))) =>
            {
                let hashes = (index + 1..bytes.len())
                    .take_while(|&cursor| at(cursor) == Some(b'#'))
                    .count();
                let open = index + 1 + hashes;
                if at(open) != Some(b'"') {
                    // A raw identifier (`r#name`).
                    index += 1;
                    continue;
                }
                let closing: Vec<u8> = std::iter::once(b'"')
                    .chain(std::iter::repeat_n(b'#', hashes))
                    .collect();
                bytes
                    .get(open + 1..)
                    .and_then(|rest| {
                        rest.windows(closing.len())
                            .position(|window| window == closing.as_slice())
                    })
                    .map_or(bytes.len(), |found| open + 1 + found + closing.len())
            }
            (b'\'', Some(b'\\')) => {
                match (index + 2..(index + 14).min(bytes.len()))
                    .find(|&cursor| cursor > index + 2 && at(cursor) == Some(b'\''))
                {
                    Some(close) => close + 1,
                    None => {
                        index += 1;
                        continue;
                    }
                }
            }
            (b'\'', Some(_)) => {
                let width = source
                    .get(index + 1..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(1, char::len_utf8);
                if at(index + 1 + width) == Some(b'\'') {
                    index + 2 + width
                } else {
                    // A lifetime or label.
                    index += 1;
                    continue;
                }
            }
            _ => {
                index += 1;
                continue;
            }
        };
        blank(index, end);
        index = end.max(index + 1);
    }
    String::from_utf8(code).unwrap_or_else(|_| source.to_string())
}

/// Whether some `cfg` in `segment` (blanked code holding no `;` or `{`) is
/// followed in it by the word `use`, in one linear pass (#15035).
fn cfg_runs_into_use(segment: &str) -> bool {
    let Some(first) = segment.find("cfg") else {
        return false;
    };
    segment.match_indices("use").any(|(start, _)| {
        let after = segment
            .get(start + 3..)
            .and_then(|tail| tail.chars().next());
        let head = segment.get(..start).unwrap_or_default();
        start >= first + 3
            && !after.is_some_and(is_ident_char)
            && (head.ends_with("cfg") || !head.chars().next_back().is_some_and(is_ident_char))
    })
}

/// Whether `text` holds `word` delimited by non-identifier characters.
fn has_word(text: &str, word: &str) -> bool {
    word_offsets(text, word).next().is_some()
}

fn is_ident_char(character: char) -> bool {
    crate::analysis::is_name_letter(character) || character == '_'
}

/// Byte offsets of every occurrence of `word` in `text` delimited by
/// non-identifier characters.
fn word_offsets<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(word)
        .map(|(start, _)| start)
        .filter(move |start| {
            let before = text.get(..*start).and_then(|head| head.chars().next_back());
            let after = text
                .get(*start + word.len()..)
                .and_then(|tail| tail.chars().next());
            !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
        })
}

/// Whether `text` ends with `word` preceded by a non-identifier character.
fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|head| !head.chars().next_back().is_some_and(is_ident_char))
}

/// What gates outside `mod` declarations say, read from the nodes of one
/// file that `select` keeps (#14952).
#[derive(Default)]
struct OutsideGates {
    /// Module names on a gated `use` path, and file stems an unresolvable
    /// `include!` names.
    modules: BTreeSet<String>,
    /// Item names a gated `use` imports or renames to.
    names: BTreeSet<String>,
    /// Normalized paths of files an `include!` names.
    files: BTreeSet<Vec<String>>,
    /// Where a macro body that may emit a module could emit it.
    macro_scopes: BTreeSet<MacroScope>,
    /// Module and item names a gated `use` rooted at a sysroot crate brings
    /// in, gates only when some crate is renamed to a sysroot name.
    sysroot: BTreeSet<String>,
    /// Some `include!` names a file its tokens do not spell.
    opaque_include: bool,
    /// Some `extern crate .. as` (or macro tokens spelling one) renames a
    /// crate to a sysroot crate's name (#15035 review F3).
    shadows_sysroot: bool,
    /// Some `include!` path was read from a bare `concat!` call.
    bare_concat: bool,
    /// Some `include!` path was read from a sysroot-qualified `concat!`.
    qualified_concat: bool,
    /// Some item binds `core` or `std` (see [`binds_sysroot_name`]).
    binds_sysroot: bool,
    /// Some `macro_rules! concat` or `macro concat` (an item, or macro
    /// tokens spelling one) defines a macro that shadows `concat!`.
    defines_concat: bool,
}

impl OutsideGates {
    fn read(root: &SyntaxNode, file: &Path, select: impl Fn(&SyntaxNode) -> bool) -> Self {
        let mut gates = Self::default();
        for node in root.descendants() {
            if let Some(item) = ast::Use::cast(node.clone()) {
                if use_gated(&item) && select(&node) {
                    gates.read_use(&item);
                }
            } else if let Some(call) = ast::MacroCall::cast(node.clone()) {
                if macro_named(&call, "include") && select(&node) {
                    gates.read_include(file, &call);
                } else if macro_named(&call, "cfg_if") && select(&node) {
                    gates.read_cfg_if(file, &call);
                }
            } else if let Some(rules) = ast::MacroRules::cast(node.clone()) {
                if select(&node) {
                    gates.read_macro_body(file, rules.token_tree(), macro_exported(&rules));
                }
            } else if let Some(definition) = ast::MacroDef::cast(node.clone())
                && select(&node)
            {
                let exported = definition.visibility().is_some();
                gates.read_macro_body(file, definition.body(), exported);
            }
        }
        gates.read_facades(root);
        // All three checks read the same ordered tokens from this invocation.
        let tokens: Vec<_> = root
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        gates.shadows_sysroot = renames_to_sysroot(&tokens, &select);
        gates.defines_concat = defines_concat_macro(root, &select, &tokens);
        gates.binds_sysroot = binds_sysroot_name(root, &select, &tokens);
        gates
    }

    fn merge(&mut self, other: Self) {
        let Self {
            modules,
            names,
            files,
            macro_scopes,
            sysroot,
            opaque_include,
            shadows_sysroot,
            bare_concat,
            qualified_concat,
            binds_sysroot,
            defines_concat,
        } = other;
        self.modules.extend(modules);
        self.names.extend(names);
        self.files.extend(files);
        self.macro_scopes.extend(macro_scopes);
        self.sysroot.extend(sysroot);
        self.opaque_include |= opaque_include;
        self.shadows_sysroot |= shadows_sysroot;
        self.bare_concat |= bare_concat;
        self.qualified_concat |= qualified_concat;
        self.binds_sysroot |= binds_sysroot;
        self.defines_concat |= defines_concat;
    }

    /// The items of every branch of a `cfg_if!` call (#15037). A branch's
    /// `#[cfg(..)]` gates each item in it, so a `use` there reads as one that
    /// carries the attribute itself, in a one-branch call as in a longer one,
    /// and an out-of-line `mod` as a gated declaration. The macro is matched
    /// by its last path segment: whatever `cfg_if` names, reading gates from
    /// a call of this shape can only refuse more owners. A call of another
    /// shape, or a branch that does not parse as items or statements, is an
    /// unread macro.
    fn read_cfg_if(&mut self, file: &Path, call: &ast::MacroCall) {
        let Some(bodies) = call.token_tree().and_then(|tree| cfg_if_bodies(&tree)) else {
            return;
        };
        for body in bodies {
            let Some(root) = parse_braced(&body.text().to_string()) else {
                continue;
            };
            let mut gates = Self::read(&root, file, |_| true);
            for item in root.descendants().filter_map(ast::Use::cast) {
                if item.syntax().parent().as_ref() == Some(&root) || item.visibility().is_some() {
                    gates.read_use(&item);
                }
            }
            gates.modules.extend(
                out_of_line_modules(&root)
                    .iter()
                    .filter_map(ast::Module::name)
                    .map(|name| unraw(name.text()).to_string()),
            );
            // The branch was read apart from the scope around the call,
            // where an item may shadow the sysroot crate a path starts with.
            if call.syntax().parent().is_none_or(|scope| {
                SYSROOT_CRATES.iter().any(|name| {
                    scope_may_bind(&scope, call.syntax(), name, false, |glob| {
                        glob.first().is_some_and(|root| is_sysroot(root))
                    })
                })
            }) {
                let sysroot = std::mem::take(&mut gates.sysroot);
                gates.names.extend(sysroot.iter().cloned());
                gates.modules.extend(sysroot);
            }
            self.merge(gates);
        }
    }

    /// The gates a macro body's transcribers spell (#15037), and whether it
    /// may emit a module. Read where the macro is defined, as
    /// [`Self::macro_scopes`] is: an invocation may sit in a file this
    /// reading does not hold, or go through a renamed import, so a macro
    /// nothing invokes gates too.
    fn read_macro_body(&mut self, file: &Path, body: Option<ast::TokenTree>, exported: bool) {
        if body.as_ref().is_none_or(emits_module) {
            self.macro_scopes.insert(MacroScope::of(file, exported));
        }
        for transcriber in body.iter().flat_map(macro_transcribers) {
            let text = transcriber.text().to_string();
            if !text.contains("cfg") {
                continue;
            }
            let text = without_metavariables(&transcriber);
            if let Some(root) = parse_braced(&text) {
                self.merge(Self::read(&root, file, |_| true));
                continue;
            }
            // Repetitions and fragments can leave text no parser accepts:
            // read each `use` statement whose own attributes hold a `cfg`.
            for root in gated_use_statements(&text) {
                for item in root.descendants().filter_map(ast::Use::cast) {
                    self.read_use(&item);
                }
            }
        }
    }

    /// The re-exports of an inline module a gate names (#15037): a gated
    /// `use real_api as api;` swaps whatever `mod real_api { pub use .. }`
    /// re-exports, so each `pub use` directly in it reads as gated too. A
    /// facade may re-export another, so this repeats until no module is new.
    fn read_facades(&mut self, root: &SyntaxNode) {
        let mut facades: Vec<(String, Vec<ast::Use>)> = root
            .descendants()
            .filter_map(ast::Module::cast)
            .filter_map(|module| {
                let uses: Vec<ast::Use> = module
                    .item_list()?
                    .syntax()
                    .children()
                    .filter_map(ast::Use::cast)
                    .filter(|item| item.visibility().is_some())
                    .collect();
                (!uses.is_empty()).then_some((unraw(module.name()?.text()).to_string(), uses))
            })
            .collect();
        loop {
            let (reached, rest): (Vec<_>, Vec<_>) = facades
                .into_iter()
                .partition(|(name, _)| self.modules.contains(name));
            if reached.is_empty() {
                return;
            }
            for item in reached.iter().flat_map(|(_, uses)| uses) {
                self.read_use(item);
            }
            facades = rest;
        }
    }

    /// Every name a gated `use` brings in: each leaf's last segment and
    /// rename. As module names, the ones through which it may alias or swap
    /// a module (#15035 review F1, narrowed in round 5): its last segment
    /// (`use a::imp;` may import the module `imp`), its rename and the
    /// renamed segment (`use real as imp;`), and for a glob or `self` leaf
    /// every segment of its path. An intermediate segment of any other leaf
    /// (`use crate::real::Helper;`) only names the module the leaf lives in,
    /// which it cannot swap. A redundant `super::name` import of a test
    /// module brings in none, and a leaf rooted at a sysroot crate brings its
    /// names in only as [`Self::sysroot`] (see [`ModuleDeclarations`]).
    fn read_use(&mut self, item: &ast::Use) {
        let Some(tree) = item.use_tree() else {
            return;
        };
        for leaf in std::iter::once(tree.clone())
            .chain(
                tree.syntax()
                    .descendants()
                    .skip(1)
                    .filter_map(ast::UseTree::cast),
            )
            .filter(|tree| tree.use_tree_list().is_none())
        {
            let path = use_leaf_path(&leaf);
            if redundant_test_import(item, &leaf, &path) {
                continue;
            }
            let rename = leaf
                .rename()
                .and_then(|rename| rename.name())
                .map(|rename| unraw(rename.text()).to_string());
            let own_last = leaf
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| unraw(name.text()).to_string())
                .filter(|last| leaf.star_token().is_none() && last != "self");
            let names: Vec<String> = rename.into_iter().chain(own_last.clone()).collect();
            // A glob or `self` leaf imports from (or is) every module on its
            // path; any other leaf may be a module only by its last segment
            // or rename.
            let modules = match own_last {
                Some(_) => names.clone(),
                None => names.iter().cloned().chain(path.iter().cloned()).collect(),
            };
            if sysroot_rooted(item, &path) {
                self.sysroot.extend(modules);
            } else {
                self.names.extend(names);
                self.modules.extend(modules);
            }
        }
    }

    /// The file a literal `include!("..")` names, resolved against the
    /// directory of `file`, or its stem when it cannot be resolved. For an
    /// argument that is not one plain string literal
    /// (`concat!(env!("CARGO_MANIFEST_DIR"), "/src/real.rs")`, #15035 review
    /// F5), the stem of the path its trailing string literals spell when
    /// that names a `.rs` file (see [`trailing_literal_path`]), and otherwise
    /// [`Self::opaque_include`].
    fn read_include(&mut self, file: &Path, call: &ast::MacroCall) {
        let Some(tree) = call.token_tree() else {
            self.opaque_include = true;
            return;
        };
        let mut arguments: Vec<_> = tree
            .syntax()
            .children_with_tokens()
            .filter(|element| !element.kind().is_trivia())
            .collect();
        // The delimiters, then a trailing comma.
        arguments.pop();
        if !arguments.is_empty() {
            arguments.remove(0);
        }
        if arguments
            .last()
            .is_some_and(|last| last.kind() == SyntaxKind::COMMA)
        {
            arguments.pop();
        }
        let literal = match arguments.as_slice() {
            [only] => only
                .as_token()
                .filter(|token| token.kind() == SyntaxKind::STRING)
                .and_then(|token| string_literal_value(token.text()).map(str::to_string)),
            _ => None,
        };
        let Some(text) = literal else {
            let path = trailing_literal_path(&arguments);
            self.bare_concat |= path.as_ref().is_some_and(|(_, bare)| *bare);
            self.qualified_concat |= path.as_ref().is_some_and(|(_, bare)| !*bare);
            let stem = path.and_then(|(text, _)| {
                let text = text.as_str();
                text.strip_suffix(".rs")?;
                Path::new(text)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.is_empty() && stem.chars().all(is_ident_char))
                    .map(str::to_string)
            });
            match stem {
                Some(stem) => {
                    self.modules.insert(stem);
                }
                None => self.opaque_include = true,
            }
            return;
        };
        let text = text.as_str();
        let resolved = file
            .parent()
            .map(|directory| directory.join(text))
            .and_then(|path| normalized_path(&path));
        match resolved {
            Some(path) if !path.is_empty() => {
                self.files.insert(path);
            }
            _ => {
                if let Some(stem) = Path::new(text).file_stem().and_then(|stem| stem.to_str()) {
                    self.modules.insert(stem.to_string());
                }
            }
        }
    }
}

/// The path the trailing string literals of the one `concat!` call in an
/// `include!` (`arguments`, delimiters removed) spell, joined, with whether
/// that `concat!` was bare rather than `core::`/`std::` qualified. `None`
/// for any other argument, or a run the spec does not trust (#15035).
fn trailing_literal_path(arguments: &[ra_ap_syntax::SyntaxElement]) -> Option<(String, bool)> {
    let (body, call) = arguments.split_last()?;
    let (bang, path) = call.split_last()?;
    let (name, qualifier) = path.split_last()?;
    let qualifier: String = qualifier
        .iter()
        .map(|element| match element {
            ra_ap_syntax::NodeOrToken::Token(token) => token.text().to_string(),
            ra_ap_syntax::NodeOrToken::Node(node) => node.text().to_string(),
        })
        .collect();
    let concat_call = body.kind() == SyntaxKind::TOKEN_TREE
        && bang.kind() == SyntaxKind::BANG
        && name
            .as_token()
            .is_some_and(|token| token.text() == "concat")
        && matches!(
            qualifier.as_str(),
            "" | "::core::" | "core::" | "::std::" | "std::"
        );
    if !concat_call {
        return None;
    }
    let bare = qualifier.is_empty();
    let elements: Vec<_> = body
        .as_node()?
        .children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect();
    // The delimiters, then trailing commas.
    let mut rest = elements.get(1..elements.len().checked_sub(1)?)?;
    while let Some((last, before)) = rest.split_last() {
        if last.kind() != SyntaxKind::COMMA {
            break;
        }
        rest = before;
    }
    let mut parts = Vec::new();
    while let Some((last, before)) = rest.split_last() {
        let Some(token) = last
            .as_token()
            .filter(|token| token.kind() == SyntaxKind::STRING)
        else {
            break;
        };
        parts.push(string_literal_value(token.text())?.to_string());
        rest = before;
        match rest.split_last() {
            Some((comma, before)) if comma.kind() == SyntaxKind::COMMA => rest = before,
            _ => break,
        }
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    let joined = parts.concat();
    (rest.is_empty() || joined.contains('/')).then_some((joined, bare))
}

/// Whether something `select` keeps may bind a macro named `concat` and
/// shadow the built-in (#15035): a definition, a rename `as concat`, a
/// `use` leaf `concat`, or any `#[macro_use] extern crate`.
fn defines_concat_macro(
    root: &SyntaxNode,
    select: &impl Fn(&SyntaxNode) -> bool,
    tokens: &[SyntaxToken],
) -> bool {
    let imported = root.descendants().any(|node| {
        if ast::Use::can_cast(node.kind()) {
            select(&node) && use_leaf_binds(&node, &["concat"])
        } else if let Some(item) = ast::ExternCrate::cast(node.clone()) {
            select(&node)
                && ast::HasAttrs::attrs(&item).any(|attr| {
                    attr.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .any(|token| token.text() == "macro_use")
                })
        } else {
            false
        }
    });
    imported || defines_concat_by_tokens(tokens, select)
}

/// Whether a leaf of the `use` item `node` binds one of `names`, by its
/// rename (`as name`) or else its last segment.
fn use_leaf_binds(node: &SyntaxNode, names: &[&str]) -> bool {
    node.descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
        .any(|leaf| {
            if let Some(rename) = leaf.rename() {
                return rename
                    .name()
                    .is_some_and(|name| names.contains(&unraw(name.text())));
            }
            let mut path = use_leaf_path(&leaf);
            if path.last().is_some_and(|segment| segment == "self") {
                path.pop();
            }
            path.last()
                .is_some_and(|segment| names.contains(&segment.as_str()))
        })
}

/// Whether something `select` keeps binds `core` or `std` in a module
/// (#15035 round-8 review): a `use` leaf or rename (`use crate::paths as
/// core;`; inside macro tokens, any `as core`) or a `mod core`/`mod std`,
/// which a qualified `core::concat!` may then name. A cast `x as core`
/// outside macro tokens is no binding.
fn binds_sysroot_name(
    root: &SyntaxNode,
    select: &impl Fn(&SyntaxNode) -> bool,
    tokens: &[SyntaxToken],
) -> bool {
    const NAMES: [&str; 2] = ["core", "std"];
    // The item shape is checked before `select`, which may walk the node's
    // ancestors: asking it of every node of a large changed file first made
    // this scan quadratic in the file's size.
    let items = root.descendants().any(|node| {
        (ast::Use::can_cast(node.kind()) && use_leaf_binds(&node, &NAMES)
            || ast::Module::cast(node.clone())
                .and_then(|module| module.name())
                .is_some_and(|name| NAMES.contains(&unraw(name.text()))))
            && select(&node)
    });
    items
        || tokens.windows(2).any(|pair| {
            matches!(pair, [keyword, name] if macro_token_as(keyword)
                && NAMES.contains(&unraw(name.text()))
                && name.parent().is_none_or(|parent| select(&parent)))
        })
}

/// The token half of [`defines_concat_macro`]: a `concat` after `macro`,
/// `macro_rules !` or (inside macro tokens) `as`.
fn defines_concat_by_tokens(tokens: &[SyntaxToken], select: &impl Fn(&SyntaxNode) -> bool) -> bool {
    tokens.iter().enumerate().any(|(index, token)| {
        if unraw(token.text()) != "concat" {
            return false;
        }
        let before = |back: usize| {
            index
                .checked_sub(back)
                .and_then(|at| tokens.get(at))
                .map(|token| token.text())
        };
        let defined = before(1) == Some("macro")
            || index
                .checked_sub(1)
                .is_some_and(|at| macro_token_as(&tokens[at]))
            || (before(1) == Some("!") && before(2) == Some("macro_rules"));
        defined && token.parent().is_none_or(|parent| select(&parent))
    })
}

/// Whether `token` is an `as` inside macro tokens, where a rename is not
/// parsed as a `use` item.
fn macro_token_as(token: &SyntaxToken) -> bool {
    token.text() == "as"
        && token
            .parent_ancestors()
            .any(|node| node.kind() == SyntaxKind::TOKEN_TREE)
}

/// The value of a plain or raw string literal token with no escapes.
fn string_literal_value(text: &str) -> Option<&str> {
    if let Some(raw) = text.strip_prefix('r') {
        let body = raw.trim_start_matches('#');
        let hashes = "#".repeat(raw.len() - body.len());
        return body
            .strip_prefix('"')?
            .strip_suffix(hashes.as_str())?
            .strip_suffix('"');
    }
    text.strip_prefix('"')?
        .strip_suffix('"')
        .filter(|value| !value.contains('\\'))
}

/// Whether some `extern crate` (an item, or tokens of a macro body or call
/// spelling one) that `select` keeps renames a crate to a sysroot crate's
/// name, or to a macro fragment (`as $name`) that may be one.
fn renames_to_sysroot(tokens: &[SyntaxToken], select: &impl Fn(&SyntaxNode) -> bool) -> bool {
    tokens.iter().enumerate().any(|(index, token)| {
        if token.text() != "extern"
            || tokens
                .get(index + 1)
                .is_none_or(|next| next.text() != "crate")
        {
            return false;
        }
        let item: Vec<&str> = tokens
            .get(index + 2..)
            .unwrap_or_default()
            .iter()
            .map(|token| token.text())
            .take_while(|text| *text != ";")
            .collect();
        let renamed = item.windows(2).any(|pair| {
            matches!(pair, [keyword, name] if *keyword == "as" && (*name == "$" || is_sysroot(unraw(name))))
        });
        renamed && token.parent().is_none_or(|parent| select(&parent))
    })
}

/// Every segment of the path a `use` leaf imports, outermost first: its
/// enclosing trees' prefixes, then its own path, `r#` removed.
pub(super) fn use_leaf_path(leaf: &ast::UseTree) -> Vec<String> {
    let mut trees: Vec<ast::UseTree> = leaf
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .collect();
    trees.reverse();
    trees
        .iter()
        .filter_map(|tree| tree.path())
        .flat_map(|path| {
            path.segments()
                .filter_map(|segment| segment.name_ref())
                .map(|name| unraw(name.text()).to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Whether the `use` leaf `leaf` of `item` (full path `path`) is a private
/// `use super::name;` directly inside a `#[cfg(test)]` module in which
/// nothing else can bind `name` (see [`scope_may_bind`]), so its gate cannot
/// swap the item a test reaches (#14952 review R2).
fn redundant_test_import(item: &ast::Use, leaf: &ast::UseTree, path: &[String]) -> bool {
    let [root, name] = path else {
        return false;
    };
    if root != "super"
        || name == "self"
        || item.visibility().is_some()
        || leaf.rename().is_some()
        || leaf.star_token().is_some()
    {
        return false;
    }
    let Some(module) = item
        .syntax()
        .parent()
        .filter(|parent| parent.kind() == SyntaxKind::ITEM_LIST)
        .and_then(|list| list.parent())
        .and_then(ast::Module::cast)
    else {
        return false;
    };
    let under_test = module
        .syntax()
        .ancestors()
        .filter_map(ast::Module::cast)
        .any(|module| ast::HasAttrs::attrs(&module).any(|attr| is_cfg_test(&attr)));
    let Some(items) = module.item_list() else {
        return false;
    };
    under_test
        && !scope_may_bind(items.syntax(), item.syntax(), name, true, |glob| {
            glob == ["super"]
        })
}

/// Whether the `use` leaf path `path` of `item` is rooted at a sysroot
/// crate that no item of the module holding `item` may shadow (#14952
/// review R3); a `use` in a block is never excluded.
fn sysroot_rooted(item: &ast::Use, path: &[String]) -> bool {
    let Some(root) = path.first() else {
        return false;
    };
    if !is_sysroot(root) {
        return false;
    }
    let Some(scope) = item.syntax().parent().filter(|parent| {
        matches!(
            parent.kind(),
            SyntaxKind::ITEM_LIST | SyntaxKind::SOURCE_FILE
        )
    }) else {
        return false;
    };
    !scope_may_bind(&scope, item.syntax(), root, false, |glob| {
        glob.first().is_some_and(|root| is_sysroot(root))
    })
}

const SYSROOT_CRATES: [&str; 5] = ["std", "core", "alloc", "proc_macro", "test"];

fn is_sysroot(root: &str) -> bool {
    SYSROOT_CRATES.contains(&root)
}

/// Whether some item of `scope` other than `except` may bind `name`: a
/// `use` leaf binding it, a glob `harmless_glob` rejects, an item named
/// `name`, or a macro call (any one when `macro_calls_bind`, #15035 F2).
fn scope_may_bind(
    scope: &SyntaxNode,
    except: &SyntaxNode,
    name: &str,
    macro_calls_bind: bool,
    harmless_glob: impl Fn(&[String]) -> bool,
) -> bool {
    scope.children().any(|node| {
        if &node == except {
            return false;
        }
        if ast::Use::can_cast(node.kind()) {
            return node
                .descendants()
                .filter_map(ast::UseTree::cast)
                .filter(|tree| tree.use_tree_list().is_none())
                .any(|tree| {
                    let full = use_leaf_path(&tree);
                    if tree.star_token().is_some() {
                        return !harmless_glob(&full);
                    }
                    let bound = tree
                        .rename()
                        .and_then(|rename| rename.name())
                        .map(|rename| unraw(rename.text()).to_string())
                        .or_else(|| full.last().cloned());
                    bound.as_deref() == Some(name)
                });
        }
        if ast::MacroCall::can_cast(node.kind()) {
            return macro_calls_bind
                || node.descendants_with_tokens().any(|element| {
                    element
                        .into_token()
                        .is_some_and(|token| unraw(token.text()) == name)
                });
        }
        if let Some(extern_crate) = ast::ExternCrate::cast(node.clone()) {
            let bound = extern_crate
                .rename()
                .and_then(|rename| rename.name())
                .map(|rename| unraw(rename.text()).to_string())
                .or_else(|| {
                    extern_crate
                        .name_ref()
                        .map(|name| unraw(name.text()).to_string())
                });
            return bound.as_deref() == Some(name);
        }
        node.children()
            .filter_map(ast::Name::cast)
            .any(|found| unraw(found.text()) == name)
    })
}

/// Whether `attr` is the plain `#[cfg(test)]` gate, read through the
/// cfg-predicate authority. Any other spelling (a raw `r#cfg`, a
/// `cfg_attr`, a compound predicate) keeps the import a gate.
pub(super) fn is_cfg_test(attr: &ast::Attr) -> bool {
    crate::analysis::cfg_predicates::attribute_is_plain_test_gate(&attr.syntax().text().to_string())
}

/// Whether a `macro_rules!` is exported beyond its crate: a
/// `#[macro_export]`, directly or inside a `cfg_attr`.
fn macro_exported(rules: &ast::MacroRules) -> bool {
    ast::HasAttrs::attrs(rules).any(|attr| match attr_name(&attr).as_deref() {
        Some("macro_export") => true,
        Some("cfg_attr") => attr.syntax().text().to_string().contains("macro_export"),
        _ => false,
    })
}

/// Whether a `use` may be compiled out or swapped: a `cfg`/`cfg_attr` of its
/// own, or, for a `pub` (re-exporting) one, on an enclosing item or its
/// file. A private import gated only through its enclosing module (the test
/// module's `use super::f`) is that module's own scope, not a re-export.
fn use_gated(item: &ast::Use) -> bool {
    ast::HasAttrs::attrs(item).any(|attr| is_cfg_attr(&attr))
        || item.visibility().is_some() && cfg_gated_node(item.syntax())
}

/// Whether `call` invokes a macro whose last path segment is `name`.
fn macro_named(call: &ast::MacroCall, name: &str) -> bool {
    call.path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|found| unraw(found.text()) == name)
}

/// Whether a macro body may emit an out-of-line module or retarget a file
/// (#14952 review R1): a `mod` without a `{` body, `include !` or `path =`.
fn emits_module(body: &ast::TokenTree) -> bool {
    macro_transcribers(body).iter().any(tokens_emit_module)
}

/// The token trees a macro body may emit. A `macro_rules!` arm's matcher is
/// not emitted: the trees after each top-level `=>` (#15035 round-8 review),
/// or the whole body when it has none (a `macro` with its arguments
/// outside).
fn macro_transcribers(body: &ast::TokenTree) -> Vec<SyntaxNode> {
    let children: Vec<_> = body
        .syntax()
        .children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect();
    let text = |index: Option<usize>| {
        index
            .and_then(|index| {
                children
                    .get(index)?
                    .as_token()
                    .map(|token| token.text().to_string())
            })
            .unwrap_or_default()
    };
    let transcribers: Vec<SyntaxNode> = children
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            let back = |by: usize| text(index.checked_sub(by));
            back(1) == "=>" || (back(1) == ">" && back(2) == "=")
        })
        .filter_map(|(_, child)| child.as_node().cloned())
        .collect();
    if transcribers.is_empty() {
        return vec![body.syntax().clone()];
    }
    transcribers
}

/// The branch bodies of `if #[..] { .. } else if #[..] { .. } else { .. }`,
/// or `None` when `tree` has another shape.
fn cfg_if_bodies(tree: &ast::TokenTree) -> Option<Vec<SyntaxNode>> {
    let elements: Vec<_> = tree
        .syntax()
        .children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect();
    let mut rest = elements.get(1..elements.len().checked_sub(1)?)?;
    let opens = |element: &ra_ap_syntax::SyntaxElement, open: SyntaxKind| {
        element
            .as_node()
            .filter(|node| node.kind() == SyntaxKind::TOKEN_TREE)
            .filter(|node| node.first_token().is_some_and(|token| token.kind() == open))
            .cloned()
    };
    let mut bodies = Vec::new();
    loop {
        let [keyword, pound, condition, body, tail @ ..] = rest else {
            return None;
        };
        if keyword.kind() != SyntaxKind::IF_KW || pound.kind() != SyntaxKind::POUND {
            return None;
        }
        opens(condition, SyntaxKind::L_BRACK)?;
        bodies.push(opens(body, SyntaxKind::L_CURLY)?);
        match tail {
            [] => return Some(bodies),
            [keyword, next @ ..] if keyword.kind() == SyntaxKind::ELSE_KW => match next {
                [body] => {
                    bodies.push(opens(body, SyntaxKind::L_CURLY)?);
                    return Some(bodies);
                }
                _ => rest = next,
            },
            _ => return None,
        }
    }
}

/// The node holding what `text`, a delimited token tree, spells between its
/// delimiters: a file of items, or else a block's statement list. `None`
/// when it is neither.
fn parse_braced(text: &str) -> Option<SyntaxNode> {
    let text = text.trim();
    let inner = text.get(1..text.len().checked_sub(1)?)?;
    if let Some(parse) = crate::analysis::syntax::parse_clean_source_file(inner) {
        return Some(parse.tree().syntax().clone());
    }
    let block = format!("fn body() {{{inner}\n}}");
    let parse = crate::analysis::syntax::parse_clean_source_file(&block)?;
    parse
        .tree()
        .syntax()
        .descendants()
        .find(|node| node.kind() == SyntaxKind::STMT_LIST)
}

/// The text of a transcriber with each `$` dropped, so `$crate::real` and a
/// fragment such as `$name` read as plain paths and names. A name an
/// invocation passes in is not known here.
fn without_metavariables(transcriber: &SyntaxNode) -> String {
    transcriber
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() != SyntaxKind::DOLLAR)
        .map(|token| token.text().to_string())
        .collect()
}

/// Each `use` statement of `text` with a `cfg` attribute, parsed alone.
fn gated_use_statements(text: &str) -> Vec<SyntaxNode> {
    let code = blank_literals_and_comments(text);
    word_offsets(&code, "use")
        .filter_map(|offset| {
            let start = code
                .get(..offset)?
                .rfind([';', '{', '}'])
                .map_or(0, |found| found + 1);
            let end = offset + code.get(offset..)?.find(';')? + 1;
            let head = code.get(start..offset)?;
            let attributes = head.find('#').filter(|_| head.contains("cfg"))?;
            let statement = text.get(start + attributes..end)?;
            crate::analysis::syntax::parse_clean_source_file(statement)
                .map(|parse| parse.tree().syntax().clone())
        })
        .collect()
}

/// The package files a scoped index left out that may hold a gate, with
/// their text (#15037).
#[derive(Default)]
pub(crate) struct OmittedGateSources {
    sources: Vec<(PathBuf, String)>,
    /// A candidate could not be read, or more than
    /// [`OMITTED_GATE_SOURCE_BUDGET`] may hold a gate: every owner refuses.
    incomplete: bool,
}

impl OmittedGateSources {
    /// Read the files of `rust_files` outside `index_files`, in a package
    /// `index_files` holds a file of, that may hold a gate outside a `mod`
    /// declaration. Each is read as the index loader reads its files: a dirty
    /// file at its committed content under a committed-history diff. Every
    /// file read, with a gate or without, bears on what the findings say, so
    /// `consumed` records it as a gate read. It is not an analyzed source.
    pub(crate) fn read(
        root: &Path,
        index_files: &[PathBuf],
        rust_files: &[PathBuf],
        consumed: &mut ConsumedRustSources,
    ) -> Result<Self, String> {
        let indexed: BTreeSet<&PathBuf> = index_files.iter().collect();
        let packages: BTreeSet<String> = index_files
            .iter()
            .filter_map(|path| package_scope(path))
            .collect();
        let mut omitted = Self::default();
        for path in rust_files
            .iter()
            .filter(|path| !indexed.contains(path))
            .filter(|path| package_scope(path).is_some_and(|package| packages.contains(&package)))
        {
            crate::analysis::cancellation::checkpoint()?;
            let read = crate::analysis::committed_source::read_source_bytes(root, path);
            consumed.record_gate_read(path, read.as_ref().ok().and_then(Option::as_deref));
            let bytes = match read {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(_) => {
                    omitted.incomplete = true;
                    return Ok(omitted);
                }
            };
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !ModuleDeclarations::may_hold_outside_gate(&text) {
                continue;
            }
            if omitted.sources.len() == OMITTED_GATE_SOURCE_BUDGET {
                omitted.incomplete = true;
                return Ok(omitted);
            }
            omitted.sources.push((path.clone(), text));
        }
        Ok(omitted)
    }
}

fn tokens_emit_module(tree: &SyntaxNode) -> bool {
    let tokens: Vec<String> = tree
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| unraw(token.text()).to_string())
        .collect();
    tokens.iter().enumerate().any(|(index, token)| {
        let rest = tokens.get(index + 1..).unwrap_or_default();
        match token.as_str() {
            "mod" => declares_out_of_line(rest),
            "include" => rest.first().is_some_and(|next| next == "!"),
            "path" => rest.first().is_some_and(|next| next == "="),
            _ => false,
        }
    })
}

/// Whether the tokens after a `mod` keyword may make it an out-of-line
/// declaration: the name (with a `$` and a `:fragment` it may carry) is
/// not followed by a `{` body.
fn declares_out_of_line(rest: &[String]) -> bool {
    let rest = match rest.first() {
        Some(dollar) if dollar == "$" => rest.get(1..).unwrap_or_default(),
        _ => rest,
    };
    let Some((name, rest)) = rest.split_first() else {
        return true;
    };
    if !name.chars().all(is_ident_char) {
        return true;
    }
    let rest = match rest.first() {
        Some(colon) if colon == ":" => rest.get(2..).unwrap_or_default(),
        _ => rest,
    };
    rest.first().is_none_or(|next| next != "{")
}
/// Whether `source` may hold a `mod` declaration: the keyword `mod` as a
/// whole word, anywhere (comments and strings included), so `mod real;`,
/// `mod\nreal;` and `mod/* gap */real;` all count. A superset for [`ModuleDeclarations::read`]'s declaring
/// sources, so a file the index could not parse still reaches it and reads
/// as unreadable, whatever its comments or line breaks (#15104).
pub(crate) fn may_declare_module(source: &str) -> bool {
    source.match_indices("mod").any(|(at, _)| {
        let before = source.get(..at).and_then(|text| text.chars().next_back());
        let after = source.get(at + 3..).and_then(|text| text.chars().next());
        let word_edge = |c: char| !(crate::analysis::is_name_letter(c) || c == '_');
        before.is_none_or(word_edge) && after.is_some_and(word_edge)
    })
}

/// Every out-of-line `mod name;` declaration under `node`.
fn out_of_line_modules(node: &SyntaxNode) -> Vec<ast::Module> {
    node.descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| module.item_list().is_none())
        .collect()
}

/// The side of the diff a touched line is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffSide {
    Added,
    Removed,
}

/// A `#[path]` attribute, directly or inside a `cfg_attr`.
fn module_retargets(module: &ast::Module) -> bool {
    ast::HasAttrs::attrs(module).any(|attr| match attr_name(&attr).as_deref() {
        Some("path") => true,
        Some("cfg_attr") => attr.syntax().text().to_string().contains("path"),
        _ => false,
    })
}

/// The file a `#[path]` literal on an out-of-line declaration in
/// `declaring_file` names: relative to the declaring file's directory,
/// with a backslash read as a separator. `None` when it names no file.
fn retarget_target(declaring_file: &Path, target: &str) -> Option<PathBuf> {
    let target = target.replace('\\', "/");
    // A rooted or drive-qualified literal is compared against no relative
    // owner path on every platform, so it reads as opaque.
    if target.is_empty() || target.ends_with('/') || target.starts_with('/') || target.contains(':')
    {
        return None;
    }
    let dir = declaring_file.parent().unwrap_or_else(|| Path::new(""));
    normalized(&dir.join(target))
}

/// `path` with `.` dropped, `..` folded into its parent where one exists
/// and every component lowercased; `None` when it is not valid UTF-8.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            Component::Normal(name) => out.push(case_fold(name.to_str()?)),
            Component::RootDir | Component::Prefix(_) => out.push(component.as_os_str()),
        }
    }
    Some(out)
}

/// `name` folded through its uppercase form and then lowercased, so the
/// spellings a case-insensitive file system's uppercase table equates (such
/// as `ſ`/`s`, `ς`/`σ` and the Kelvin sign/`k`) fold alike. Folding only adds
/// matches, which only adds gates.
fn case_fold(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether `file` is `src/lib.rs` or `src/main.rs` of some package.
fn default_crate_root(file: &Path) -> bool {
    let name = file.file_name().and_then(|name| name.to_str());
    let parent = file
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str());
    // A nested `src` (`src/a/src/lib.rs`) may be a module file.
    let src_components = file
        .components()
        .filter(|component| component.as_os_str() == "src")
        .count();
    matches!(name, Some("lib.rs" | "main.rs")) && parent == Some("src") && src_components == 1
}

/// Whether an inline `mod name { .. }` under `node` carries `#[path]`.
fn inline_retargets(node: &SyntaxNode) -> bool {
    node.descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.item_list().is_some() && module_retargets(&module))
}

/// An attribute's name: the last segment of its path with any `r#` removed,
/// so `#[r#cfg(..)]` reads as `cfg`. `None` when it has no readable path.
fn attr_name(attr: &ast::Attr) -> Option<String> {
    if let Some(name) = attr.simple_name() {
        return Some(unraw(&name).to_string());
    }
    let name = attr.path()?.segment()?.name_ref()?;
    Some(unraw(name.text()).to_string())
}

/// [`cfg_gated`] for any node: a `cfg`/`cfg_attr` on it, an inner attribute
/// of its own body or item list (#15003), an enclosing item or its file.
fn cfg_gated_node(node: &SyntaxNode) -> bool {
    node.ancestors()
        .chain(own_inner_attribute_holders(node))
        .any(|node| has_cfg(&node))
}

/// The nodes holding `node`'s own inner attributes: its item list, or a
/// function's body block and that block's statement list.
fn own_inner_attribute_holders(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    node.children()
        .filter(|child| is_list(child.kind()))
        .flat_map(|list| {
            let statements = list
                .children()
                .filter(|child| child.kind() == SyntaxKind::STMT_LIST)
                .collect::<Vec<_>>();
            std::iter::once(list).chain(statements)
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Whether `node` carries a `cfg`/`cfg_attr` attribute, outer or inner.
fn has_cfg(node: &SyntaxNode) -> bool {
    ast::AnyHasAttrs::cast(node.clone())
        .is_some_and(|owner| ast::HasAttrs::attrs(&owner).any(|attr| is_cfg_attr(&attr)))
}

fn is_cfg_attr(attr: &ast::Attr) -> bool {
    match attr_name(attr).as_deref() {
        Some("cfg") => true,
        Some("cfg_attr") => !cfg_attr_only_lints_or_docs(attr),
        _ => false,
    }
}

/// Conditional attributes that cannot remove, rename or redefine an item, a
/// path or a value: lint levels, docs, `no_std` and code-generation hints.
/// `derive`, `path`, `cfg`, macros and anything unlisted still gate
/// (`track_caller` too: it changes the `Location::caller()` a test reads).
///
/// This is an allowlist over the parsed payload. owner_pin's
/// `has_cfg_that_may_drop` reads the same attribute as a text denylist
/// (`cfg`, `cfg_attr`, `path`) because it asks only whether the owner may be
/// dropped; base-owner identity also refuses a redefined item (`derive`), so
/// it stays the stricter reader.
const NON_GATING_CFG_ATTR_ATTRIBUTES: [&str; 11] = [
    "no_std",
    "doc",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "deprecated",
    "must_use",
    "inline",
    "cold",
];

/// #15274: whether a `cfg_attr(predicate, attr, ..)` applies only
/// [`NON_GATING_CFG_ATTR_ATTRIBUTES`], so no configuration changes which
/// code a test runs (`#![cfg_attr(not(feature = "std"), no_std)]` in
/// `rust-lang/log`). Anything unreadable gates (fail closed).
fn cfg_attr_only_lints_or_docs(attr: &ast::Attr) -> bool {
    let Some(ast::Meta::CfgAttrMeta(meta)) = attr.meta() else {
        return false;
    };
    let mut attributes = meta.metas().peekable();
    attributes.peek().is_some()
        && attributes.all(|attribute| {
            let name = match &attribute {
                ast::Meta::PathMeta(inner) => inner.path(),
                ast::Meta::KeyValueMeta(inner) => inner.path(),
                ast::Meta::TokenTreeMeta(inner) => inner.path(),
                _ => None,
            };
            name.filter(|path| path.qualifier().is_none())
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| NON_GATING_CFG_ATTR_ATTRIBUTES.contains(&unraw(name.text())))
        })
}

#[cfg(test)]
thread_local! {
    /// Test-only count of the nodes the touched-attribute gate in
    /// [`ModuleDeclarations::note_touched`] inspects: each node read for a
    /// touched attribute, and each ancestor asked about one. A test pins
    /// that it grows linearly with the file (#11738); asking each ancestor's
    /// children instead counts every top-level item once per node.
    static ATTR_GATE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test-only count of offsets [`line_of`] numbered, each by reading the
    /// file from its start. A test pins that checking one function does not
    /// number its siblings (#17226).
    static LINE_NUMBERINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod kept_reading_tests {
    use super::*;
    use crate::analysis::process_text_memo::with_memos_enabled;

    /// #13754: a kept declaring-file reading equals a fresh one. The path is
    /// part of the question (retarget targets and macro scopes are built
    /// from it), so one text under two paths keeps two readings.
    #[test]
    fn a_kept_declaring_reading_equals_a_fresh_one_per_path_and_text() {
        let source = "#[path = \"moved/inner.rs\"]\nmod inner;\n#[cfg(unix)]\nmod gated;\nmod plain;\nmacro_rules! concat { () => {}; }\n";
        let edited = "mod plain;\n";
        let one = Path::new("crates/a/src/lib.rs");
        let other = Path::new("crates/b/src/nested/mod.rs");
        let fresh_one = ModuleDeclarations::read_declaring_file_uncached(one, source);
        let fresh_other = ModuleDeclarations::read_declaring_file_uncached(other, source);
        assert!(fresh_one.retargeted, "fixture premise: a `#[path]` module");
        assert!(
            fresh_one.gated.contains("gated"),
            "fixture premise: a gated module"
        );
        assert_ne!(
            fresh_one, fresh_other,
            "fixture premise: the reading depends on the path"
        );
        with_memos_enabled(|| {
            for _ in 0..2 {
                assert_eq!(
                    ModuleDeclarations::read_declaring_file(one, source),
                    fresh_one
                );
                assert_eq!(
                    ModuleDeclarations::read_declaring_file(other, source),
                    fresh_other
                );
                assert_eq!(
                    ModuleDeclarations::read_declaring_file(one, edited),
                    ModuleDeclarations::read_declaring_file_uncached(one, edited)
                );
            }
        });
        // Outside an enabled process the route reads directly.
        assert_eq!(
            ModuleDeclarations::read_declaring_file(one, source),
            fresh_one
        );
    }
}
