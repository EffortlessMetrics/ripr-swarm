//! #5305: an inserted guard whose only statement is an inserted
//! `return Err(..);`.
//!
//! ```text
//! +    if text.starts_with('-') {
//! +        return Err(AmountError::Negative(0));
//! +    }
//! ```
//!
//! `starts_with('-')` compares no value a test literal can equal, so the
//! predicate lens read the guard as `infection_unknown` even where a test
//! asserts exactly the error the guard returns. The guard and its return are
//! one behavior: a test tied to the returned value ran the return, so its
//! input made the condition true.
//!
//! This module only recognizes the shape and names the return's own probe.
//! The classifier reads that probe in full, and credits the guard only when
//! the return is `exposed`, its owner pin establishes that no other exit
//! returns the same error, and that pin matched an assertion on the owner's
//! own call. The guard is never read better than its return.
//!
//! The condition must be one `starts_with`, `ends_with`, `contains` or
//! `is_empty` call on a plain name, optionally negated, with a literal
//! argument. A comparison keeps its own boundary reading, which can name an
//! input the tests do not try.

use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::FunctionSummary;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId};

/// The `error_path` probe of the return an inserted guard holds, when
/// `probe` is that guard's predicate and the diff removes nothing from the
/// owner. `None` for every other shape.
pub(in crate::analysis) fn inserted_guard_return_probe(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
) -> Option<Probe> {
    if probe.family != ProbeFamily::Predicate || probe.before.is_some() {
        return None;
    }
    let line = probe.location.line;
    let removes_from_owner = changed
        .removed_lines
        .iter()
        .any(|removed| (owner.start_line..=owner.end_line).contains(&removed.new_side_line));
    if removes_from_owner || line + 2 > owner.end_line {
        return None;
    }
    let added = |at: usize| {
        changed
            .added_lines
            .iter()
            .find(|added| added.new_side_line == at)
            .map(|added| added.text.trim())
    };
    let head = added(line)?;
    let body = added(line + 1)?;
    if added(line + 2)? != "}" {
        return None;
    }
    // A comment could hide part of either line.
    if [head, body]
        .iter()
        .any(|text| text.contains("//") || text.contains("/*") || text.contains("*/"))
    {
        return None;
    }
    let condition = head.strip_prefix("if ")?.strip_suffix('{')?.trim();
    if condition != probe.expression.trim() || !is_plain_text_test(condition) {
        return None;
    }
    let returned = body.strip_suffix(';')?;
    let masked = mask_comments_and_strings(returned);
    if !masked.starts_with("return Err(") || masked.contains([';', '{', '}', '?']) {
        return None;
    }
    let family = ProbeFamily::ErrorPath;
    let mut location = probe.location.clone();
    location.line = line + 1;
    Some(Probe {
        id: ProbeId(format!("{}:guarded_return", probe.id.0)),
        location,
        owner: probe.owner.clone(),
        delta: DeltaKind::Value,
        before: None,
        after: Some(returned.to_string()),
        before_condition: None,
        expression: returned.to_string(),
        expected_sinks: crate::analysis::probes::expected_sinks(returned, &family),
        required_oracles: crate::analysis::probes::required_oracles(returned, &family),
        family,
    })
}

/// Whether `condition` is `name.method(literal)`, optionally negated, for
/// one of the text tests the module documentation lists.
fn is_plain_text_test(condition: &str) -> bool {
    let call = condition.strip_prefix('!').unwrap_or(condition);
    let Some((receiver, rest)) = call.split_once('.') else {
        return false;
    };
    let Some((method, argument)) = rest
        .split_once('(')
        .and_then(|(method, rest)| Some((method, rest.strip_suffix(')')?)))
    else {
        return false;
    };
    let is_name = !receiver.is_empty()
        && receiver != "self"
        && !receiver.starts_with(|ch: char| ch.is_ascii_digit())
        && receiver
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    is_name
        && match method {
            "is_empty" => argument.is_empty(),
            "starts_with" | "ends_with" | "contains" => is_quoted_literal(argument),
            _ => false,
        }
}

/// Whether `argument` is one string or char literal and nothing else.
fn is_quoted_literal(argument: &str) -> bool {
    ['"', '\''].iter().any(|quote| {
        argument
            .strip_prefix(*quote)
            .and_then(|rest| rest.strip_suffix(*quote))
            .is_some_and(|inner| !inner.is_empty() && !inner.contains([*quote, '\\']))
    })
}

#[cfg(test)]
mod tests {
    use super::is_plain_text_test;

    #[test]
    fn only_one_text_test_with_a_literal_argument_is_read() {
        for condition in [
            "text.starts_with('-')",
            "!text.ends_with(\"kb\")",
            "text.contains(\", \")",
            "text.is_empty()",
        ] {
            assert!(is_plain_text_test(condition), "{condition}");
        }
        for condition in [
            "text.len() > 3",
            "text == \"-\"",
            "text.starts_with(prefix)",
            "text.starts_with('-') && strict",
            "text.contains(\"a\") || text.contains(\"b\")",
            "self.text.is_empty()",
            "text.trim().is_empty()",
            "is_empty(text)",
            "text.is_empty() == strict",
        ] {
            assert!(!is_plain_text_test(condition), "{condition}");
        }
    }
}
