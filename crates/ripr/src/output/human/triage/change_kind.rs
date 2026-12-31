//! Which kind of change leads among equal possible gaps (#21212).
//!
//! `Start here` uses this only between possible gaps that tie on every key
//! before file path and line number. Those ties are common, and the line that
//! stands first in the first file used to win them.
//!
//! A changed condition comes first: a moved boundary that no test reaches is
//! the gap a developer wants to see. A changed field value comes next. That
//! step is measured on merged pull requests of open source projects, by
//! breaking changed lines and running the projects' own tests. RIPR-SPEC-0122
//! records the counts, and the orders that were tried and dropped.

use crate::domain::{ExposureClass, Finding, ProbeFamily};

const CONDITION: u8 = 0;
const FIELD: u8 = 1;
const OTHER: u8 = 2;

/// The place of `finding`'s kind of change. A finding that names no possible
/// gap has no place of its own: only gaps were measured.
pub(super) fn change_kind_rank(finding: &Finding) -> u8 {
    if !matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    ) || is_changed_label(finding)
    {
        return OTHER;
    }
    match finding.probe.family {
        ProbeFamily::Predicate => CONDITION,
        ProbeFamily::FieldConstruction => FIELD,
        _ => OTHER,
    }
}

/// `title: "New"`: a field that holds a fixed text before and after. Such a
/// label is rarely the first test to write. The Python preview reads a
/// dictionary entry as a condition, so this comes before the family. Only Rust findings carry the old
/// line; without one the new text decides.
fn is_changed_label(finding: &Finding) -> bool {
    let probe = &finding.probe;
    let new = probe.after.as_deref().unwrap_or(&probe.expression);
    holds_fixed_text(new) && probe.before.as_deref().is_none_or(holds_fixed_text)
}

/// Whether the value in `name: value` or `place.name = value` is one string
/// literal without a field to fill in.
fn holds_fixed_text(line: &str) -> bool {
    let Some(at) = line.find([':', '=']) else {
        return false;
    };
    // `mode != "new"` compares; it holds no value.
    if line
        .get(..at)
        .is_some_and(|name| name.ends_with(['!', '<', '>']))
    {
        return false;
    }
    let value = line
        .get(at + 1..)
        .unwrap_or_default()
        .trim()
        .trim_end_matches([',', ';'])
        .trim_end();
    let value = [".to_string()", ".to_owned()", ".into()"]
        .iter()
        .find_map(|ending| value.strip_suffix(ending))
        .unwrap_or(value);
    let mut inner = value.chars();
    let (first, last) = (inner.next(), inner.next_back());
    matches!(first, Some('"' | '\'' | '`'))
        && first == last
        && !inner.as_str().contains("${")
        && !inner.any(|character| Some(character) == first)
}

#[cfg(test)]
mod tests;
