//! Function identity and per-owner gates on the two sides of a diff.

use super::{
    ModuleDeclarations, OwnerChanges, OwnerSource, cfg_attr_only_lints_or_docs, cfg_gated_node,
    has_word, is_cfg_attr, is_list, lookup::Functions, own_inner_attribute_holders, owner_chain,
    owner_names, unraw,
};
use crate::analysis::syntax::ra::LineIndex;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasName},
};
use std::collections::BTreeSet;
use std::path::Path;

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
/// spans lines `start_line..=end_line` on the new side of `changes`. `Some` only when:
///
/// - both the new file and the reconstructed old file parse cleanly;
/// - the innermost function named `name` enclosing that span on the new
///   side shares its attribute-free path with no other such function;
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
    changes: &OwnerChanges<'_>,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
) -> Option<BaseOwner> {
    let name = unraw(name);
    let current = changes.current.as_ref()?;
    let new_source = current.text;
    let functions = current.functions()?;
    let new_fn = functions.enclosing(name, start_line, end_line)?;
    let chain = owner_chain(owner_file, &new_fn);
    let names = owner_names(&new_fn, name);
    if modules.chain_changed(owner_file, &chain, &names, false) {
        return None;
    }
    let new_path = qualified_path(new_source, &new_fn)?;
    let bare = bare_path(new_source, &new_fn)?;
    if !unique_under(new_source, functions, name, &bare) {
        return None;
    }
    let lines = current.lines();
    let range = new_fn.syntax().text_range();
    let (new_first, new_last) = (lines.line(range.start()), lines.line(range.end()));

    // No added line on an enclosing header or on the function's attributes
    // and signature (everything before its body).
    let signature_end = new_fn.body().map_or(new_last, |body| {
        lines.line(body.syntax().text_range().start())
    });
    if changes.touches(new_first, signature_end) {
        return None;
    }
    for (first, last) in header_line_ranges(lines, &new_fn)? {
        if changes.touches(first, last) {
            return None;
        }
    }

    let old = changes.old()?;
    let old_span = old.lines_of(new_first, new_last)?;
    let old_fn = old.functions.spanning(old_span)?;
    if old_fn
        .name()
        .is_none_or(|old_name| unraw(old_name.text()) != name)
        || qualified_path(&old.text, &old_fn)? != new_path
        || !unique_under(&old.text, &old.functions, name, &bare)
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
        old_text: node_text(&old.text, old_fn.syntax())?.to_string(),
        old_first_line: old_span.0,
        cfg_gated: gated_beside_unread_include || modules.unread_include,
        gated_by_unread_include_alone: modules.unread_include && !gated_beside_unread_include,
    })
}

/// #15104: whether a test may run some other function in place of the
/// new-side function `name` spanning `start_line..=end_line` of
/// `current`. This is the new-side half of [`verified_base_owner`]'s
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
    current: &OwnerSource<'_>,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let lines = (start_line, end_line);
    swaps(
        current,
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
    current: &OwnerSource<'_>,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    start_line: usize,
    end_line: usize,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let lines = (start_line, end_line);
    swaps(
        current,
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
    current: &OwnerSource<'_>,
    owner_file: &Path,
    modules: &ModuleDeclarations,
    name: &str,
    (start_line, end_line): (usize, usize),
    owner_added: bool,
    may_be_enabled: impl FnOnce() -> Option<BTreeSet<String>>,
) -> bool {
    let name = unraw(name);
    let new_source = current.text;
    let Some(functions) = current.functions() else {
        return true;
    };
    let Some(function) = functions.enclosing(name, start_line, end_line) else {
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
    if !cfg_gated(&function) && unique_under(new_source, functions, name, &bare) {
        return false;
    }
    let Some(enabled) = may_be_enabled() else {
        return true;
    };
    !gates_settle(function.syntax(), &enabled, true)
        || functions.named(name).any(|twin| {
            twin.is_none_or(|twin| {
                twin.syntax() != function.syntax()
                    && bare_path(new_source, &twin).as_deref() == Some(bare.as_slice())
                    && !gates_settle(twin.syntax(), &enabled, false)
            })
        })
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

pub(super) fn named_functions<'a>(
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
fn unique_under(source: &str, functions: &Functions, name: &str, bare: &[String]) -> bool {
    let mut found = false;
    for function in functions.named(name) {
        let Some(function) = function else {
            return false;
        };
        if bare_path(source, &function).as_deref() == Some(bare) {
            if found {
                return false;
            }
            found = true;
        }
    }
    found
}

fn node_text<'a>(source: &'a str, node: &SyntaxNode) -> Option<&'a str> {
    let range = node.text_range();
    source.get(usize::from(range.start())..usize::from(range.end()))
}

fn line_of(source: &str, offset: usize) -> Option<usize> {
    Some(1 + source.get(..offset)?.matches('\n').count())
}

/// 1-based first and last line of `node` in `source`.
fn node_lines(source: &str, node: &SyntaxNode) -> Option<(usize, usize)> {
    let range = node.text_range();
    Some((
        line_of(source, usize::from(range.start()))?,
        line_of(source, usize::from(range.end()))?,
    ))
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
fn header_line_ranges(lines: &LineIndex, function: &ast::Fn) -> Option<Vec<(usize, usize)>> {
    enclosing_headers(function)
        .into_iter()
        .map(|(_, start, end)| {
            Some((
                lines.line(start.try_into().ok()?),
                lines.line(end.try_into().ok()?),
            ))
        })
        .collect()
}

/// Whether a `cfg` or `cfg_attr` attribute on the function, an inner
/// attribute of its body, an enclosing item or the file (an inner
/// attribute) may compile it out or change it.
fn cfg_gated(function: &ast::Fn) -> bool {
    cfg_gated_node(function.syntax())
}
