//! A forwarded owner parameter dropped or replaced by `None` (#17976).
//!
//! `return loads(text, parse_float=parse_float)` to `return loads(text)` changes
//! behavior only for a call that passes `parse_float` to the owner: a call that
//! omits it forwards the owner's default on the old line and the callee's
//! default on the new one, which tests cannot tell apart unless those defaults
//! differ. A strong oracle on calls that all omit the parameter therefore
//! cannot separate the two lines.
//! This is the mirror of `changed_default_overridden_params`: that gate
//! withholds `exposed` when every test binds a changed default, this one when
//! no test binds a changed forwarding.
//!
//! The rule is a whitelist. It applies only when the old and new line are the
//! same call spelled the same outside its argument list, and the arguments
//! differ only by dropping `p` / `name=p`, or replacing it with `None` /
//! `name=None` when the owner's default for `p` is literally `None` (otherwise
//! a test that omits `p` already sees the change), where `p` is a defaulted
//! parameter of a free-function owner.
//! Anything else keeps the ordinary verdict. Inside that shape the credit has
//! to be earned: `exposed` stays only when some strong related call provably
//! binds a dropped parameter. A call this reader cannot account for
//! (`**options`, an alias it cannot resolve) is not counted as binding, so the
//! result is a weaker class, never a false `exposed`.

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::no_behavior::{
    ChangedDefaultParam, analyze_call_args, call_arglists_with_offsets, call_segment_keyword_name,
    matching_call_paren, split_top_level_args,
};
use super::positional_only_marker::owner_call_spellings;
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::{OwnerKind, PythonOwner};
use crate::domain::OracleStrength;

/// The owner parameters whose forwarding the edit drops or nulls, when the two
/// lines are the same call apart from that. None for any other edit.
pub(super) fn forwarded_param_edit(
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
) -> Option<Vec<ChangedDefaultParam>> {
    if matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    let (old_prefix, old_args, old_suffix) = split_call(old_line.trim())?;
    let (new_prefix, new_args, new_suffix) = split_call(new_line.trim())?;
    if old_prefix != new_prefix || old_suffix != new_suffix {
        return None;
    }
    let old_segments = segments(old_args)?;
    let new_segments = segments(new_args)?;
    let mut forwarded: Vec<&str> = Vec::new();
    let mut nulled = false;
    if new_segments.len() == old_segments.len() {
        for (old, new) in old_segments.iter().zip(&new_segments) {
            if old == new {
                continue;
            }
            let (old_key, old_value) = key_value(old);
            let (new_key, new_value) = key_value(new);
            if old_key != new_key || new_value != "None" || old_value == "None" {
                return None;
            }
            forwarded.push(old_value);
            nulled = true;
        }
    } else if new_segments.len() < old_segments.len() {
        // The new list is the old one minus whole arguments. Only a keyword
        // argument, or the last positional one, can leave without moving the
        // arguments after it.
        let mut next_new = 0usize;
        let last_positional = old_segments
            .iter()
            .rposition(|segment| call_segment_keyword_name(segment).is_none());
        for (position, old) in old_segments.iter().enumerate() {
            if new_segments.get(next_new) == Some(old) {
                next_new += 1;
                continue;
            }
            let droppable =
                call_segment_keyword_name(old).is_some() || last_positional == Some(position);
            if !droppable {
                return None;
            }
            forwarded.push(key_value(old).1);
        }
        if next_new != new_segments.len() {
            return None;
        }
    } else {
        return None;
    }
    if forwarded.is_empty() {
        return None;
    }
    let mut params = Vec::new();
    for value in forwarded {
        let (index, declared) = owner
            .parameters
            .iter()
            .enumerate()
            .find(|(_, declared)| declared.name == value)?;
        let default = declared.default.as_deref()?;
        // A `None` replacement differs from the old forward whenever the owner's
        // default is not `None`: a test that omits the parameter sees it.
        if nulled && default.trim() != "None" {
            return None;
        }
        params.push(ChangedDefaultParam {
            name: declared.name.clone(),
            index,
            positionally_bindable: !declared.keyword_only,
            keyword_bindable: !declared.positional_only,
        });
    }
    Some(params)
}

/// The dropped or nulled forwarded parameters when no strong related test
/// calls the owner binding one of them. None when the edit is not this shape or
/// a strong related call binds a parameter the edit stops forwarding.
pub(super) fn forwarded_param_gap(
    old_line_text: Option<&str>,
    new_line_text: &str,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    mock_pins_changed_call: bool,
) -> Option<Vec<String>> {
    let old_line_text = old_line_text?;
    let params = forwarded_param_edit(old_line_text, new_line_text, owner)?;
    // A mock assertion pinning every argument of the changed call sees a
    // dropped argument (`send("bob", urgent=False)` vs `send("bob")`). It does
    // not see a `None` replacement: that edit needs the owner's default to be
    // `None`, so a test that omits the parameter makes the same call before and
    // after.
    if mock_pins_changed_call && drops_an_argument(old_line_text, new_line_text) {
        return None;
    }
    let binds = related_candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle()
            && select_relevant_assertion(&candidate.test.assertions, Some(focus))
                .assertion()
                .is_some_and(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                })
            // Only free calls and module receivers resolved to the owner count:
            // a bare `.name(` attribute call can be another library's function
            // (`json.load(fp, parse_float=str)`) and must not credit the owner.
            && owner_call_spellings(candidate, owner)
                .iter()
                .filter(|(_, method_call)| !method_call)
                .filter(|(callee, _)| bare_name_is_the_owner(candidate, owner, callee))
                .any(|(callee, method_call)| {
                    call_arglists_with_offsets(&candidate.test.body_text, callee, *method_call)
                        .into_iter()
                        .filter_map(|(_, arglist)| analyze_call_args(arglist))
                        .any(|shape| params.iter().any(|param| shape.binds(param)))
                })
    });
    (!binds).then(|| params.into_iter().map(|param| param.name).collect())
}

/// Whether the new call passes fewer arguments than the old one.
fn drops_an_argument(old_line: &str, new_line: &str) -> bool {
    let count = |line: &str| {
        split_call(line.trim())
            .and_then(|(_, args, _)| segments(args))
            .map(|segments| segments.len())
    };
    matches!((count(old_line), count(new_line)), (Some(old), Some(new)) if new < old)
}

/// False for the owner's bare name when the test imports that name only from
/// somewhere else (`from json import load`); the call then runs another
/// function, whatever arguments it binds.
fn bare_name_is_the_owner(
    candidate: &PythonRelatedCandidate<'_>,
    owner: &PythonOwner,
    callee: &str,
) -> bool {
    if callee != owner.name {
        return true;
    }
    let imports_the_name = candidate
        .test
        .imports
        .iter()
        .any(|import| import.alias == owner.name);
    !imports_the_name
        || owner_module_callees(candidate.test, owner)
            .iter()
            .any(|c| c == callee)
}

/// `prefix`, argument text and `suffix` of the first call on the line, or None
/// when the first parenthesis does not follow an identifier or does not close.
fn split_call(line: &str) -> Option<(&str, &str, &str)> {
    let open = line.find('(')?;
    let prefix = &line[..open];
    if prefix.contains(['"', '\''])
        || !prefix
            .chars()
            .next_back()
            .is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
    {
        return None;
    }
    let close = matching_call_paren(line, open)?;
    Some((prefix, &line[open + 1..close], &line[close + 1..]))
}

/// The trimmed argument segments; None for a splat or an inline comment.
fn segments(args: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for segment in split_top_level_args(args) {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if segment.starts_with('*') || segment.contains('#') {
            return None;
        }
        out.push(segment);
    }
    Some(out)
}

/// `(Some(name), value)` for `name=value`, `(None, segment)` otherwise.
fn key_value(segment: &str) -> (Option<&str>, &str) {
    match call_segment_keyword_name(segment) {
        Some(name) => (
            Some(name),
            segment.split_once('=').map_or(segment, |(_, v)| v).trim(),
        ),
        None => (None, segment),
    }
}
