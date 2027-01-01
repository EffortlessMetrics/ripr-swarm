//! Verification-erased source (RIPR-SPEC-0368).
//!
//! Some Rust text exists only for an external verifier. Contract attributes
//! (`#[requires]`, `#[ensures]`, `#[kani::requires]`, ...) state a claim a
//! test never evaluates, and Creusot/Prusti ghost items (`#[logic]` functions,
//! `proof_assert!`, `snapshot!`, `ghost!`, `pearlite!`, `prusti_assert!`,
//! `body_invariant!`) are erased from an ordinary build, so no test can reach
//! or observe them. A changed line of this kind is not a runtime behavior to
//! probe, and "add a co-located test" would be a wrong repair signal for it.
//!
//! Kani verification artifacts (RIPR-SPEC-0373) are the same kind of text. A
//! proof-harness item (`#[kani::proof]`, `#[kani::proof_for_contract(..)]`, or
//! the same path under `cfg_attr`), an item-level `#[cfg(kani)] mod`, and a
//! `#[cfg_attr(kani, kani::requires(..), ..)]` contract are recognised from the
//! text of whichever side holds them, so a harness that a diff only *deletes*
//! (absent from the new-side index) is still known to be verification source.
//! The file behind an out-of-line `#[cfg(kani)] mod name;` (#13736) is
//! resolved by the module-composition pass, which owns declaration-to-file
//! resolution, and every changed line in it is verification source.
//!
//! This module only recognises such lines. Runtime code that merely carries a
//! contract attribute (`#[check(ghost)]`, `#[trusted]`, Prusti `#[pure]`) is
//! not matched and stays ordinary. Matching is lexical and fail-closed: a line
//! that also holds runtime tokens (`#[requires(x)] fn f() {`, a ghost macro in
//! a `let` initialiser) is never classified here.

use super::diff::macro_invocation_extents;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::attributes_define_proof_harness;
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use std::collections::BTreeSet;
use std::path::Path;

/// Specification attributes distinctive enough to trust bare. The runtime
/// `contracts` crate shares these names, so a file that names it is excluded.
const CONTRACT_ATTRIBUTES: &[&str] = &["requires", "ensures", "modifies", "decreases"];

/// Generic words that user code routinely defines as its own attributes; bare,
/// they count only when the file names a verifier crate.
const GATED_CONTRACT_ATTRIBUTES: &[&str] = &["invariant", "variant", "spec"];

/// Items a Creusot build erases outside verification (needs a Creusot path).
const GHOST_ITEM_ATTRIBUTES: &[&str] = &["logic"];

/// Verifier crates an attribute may be spelled through explicitly. Any other
/// prefix (including the runtime `contracts` crate, whose attributes expand to
/// `debug_assert!` a test can observe) names a different macro and is left
/// alone.
const ATTRIBUTE_PREFIXES: &[&str] = &[
    "kani",
    "prusti_contracts",
    "creusot_contracts",
    "creusot_std",
    "flux_rs",
];

/// Which verifier crates a file actually names in code (comments and strings
/// are masked), and whether it names the runtime `contracts` crate.
struct Verifiers {
    creusot: bool,
    any: bool,
    runtime_contracts: bool,
}

impl Verifiers {
    fn of(masked: &str) -> Self {
        let creusot =
            names_crate(masked, "creusot_contracts") || names_crate(masked, "creusot_std");
        let any = creusot
            || names_crate(masked, "prusti_contracts")
            || names_crate(masked, "kani")
            || names_crate(masked, "flux_rs");
        Self {
            creusot,
            any,
            runtime_contracts: names_crate(masked, "contracts"),
        }
    }
}

/// True when `name` appears as a whole identifier in `masked`.
fn names_crate(masked: &str, name: &str) -> bool {
    let ident = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    masked.match_indices(name).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| masked.as_bytes()[i]);
        let after = masked.as_bytes().get(at + name.len()).copied();
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

/// Statement macros whose expansion is empty or dead in an ordinary build.
const GHOST_MACROS: &[&str] = &[
    "proof_assert",
    "pearlite",
    "prusti_assert",
    "prusti_assert_eq",
    "prusti_assert_ne",
    "prusti_assume",
    "body_invariant",
];

/// Names too generic to trust without a Creusot import in the same file.
const CREUSOT_GATED_MACROS: &[&str] = &["snapshot", "ghost"];

/// 1-based lines of `source` that are verification-erased text.
pub(super) fn verification_only_lines(source: &str) -> BTreeSet<usize> {
    let masked = mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
    let mut line_starts = vec![0usize];
    line_starts.extend(
        bytes
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .map(|(at, _)| at + 1),
    );
    let line_of = |at: usize| line_starts.partition_point(|&start| start <= at);
    let line_end = |at: usize| masked[at..].find('\n').map_or(masked.len(), |n| at + n);
    let mut lines = BTreeSet::new();
    let verifiers = Verifiers::of(&masked);
    let mut attributes: Vec<(usize, usize)> = Vec::new();

    for &start in &line_starts {
        let Some(offset) = masked[start..]
            .char_indices()
            .find(|(_, ch)| !ch.is_whitespace() || *ch == '\n')
        else {
            continue;
        };
        let at = start + offset.0;
        if !masked[at..].starts_with("#[") {
            continue;
        }
        let Some(close) = closing_bracket(bytes, at + 1) else {
            continue;
        };
        attributes.push((at, close));
        let Some(name) = attribute_name(&masked[at + 2..close]) else {
            continue;
        };
        if name == "cfg_attr" {
            if is_kani_contract_cfg_attr(&masked[at..=close])
                && masked[close + 1..line_end(close)].trim().is_empty()
            {
                lines.extend(line_of(at)..=line_of(close));
            }
        } else if is_contract(&name, &verifiers) {
            // A runtime token after the `]` keeps the whole line ordinary.
            if masked[close + 1..line_end(close)].trim().is_empty() {
                lines.extend(line_of(at)..=line_of(close));
            }
        } else if is_ghost_item(&name, &verifiers)
            && let Some(end) = item_end(bytes, close + 1)
        {
            lines.extend(line_of(at)..=line_of(end));
        }
    }

    for (start, end) in kani_item_extents(&masked, &attributes) {
        if masked[end + 1..line_end(end)].trim().is_empty() {
            lines.extend(line_of(start)..=line_of(end));
        }
    }

    let creusot_file = verifiers.creusot;
    let names = GHOST_MACROS
        .iter()
        .chain(CREUSOT_GATED_MACROS.iter().filter(|_| creusot_file))
        .copied()
        .collect::<Vec<_>>();
    for (at, end) in macro_invocation_extents(&masked, &names) {
        if end >= masked.len() {
            continue;
        }
        let line_start = line_starts[line_of(at) - 1];
        let leading_blank = masked[line_start..at].trim().is_empty();
        let trailing = masked[end + 1..line_end(end)].trim();
        if leading_blank && matches!(trailing, "" | ";") {
            lines.extend(line_of(at)..=line_of(end));
        }
    }
    lines
}

/// Byte extents (first attribute to closing brace or `;`) of Kani verification
/// items: a proof harness, or a `#[cfg(kani)] mod`. `attributes` are the
/// line-leading `#[..]` spans in source order; consecutive ones form the
/// attribute group of the item that follows. Fail-closed: `cfg(kani)` must be
/// the exact predicate and the gated item must be a module, so `cfg(not(kani))`,
/// `cfg(any(kani, test))` and gated functions stay ordinary.
fn kani_item_extents(masked: &str, attributes: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut extents = Vec::new();
    let mut index = 0;
    while index < attributes.len() {
        let mut last = index;
        while last + 1 < attributes.len()
            && masked[attributes[last].1 + 1..attributes[last + 1].0]
                .trim()
                .is_empty()
        {
            last += 1;
        }
        let group = &attributes[index..=last];
        let (start, group_end) = (group[0].0, group[group.len() - 1].1);
        let texts = group.iter().map(|&(at, close)| &masked[at..=close]);
        // `cfg_attr(kani, kani::proof)` gates only the attribute: the function
        // body is compiled in an ordinary build, so it keeps its probes.
        let harness =
            attributes_define_proof_harness(texts.clone().filter(|text| !is_cfg_attr(text)));
        let kani_mod = texts.clone().any(|text| {
            text.chars()
                .filter(|ch| !ch.is_whitespace())
                .eq("#[cfg(kani)]".chars())
        }) && item_is_module(&masked[group_end + 1..]);
        if (harness || kani_mod)
            && let Some(end) = item_end(masked.as_bytes(), group_end + 1)
        {
            extents.push((start, end));
        }
        index = last + 1;
    }
    extents
}

/// True for a `#[cfg_attr(..)]` attribute.
fn is_cfg_attr(attribute: &str) -> bool {
    let compact: String = attribute.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.starts_with("#[cfg_attr(")
}

/// True when the item text starts with `mod name {` / `mod name;` (optionally
/// `pub`/`pub(..)`).
fn item_is_module(rest: &str) -> bool {
    let header = rest
        .trim_start()
        .split(['{', ';'])
        .next()
        .unwrap_or_default();
    let mut words = header.split_whitespace();
    let first = words.next();
    let first = match first {
        Some(word) if word.starts_with("pub") => {
            if word.starts_with("pub(") && !word.ends_with(')') {
                // `pub(in path)` spans words; skip to the closing one.
                words.find(|w| w.ends_with(')'));
            }
            words.next()
        }
        other => other,
    };
    first == Some("mod")
}

/// `#[cfg_attr(kani, kani::requires(..), kani::ensures(..), ..)]` whose every
/// introduced attribute is a Kani contract: erased from any non-Kani build.
fn is_kani_contract_cfg_attr(attribute: &str) -> bool {
    let compact: String = attribute.chars().filter(|ch| !ch.is_whitespace()).collect();
    let Some(inner) = compact
        .strip_prefix("#[cfg_attr(")
        .and_then(|rest| rest.strip_suffix(")]"))
    else {
        return false;
    };
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0usize, 0usize);
    for (at, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&inner[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[from..]);
    let mut parts = parts.into_iter();
    if parts.next() != Some("kani") {
        return false;
    }
    let introduced: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    !introduced.is_empty()
        && introduced.iter().all(|part| {
            part.split('(')
                .next()
                .and_then(|path| path.strip_prefix("kani::"))
                .is_some_and(|name| CONTRACT_ATTRIBUTES.contains(&name))
        })
}

/// Rebuild the removed side for a whole-file deletion when the changed path has
/// no new-side index entry. The diff parser records that shape as deletion-only
/// hunks whose removed lines are exactly `1..=N` contiguous old-side numbers.
pub(super) fn whole_file_old_source_from_removed_lines(changed: &ChangedFile) -> Option<String> {
    if !changed.added_lines.is_empty() || changed.removed_lines.is_empty() {
        return None;
    }
    let mut lines: Vec<_> = changed.removed_lines.iter().collect();
    lines.sort_by_key(|line| line.line);
    for (expected, line) in (1..=lines.len()).zip(lines.iter()) {
        if line.line != expected {
            return None;
        }
    }
    Some(
        lines
            .into_iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// True when the composition pass placed `path` inside an exact out-of-line
/// `#[cfg(kani)] mod` (#13736), directly or through a Kani-only parent. The
/// whole file is then verification source, the same as the body of an inline
/// `#[cfg(kani)] mod` above: only the Kani verifier compiles it.
pub(crate) fn in_cfg_kani_module(index: &RustIndex, path: &Path) -> bool {
    let files = &index.cfg_kani_module_files;
    if files.contains(path) {
        return true;
    }
    // Same separator-tolerant identity as `find_file_facts`; a non-UTF-8 path
    // fails closed and keeps production probing.
    let Some(target) = path.to_str().map(|text| text.replace('\\', "/")) else {
        return false;
    };
    files.iter().any(|file| {
        file.to_str()
            .is_some_and(|text| text.replace('\\', "/") == target)
    })
}

/// Count of `changed` lines (added, on the new side; removed, on the old side)
/// that are verification-erased text.
pub(crate) fn changed_verification_only_lines(index: &RustIndex, changed: &ChangedFile) -> usize {
    if in_cfg_kani_module(index, &changed.path) {
        return changed.added_lines.len() + changed.removed_lines.len();
    }
    let added = find_file_facts(index, &changed.path)
        .map(|facts| verification_only_lines(&facts.source))
        .unwrap_or_default();
    let removed = super::classify::old_source(index, changed)
        .or_else(|| whole_file_old_source_from_removed_lines(changed))
        .map(|old| verification_only_lines(&old))
        .unwrap_or_default();
    changed
        .added_lines
        .iter()
        .filter(|line| added.contains(&line.new_side_line))
        .count()
        + changed
            .removed_lines
            .iter()
            .filter(|line| removed.contains(&line.line))
            .count()
}

/// Byte offset of the `]` matching the `[` at `open`.
fn closing_bracket(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes[open..].iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The whitespace-free attribute path of `#[path(...)]` / `#[path = ..]`.
fn attribute_name(body: &str) -> Option<String> {
    let path = body
        .trim_start()
        .split(['(', '=', '[', '{'])
        .next()?
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>();
    (!path.is_empty()).then_some(path)
}

/// Split `path` into its crate prefix (empty when bare) and attribute name.
/// `None` when the prefix is not a recognised verifier crate.
fn split_path(path: &str) -> Option<(&str, &str)> {
    let (prefix, name) = path.rsplit_once("::").unwrap_or(("", path));
    (prefix.is_empty() || ATTRIBUTE_PREFIXES.contains(&prefix)).then_some((prefix, name))
}

fn is_contract(path: &str, verifiers: &Verifiers) -> bool {
    let Some((prefix, name)) = split_path(path) else {
        return false;
    };
    if !prefix.is_empty() {
        return CONTRACT_ATTRIBUTES.contains(&name) || GATED_CONTRACT_ATTRIBUTES.contains(&name);
    }
    (CONTRACT_ATTRIBUTES.contains(&name) && !verifiers.runtime_contracts)
        || (GATED_CONTRACT_ATTRIBUTES.contains(&name)
            && verifiers.any
            && !verifiers.runtime_contracts)
}

fn is_ghost_item(path: &str, verifiers: &Verifiers) -> bool {
    let Some((prefix, name)) = split_path(path) else {
        return false;
    };
    GHOST_ITEM_ATTRIBUTES.contains(&name) && (!prefix.is_empty() || verifiers.creusot)
}

/// Byte offset of the last byte of the item that starts at `from`: the `;` of
/// a bodyless item or the `}` closing its body. Attributes between the
/// annotation and the item are skipped over as part of the scan.
fn item_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes[from..].iter().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return Some(from + offset),
            b'{' if depth == 0 => {
                let mut braces = 0usize;
                for (inner, byte) in bytes[from + offset..].iter().enumerate() {
                    match byte {
                        b'{' => braces += 1,
                        b'}' => {
                            braces = braces.saturating_sub(1);
                            if braces == 0 {
                                return Some(from + offset + inner);
                            }
                        }
                        _ => {}
                    }
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
