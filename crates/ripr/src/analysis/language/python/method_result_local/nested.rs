//! Members inside a changed dict or keyword-call value (#19685).
//!
//! `response["outer"]["b"]` reads one member of the changed `outer` value.
//! It observes the change only when that member is one the changed line
//! re-values. This module lists those member paths for dict literals and
//! keyword calls it can read on both versions of the line. Anything else
//! (a spread, a comprehension, a computed key, a positional argument) lists
//! nothing, so a narrower read below that selector is not credited.

use super::super::discriminators::{
    python_keyword_argument_parts, split_python_constructor_call, top_level_colon,
    top_level_python_segments,
};
use super::{attribute_selector, literal_key};

/// Joins a selector and one member below it. A unit separator cannot appear
/// in a literal key the readers accept, so paths never collide with a key.
const PATH_SEPARATOR: char = '\u{1f}';

/// Nesting deeper than this lists nothing more.
const MAX_DEPTH: usize = 8;

/// The path of `member` below `parent`.
pub(super) fn member_path(parent: &str, member: &str) -> String {
    format!("{parent}{PATH_SEPARATOR}{member}")
}

/// The named members of a dict literal or keyword call, with their value
/// text, in source order. `None` when the value is neither, or when any
/// member of a dict cannot be read as a literal key.
pub(super) fn value_members(value: &str) -> Option<Vec<(String, String)>> {
    let value = value.trim();
    let mut members = Vec::new();
    if let Some(body) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
        for segment in top_level_python_segments(body) {
            if segment.is_empty() {
                continue;
            }
            let colon = top_level_colon(segment)?;
            let key = literal_key(&segment[..colon])?;
            members.push((key, segment[colon + 1..].trim().to_string()));
        }
    } else {
        let (_, args) = split_python_constructor_call(value)?;
        for segment in top_level_python_segments(args) {
            if let Some((name, member)) = python_keyword_argument_parts(segment) {
                // Read by key (a `dict(..)` call) or by attribute (#18742).
                members.push((name.to_string(), member.to_string()));
                members.push((attribute_selector(name), member.to_string()));
            }
        }
    }
    (!members.is_empty()).then_some(members)
}

/// Adds to `paths` the path of every member below `parent` whose value
/// differs between `new_value` and `old_value` (added, removed or
/// re-valued), and the same for the members inside those.
pub(super) fn push_changed_member_paths(
    parent: &str,
    new_value: &str,
    old_value: &str,
    paths: &mut Vec<String>,
) {
    push_changed_members(parent, new_value, old_value, paths, 0);
}

fn push_changed_members(
    parent: &str,
    new_value: &str,
    old_value: &str,
    paths: &mut Vec<String>,
    depth: usize,
) {
    if depth >= MAX_DEPTH {
        return;
    }
    let (Some(new), Some(old)) = (value_members(new_value), value_members(old_value)) else {
        return;
    };
    let find = |members: &[(String, String)], key: &str| {
        members
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    };
    let mut push = |path: String| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    for (key, value) in &new {
        let old_value = find(&old, key);
        if old_value.as_deref() == Some(value.as_str()) {
            continue;
        }
        let path = member_path(parent, key);
        push(path.clone());
        if let Some(old_value) = old_value {
            let mut inner = Vec::new();
            push_changed_members(&path, value, &old_value, &mut inner, depth + 1);
            for path in inner {
                push(path);
            }
        }
    }
    for (key, _) in &old {
        if find(&new, key).is_none() {
            push(member_path(parent, key));
        }
    }
}
