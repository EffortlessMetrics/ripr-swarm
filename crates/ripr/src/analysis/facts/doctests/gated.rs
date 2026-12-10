//! Doc examples left unread because of a cfg gate (#14935).
//!
//! The doctest admission refuses an example whose item carries a
//! `#[cfg(..)]` it cannot prove true or any `#[cfg_attr(..)]` between the
//! comment and the item. Such an example is still a test rustdoc may run:
//! anyhow wraps its nightly-only examples in
//! `#[cfg_attr(not(error_generic_member_access), doc = "# _ = stringify! {")]`
//! and runs them for real when that cfg is on. A changed function compiled
//! only under the same cfg is then checked by tests ripr never read, so a
//! "no test is seen calling this" reading of it is not a gap claim ripr can
//! make (`classify::gated_doctest`).
//!
//! This pass records, per doctested library root, the custom cfg names that
//! gate a refused runnable fenced example:
//!
//! - a `#[cfg_attr(P, doc = "..")]` line inside an open runnable fence (the
//!   shape that stubs the example out per configuration) contributes the
//!   names `not(P)` requires on: `not(x)` stubs the example when `x` is off
//!   and so runs it only when `x` is on, while `cfg_attr(x, ..)` runs it only
//!   when `x` is off and contributes nothing;
//! - an unprovable `#[cfg(P)]` after a runnable fence and before its item
//!   contributes the names `P` requires on, since the example is compiled
//!   only then.
//!
//! A name is required on when every combinator above it is a conjunction
//! once negations are pushed inward (`all(..)`, or `any(..)` under an odd
//! number of `not(..)`) and an even number of `not(..)` encloses it, so
//! `not(all(not(x), y))`, which is `x || not(y)`, requires nothing. Only a
//! document on a public production function counts, as for the admission
//! itself: rustdoc compiles no example inside a `#[cfg(test)]` module.
//!
//! Only custom names count, the ones a build script or `RUSTFLAGS` sets
//! (`error_generic_member_access`). `key = "value"` pairs (`feature`,
//! `target_os`) and built-in names (`unix`, `windows`, `debug_assertions`,
//! `target_*`, ..) gate ordinary code everywhere, so sharing one says nothing
//! about whether an example exercises the owner. A `cfg_attr` that adds no
//! doc text (`derive(Serialize)`, `doc(cfg(..))` under `docsrs`) does not
//! change what the example runs. A gate on an enclosing `mod` or `impl` of the
//! example is not collected here (that refusal keeps today's reading).

use super::{
    AttributeCfgFamily, attribute_cfg_family, attribute_path_and_optional_args,
    between_doc_and_item_cfg_refuses, is_between_doc_and_item, outer_doc_text, runnable_fence,
    split_top_level_operands,
};
use std::collections::BTreeSet;

/// Built-in cfg names rustc or Cargo set, and the build flags ripr models
/// itself. Every `target_*` name is built in too.
const BUILT_IN_NAMES: [&str; 13] = [
    "all",
    "any",
    "not",
    "test",
    "doctest",
    "docsrs",
    "unix",
    "windows",
    "debug_assertions",
    "miri",
    "proc_macro",
    "overflow_checks",
    "ub_checks",
];

/// The custom cfg names that gate each refused runnable fenced doc example in
/// `source`, keyed by the 1-based line of the item the document ends at. A
/// document is the `///` runs and the attribute, blank and comment lines
/// between them, up to its item.
pub(super) fn refused_example_gate_atoms(
    source: &str,
    defaults: Option<&BTreeSet<String>>,
) -> Vec<(usize, BTreeSet<String>)> {
    let mut found = Vec::new();
    if !source.contains("```") {
        return found;
    }
    let mut atoms = BTreeSet::new();
    // `open`: a fence is open, and `open_runnable`: that fence is runnable;
    // `seen_runnable`: a runnable fence opened anywhere in this document.
    let (mut in_document, mut open, mut open_runnable, mut seen_runnable) =
        (false, false, false, false);
    for (index, line) in source.lines().enumerate() {
        if let Some(text) = outer_doc_text(line) {
            in_document = true;
            if let Some(info) = text.trim_start().strip_prefix("```") {
                if open {
                    (open, open_runnable) = (false, false);
                } else {
                    open = true;
                    open_runnable = runnable_fence(info.trim());
                    seen_runnable |= open_runnable;
                }
            }
            continue;
        }
        if in_document && is_between_doc_and_item(line) {
            let trimmed = line.trim_start();
            if between_doc_and_item_cfg_refuses(trimmed, defaults) {
                atoms.extend(example_gate_atoms(trimmed, open_runnable, seen_runnable));
            }
            continue;
        }
        // The item line, or code outside any document, ends the document.
        if !atoms.is_empty() {
            found.push((index + 1, std::mem::take(&mut atoms)));
        }
        (in_document, open, open_runnable, seen_runnable) = (false, false, false, false);
    }
    found
}

/// The custom names a refusing attribute contributes on the example side (see
/// the module docs): a doc-text `cfg_attr` inside an open runnable fence gives
/// the names the negation of its predicate requires on; a `cfg` after a
/// runnable fence gives the names it requires on.
fn example_gate_atoms(
    attribute: &str,
    open_runnable: bool,
    seen_runnable: bool,
) -> BTreeSet<String> {
    let trimmed = attribute.trim();
    let Some((_, Some(args))) = attribute_path_and_optional_args(trimmed) else {
        return BTreeSet::new();
    };
    match attribute_cfg_family(trimmed) {
        AttributeCfgFamily::Cfg if seen_runnable => required_names(args, false),
        AttributeCfgFamily::CfgAttr if open_runnable => split_top_level_operands(args)
            .filter(|operands| {
                operands.iter().skip(1).any(|operand| {
                    let compact: String = operand.split_whitespace().collect();
                    compact.starts_with("doc=")
                })
            })
            .and_then(|operands| operands.first().copied())
            .map(|predicate| required_names(predicate, true))
            .unwrap_or_default(),
        _ => BTreeSet::new(),
    }
}

/// The custom cfg names a `#[cfg(P)]` gate on an owner requires on
/// (`error_generic_member_access`), as the module docs define it. An owner behind `#[cfg(not(x))]` is compiled when `x`
/// is off, and one behind `#[cfg(any(x, y))]` with only `y` on, so neither is
/// compiled only in the build that runs an example needing `x`. Any other
/// attribute, or text that does not read, has none.
pub(crate) fn owner_gate_atoms(attribute: &str) -> BTreeSet<String> {
    let trimmed = attribute.trim();
    let Some((_, Some(args))) = attribute_path_and_optional_args(trimmed) else {
        return BTreeSet::new();
    };
    if !matches!(attribute_cfg_family(trimmed), AttributeCfgFamily::Cfg) {
        return BTreeSet::new();
    }
    required_names(args, false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Not,
    All,
    Any,
    Other,
}

/// The custom bare names `predicate` requires on, or `not(predicate)` when
/// `negated`: every enclosing combinator is a conjunction once negations are
/// pushed inward, and an even number of `not(..)` encloses the name. An
/// unknown combinator requires nothing. `key = "value"` pairs and built-in
/// names are skipped.
fn required_names(predicate: &str, negated: bool) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let chars: Vec<char> = predicate.chars().collect();
    let mut groups: Vec<Group> = Vec::new();
    let mut pending = Group::Other;
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        if ch == '"' {
            at = skip_literal(&chars, at);
            pending = Group::Other;
            continue;
        }
        if ch == '(' {
            groups.push(pending);
            pending = Group::Other;
            at += 1;
            continue;
        }
        if ch == ')' {
            groups.pop();
            at += 1;
            continue;
        }
        if !(ch.is_alphabetic() || ch == '_') {
            if !ch.is_whitespace() {
                pending = Group::Other;
            }
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
            at += 1;
        }
        let name: String = chars[start..at].iter().collect();
        pending = match name.as_str() {
            "not" => Group::Not,
            "all" => Group::All,
            "any" => Group::Any,
            _ => Group::Other,
        };
        let mut next = at;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        if chars.get(next) == Some(&'=') {
            // A `key = "value"` pair (`feature`, `target_os`): skip its value.
            continue;
        }
        if BUILT_IN_NAMES.contains(&name.as_str()) || name.starts_with("target_") {
            continue;
        }
        if required_through(&groups, negated) {
            names.insert(name);
        }
    }
    names
}

/// Whether a name nested in `groups` (outermost first) is required on, as
/// `required_names` defines it.
fn required_through(groups: &[Group], negated: bool) -> bool {
    let mut odd = negated;
    for group in groups {
        match (group, odd) {
            (Group::Not, _) => odd = !odd,
            (Group::All, false) | (Group::Any, true) => {}
            _ => return false,
        }
    }
    !odd
}

/// The index just past the string literal opening at `open`.
fn skip_literal(chars: &[char], open: usize) -> usize {
    let mut at = open + 1;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 2,
            '"' => return at + 1,
            _ => at += 1,
        }
    }
    chars.len()
}

#[cfg(test)]
mod tests;
