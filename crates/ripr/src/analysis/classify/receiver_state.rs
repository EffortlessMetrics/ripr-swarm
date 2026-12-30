//! RIPR-SPEC-0240: an exact check of the object a method changes is not a
//! missing assertion (#22603).
//!
//! `headers.retain(keep); assert_eq!(headers["te"], "trailers");` calls a
//! `&mut self` method that returns nothing, so the object is the only place its
//! result can show, and the test compares what the object holds. ripr does not
//! follow the change through the object, so it cannot say whether the
//! comparison would notice it. The gap is withheld as `static_unknown`; no
//! credit follows.
//!
//! The reading is closed. The method returns nothing and the test calls it
//! directly, as a statement of its own on a local; a later exact assertion of
//! the test body reads that local, and no other statement in between names it.
//! A count or a status (`headers.len()`), a field the method does not name and a
//! getter that reads only such fields are another part of the object, so they
//! keep the gap. So does a finding that already names what is missing, and a
//! changed match arm, which a test of a sibling arm does not run (#5432).

use super::gap_admission::{has_count_or_status_projection, is_ignored, names, withhold_gap};
use super::reveal::NO_ASSERTION_NAMES_THE_CHANGE;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionFact, FunctionImplContext, OracleFact, TestFact};
use crate::analysis::rust_index::RustIndex;
use crate::domain::*;

const LIMIT: StaticLimitKind = StaticLimitKind::RustReceiverStateUnresolved;
const FIRST_UNRESOLVED_EDGE: &str =
    "whether the part of the object the test compares depends on the changed code";
const JUDGED_TEST_LIMIT: usize = 3;

/// Withhold the gap when a related test compares the object the owner changed.
/// Returns `true` when the finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_receiver_state_gap(
    finding: &mut Finding,
    index: &RustIndex,
) -> bool {
    if finding.class != ExposureClass::WeaklyExposed
        || finding.static_limit_kind.is_some()
        || !matches!(
            finding.probe.family,
            ProbeFamily::CallDeletion | ProbeFamily::SideEffect | ProbeFamily::FieldConstruction
        )
        || !finding.activation.missing_discriminators.is_empty()
        || finding.ripr.reveal.discriminate.summary != NO_ASSERTION_NAMES_THE_CHANGE
    {
        return false;
    }
    let line = finding.probe.location.line;
    let Some(owner) = index.functions().iter().find(|function| {
        Some(&function.id) == finding.probe.owner.as_ref()
            && (function.start_line..=function.end_line).contains(&line)
    }) else {
        return false;
    };
    let owner_body = mask_comments_and_strings(&owner.body);
    if !changes_only_its_receiver(&owner_body) {
        return false;
    }
    let judged: Vec<String> = finding
        .related_tests
        .iter()
        .filter(|row| row.relation_reason == Some(RelationReason::DirectOwnerCall))
        .filter_map(|row| {
            let test = index.tests().iter().find(|test| {
                test.name == row.name && test.file == row.file && test.start_line == row.line
            })?;
            let assertion = (!is_ignored(test))
                .then(|| compares_receiver_after(test, owner, &owner_body, index))
                .flatten()?;
            Some(format!(
                "`{}` ({}:{})",
                row.name,
                row.file.display().to_string().replace('\\', "/"),
                assertion.line
            ))
        })
        .take(JUDGED_TEST_LIMIT)
        .collect();
    if judged.is_empty() {
        return false;
    }
    let next_step = format!(
        "{} calls `{name}` and then compares the same object with an exact assertion. ripr does not follow this change through the object, so it does not report a gap. Undo the changed line and run that test; add a test only if it still passes.",
        judged.join(", "),
        name = owner.name,
    );
    withhold_gap(finding, LIMIT, FIRST_UNRESOLVED_EDGE, next_step, &judged);
    true
}

/// Whether the signature takes `&mut self` and returns nothing.
fn changes_only_its_receiver(owner_body: &str) -> bool {
    let Some((signature, _)) = owner_body.split_once('{') else {
        return false;
    };
    // The parameter list ends at the parenthesis that closes the first one;
    // a `->` in the generics or in a parameter's type is not the method's.
    let Some(open) = signature
        .find("&mut self")
        .and_then(|at| signature[..at].rfind('('))
    else {
        return false;
    };
    let Some(close) = closing(signature, open) else {
        return false;
    };
    !signature[close..].contains("->")
        || signature[close..]
            .split_once("where")
            .is_some_and(|(result, _)| !result.contains("->"))
}

/// The offset of the bracket that closes the one at `open`.
fn closing(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, character) in text[open..].char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The first exact assertion of `test` that compares what the receiver of a
/// call of `owner` holds after it.
fn compares_receiver_after<'t>(
    test: &'t TestFact,
    owner: &FunctionFact,
    owner_body: &str,
    index: &RustIndex,
) -> Option<&'t OracleFact> {
    let body = mask_comments_and_strings(&test.body);
    let block = body.find('{')?;
    let call = format!(".{}(", owner.name);
    body.match_indices(&call).find_map(|(at, _)| {
        let before = body[..at].trim_end();
        let start = before
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
            .map_or(0, |at| at + 1);
        let receiver = &before[start..];
        // A statement of the test's own block, not of a branch or a closure.
        if receiver.is_empty()
            || !body[..start].trim_end().ends_with([';', '{', '}'])
            || depth(&body[block..start]) != 1
        {
            return None;
        }
        let end = closing(&body, at + call.len() - 1)? + 1;
        if !body[end..].trim_start().starts_with(';') {
            return None;
        }
        test.assertions.iter().find(|assertion| {
            assertion.strength == OracleStrength::Strong
                && line_offset(&body, assertion.line, test.start_line).is_some_and(|line| {
                    line >= end
                        && depth(&body[block..line]) == 1
                        && only_checks_name(&body[end..line], receiver)
                })
                && reads_content(assertion, receiver, owner, owner_body, index)
        })
    })
}

fn line_offset(body: &str, line: usize, first: usize) -> Option<usize> {
    let skip = line.checked_sub(first)?;
    if skip == 0 {
        return Some(0);
    }
    body.match_indices('\n').nth(skip - 1).map(|(at, _)| at + 1)
}

fn depth(text: &str) -> usize {
    text.chars().fold(0, |depth, character| match character {
        '{' | '(' | '[' => depth + 1,
        '}' | ')' | ']' => depth.saturating_sub(1),
        _ => depth,
    })
}

/// Whether every statement of `between` that names `receiver` is an assertion.
fn only_checks_name(between: &str, receiver: &str) -> bool {
    between.split(';').all(|statement| {
        !names(statement, receiver) || statement.trim_start().starts_with("assert")
    })
}

/// Whether the assertion compares content of `receiver` that `owner` may have
/// changed.
fn reads_content(
    assertion: &OracleFact,
    receiver: &str,
    owner: &FunctionFact,
    owner_body: &str,
    index: &RustIndex,
) -> bool {
    let text = mask_comments_and_strings(&assertion.text);
    if has_count_or_status_projection(&text) {
        return false;
    }
    let mut reads = text
        .match_indices(receiver)
        .filter(|(at, _)| names(&text[at.saturating_sub(1)..], receiver))
        .map(|(at, _)| text[at + receiver.len()..].trim_start())
        .filter(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        .peekable();
    reads.peek().is_some()
        && reads.all(|after| {
            let Some(member) = after.strip_prefix('.') else {
                return true;
            };
            let member = member.trim_start();
            let end = member
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(member.len());
            let (name, rest) = member.split_at(end);
            if rest.trim_start().starts_with(['(', ':']) {
                !reads_only_other_fields(name, owner, owner_body, index)
            } else {
                names(owner_body, name)
            }
        })
}

/// Whether the method `name` of the owner's type reads fields only, and none
/// the owner names.
fn reads_only_other_fields(
    name: &str,
    owner: &FunctionFact,
    owner_body: &str,
    index: &RustIndex,
) -> bool {
    let Some(owner_type) = self_type(owner) else {
        return false;
    };
    let mut getters = index
        .functions()
        .iter()
        .filter(|function| function.name == name && self_type(function) == Some(owner_type));
    let (Some(getter), None) = (getters.next(), getters.next()) else {
        return false;
    };
    let body = mask_comments_and_strings(&getter.body);
    let Some((_, code)) = body.split_once('{') else {
        return false;
    };
    let mut read = false;
    for (at, _) in code.match_indices("self") {
        let after = &code[at + "self".len()..];
        let Some(field) = after.strip_prefix('.') else {
            return false;
        };
        let end = field
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(field.len());
        let (field, rest) = field.split_at(end);
        if rest.starts_with(['(', ':']) || names(owner_body, field) {
            return false;
        }
        read = true;
    }
    read
}

fn self_type(function: &FunctionFact) -> Option<&str> {
    match &function.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type),
        _ => None,
    }
}
