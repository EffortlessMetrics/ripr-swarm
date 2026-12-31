//! #20413: result-side variants of a changed match arm that the owner also
//! yields somewhere else.
//!
//! The token rule in `reveal` confirms an arm when an assertion names a
//! variant spelled on the arm's line. For a variant in the arm's pattern
//! (`Mode::Frozen => ..`) that names the arm. For a variant in the arm's
//! result (`1 => Unit::Byte,`) it names only the value, and another arm or
//! return site of the owner may yield the same one: `assert_eq!(f(2),
//! Unit::Byte)` beside `2 => Unit::Byte` says nothing about a removed
//! `1 => Unit::Byte`. This module lists the result-side variants the owner
//! spells outside the arm, so that rule can leave them out. It only
//! withholds a confirmation; it never names an arm a test selects.

use super::{FunctionSummary, find_fat_arrow, mask_comments_and_strings, whole_word_offsets};
use crate::domain::{Probe, ProbeFamily};

/// The variants (`Byte` of `Unit::Byte`) spelled only on the result side of
/// the `match_arm` probe's `pattern => result` that `owner`'s body also
/// spells outside this arm. A removed arm is in no line of the body, so
/// every spelling there is another site; an arm the body still holds is
/// counted once per spelling on its own line. A probe with no `=>` on its
/// line, or of another family, lists nothing.
pub(in crate::analysis) fn shared_result_variants(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Vec<String> {
    if probe.family != ProbeFamily::MatchArm {
        return Vec::new();
    }
    let masked = mask_comments_and_strings(&probe.expression);
    let Some(arrow) = find_fat_arrow(&probe.expression) else {
        return Vec::new();
    };
    let (Some(pattern), Some(result)) = (masked.get(..arrow), masked.get(arrow + 2..)) else {
        return Vec::new();
    };
    let body = mask_comments_and_strings(&owner.body);
    // The arm's own line, when the new-side body still holds it.
    let own_line = probe
        .after
        .as_ref()
        .and_then(|_| probe.location.line.checked_sub(owner.start_line))
        .and_then(|line| body.lines().nth(line));
    let mut shared = Vec::new();
    for variant in path_tail_names(result) {
        if shared.contains(&variant) || !whole_word_offsets(pattern, &variant).is_empty() {
            continue;
        }
        let own = own_line.map_or(0, |line| whole_word_offsets(line, &variant).len());
        if whole_word_offsets(&body, &variant).len() > own {
            shared.push(variant);
        }
    }
    shared
}

/// Every identifier that directly follows a `::` in `text`.
fn path_tail_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("::") {
        rest = &rest[at + 2..];
        let end = rest
            .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .unwrap_or(rest.len());
        if end > 0 {
            names.push(rest[..end].to_string());
        }
        rest = &rest[end..];
    }
    names
}

#[cfg(test)]
mod tests;
