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
//! directly, as a statement of its own on a local it built as the owner's type;
//! a later exact assertion of
//! the test body reads that local, and no other statement in between names it.
//! A count or a status (`headers.len()`), a field the method does not name and a
//! getter that reads only such fields are another part of the object, so they
//! keep the gap. So does a finding that already names what is missing, and a
//! changed match arm, which a test of a sibling arm does not run (#5432).
//!
//! Two shapes ripr does follow, so their gap stands: a change that only
//! appends to a field of the object or assigns one, and a last statement whose callee names
//! other fields than the ones the test reads.

use super::gap_admission::{has_count_or_status_projection, is_ignored, names, withhold_gap};
use super::helper_transfer::receivers_are_entry_type;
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
    let Some(at) = line_offset(&owner_body, line, owner.start_line) else {
        return false;
    };
    let changed = owner_body[at..].lines().next().unwrap_or_default().trim();
    // The probe keeps its own text; a multi-line call starts on its first line.
    if writes_one_field(changed) || writes_one_field(finding.probe.expression.trim()) {
        return false;
    }
    let after =
        &owner_body[(at + owner_body[at..].find('\n').unwrap_or(0)).min(owner_body.len())..];
    // Code after the changed statement can carry the change to another field.
    let touched = after
        .chars()
        .all(|c| c.is_whitespace() || c == '}')
        .then(|| fields_code(changed, index))
        .flatten()
        .unwrap_or_else(|| owner_body.clone());
    let mut seen = std::collections::BTreeSet::new();
    let judged: Vec<String> = finding
        .related_tests
        .iter()
        .filter(|row| row.relation_reason == Some(RelationReason::DirectOwnerCall))
        .filter_map(|row| {
            let test = index.tests().iter().find(|test| {
                test.name == row.name && test.file == row.file && test.start_line == row.line
            })?;
            let assertion = (!is_ignored(test))
                .then(|| compares_receiver_after(test, owner, &touched, index))
                .flatten()?;
            Some(format!(
                "`{}` ({}:{})",
                row.name,
                row.file.display().to_string().replace('\\', "/"),
                assertion.line
            ))
        })
        .filter(|judged| seen.insert(judged.clone()))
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
    let result = &signature[close + 1..];
    let result = result.split_once("where").map_or(result, |(head, _)| head);
    match result.trim().strip_prefix("->") {
        Some(returned) => returned.trim() == "()",
        None => true,
    }
}

/// Whether the changed line only appends to a field (`self.log.push(..);`) or
/// assigns one (`self.total += ..;`). The field readings already follow those
/// to the test, so a gap they leave standing is a gap.
fn writes_one_field(changed: &str) -> bool {
    let Some(rest) = changed.strip_prefix("self.") else {
        return false;
    };
    let value = rest.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
    let assigned = value
        .trim_start()
        .trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>']);
    if assigned.starts_with('=') && !assigned.starts_with("==") {
        return true;
    }
    let Some((place, _)) = rest.split_once('(') else {
        return false;
    };
    place.split_once('.').is_some_and(|(field, method)| {
        !field.contains(['[', ' '])
            && matches!(
                method,
                "push"
                    | "push_back"
                    | "push_front"
                    | "push_str"
                    | "insert"
                    | "extend"
                    | "extend_from_slice"
                    | "append"
            )
    })
}

/// The code that names every field the call `changed` can write, or `None` when
/// ripr cannot tell. `set_low(&mut self.low, self.stock);` can write `low`;
/// `refresh(self);` can write what the bodies of `refresh` name.
fn fields_code(changed: &str, index: &RustIndex) -> Option<String> {
    let call = changed.strip_suffix(");")?;
    let (path, arguments) = call.split_once('(')?;
    if arguments.contains(['(', '|', '{']) {
        return None;
    }
    let is_path = path
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '.'));
    let name = path.rsplit([':', '.']).next()?;
    let on_self = path
        .strip_prefix("self.")
        .is_some_and(|method| method == name);
    if !is_path || (path.contains('.') && !on_self) {
        return None;
    }
    let mut whole = on_self;
    let mut fields = String::new();
    for argument in arguments.split(',').map(str::trim) {
        if matches!(argument, "self" | "&mut *self" | "&mut self") {
            whole = true;
        } else if let Some(place) = argument.strip_prefix("&mut ") {
            fields.push_str(place.strip_prefix("self.")?);
            fields.push(' ');
        }
    }
    if !whole {
        return (!fields.is_empty()).then_some(fields);
    }
    let mut callees = index
        .functions()
        .iter()
        .filter(|function| function.name == name)
        .peekable();
    callees.peek()?;
    for callee in callees {
        let body = mask_comments_and_strings(&callee.body);
        let (signature, code) = body.split_once('{')?;
        let mut parameters: Vec<&str> = signature
            .match_indices(':')
            .filter(|(at, _)| signature[at + 1..].trim_start().starts_with("&mut"))
            .filter_map(|(at, _)| {
                signature[..at]
                    .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
            })
            .collect();
        if names(signature, "self") {
            parameters.push("self");
        }
        if parameters.is_empty() || parameters.iter().any(|name| hands_on(code, name)) {
            return None;
        }
        fields.push_str(code);
        fields.push(' ');
    }
    Some(fields)
}

/// Whether `code` uses `name` other than to read or write one of its fields.
fn hands_on(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let after = &code[at + name.len()..];
        if code[..at].chars().next_back().is_some_and(word)
            || after.chars().next().is_some_and(word)
        {
            return false;
        }
        after.strip_prefix('.').is_none_or(|field| {
            field
                .trim_start_matches(word)
                .trim_start()
                .starts_with(['(', ':'])
        })
    })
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
    touched: &str,
    index: &RustIndex,
) -> Option<&'t OracleFact> {
    let body = mask_comments_and_strings(&test.body);
    let block = body.find('{')?;
    let call = format!(".{}(", owner.name);
    body.match_indices(&call).find_map(|(at, _)| {
        let before = body[..at].trim_end();
        let start = before
            .char_indices()
            .rfind(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
            .map_or(0, |(at, c)| at + c.len_utf8());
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
        // A std map in the same test can have a method of the same name.
        if !receivers_are_entry_type(index, test, owner, &format!("{receiver}{call})")) {
            return None;
        }
        test.assertions.iter().find(|assertion| {
            assertion.strength == OracleStrength::Strong
                && assertion_offset(&body, assertion, test.start_line).is_some_and(|at| {
                    at >= end
                        && depth(&body[block..at]) == 1
                        && only_checks_name(&body[end..at], receiver)
                })
                && reads_content(assertion, receiver, owner, touched, index)
        })
    })
}

/// Where the assertion itself starts, so that `if ready() { assert_eq!(..) }`
/// on one line is read as a branch.
fn assertion_offset(body: &str, assertion: &OracleFact, first: usize) -> Option<usize> {
    let line = line_offset(body, assertion.line, first)?;
    let text = mask_comments_and_strings(&assertion.text);
    let rest = &body[line..];
    let at = rest.find(text.trim()).or_else(|| rest.find("assert"));
    Some(line + at.unwrap_or(0))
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

/// Whether every statement of `between` that names `receiver` is an assertion,
/// and none that stores another value in it.
fn only_checks_name(between: &str, receiver: &str) -> bool {
    between.split(';').all(|statement| {
        !names(statement, receiver)
            || statement.trim_start().starts_with("assert") && !stores(statement, receiver)
    })
}

/// Whether `code` holds `receiver = ..`.
fn stores(code: &str, receiver: &str) -> bool {
    code.match_indices(receiver).any(|(at, _)| {
        code[at + receiver.len()..]
            .trim_start()
            .strip_prefix('=')
            .is_some_and(|value| !value.starts_with('='))
    })
}

/// Whether the assertion compares content of `receiver` that the changed code
/// may have changed: the whole object, or a field that `touched` names.
fn reads_content(
    assertion: &OracleFact,
    receiver: &str,
    owner: &FunctionFact,
    touched: &str,
    index: &RustIndex,
) -> bool {
    let text = mask_comments_and_strings(&assertion.text);
    if has_count_or_status_projection(&text) {
        return false;
    }
    let mut reads = text
        .match_indices(receiver)
        .filter(|(at, _)| {
            let previous = text[..*at].chars().next_back();
            previous.is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })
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
                !reads_only_other_fields(name, owner, touched, index)
            } else {
                names(touched, name)
            }
        })
}

/// Whether the method `name` of the owner's type reads fields only, and none
/// that `touched` names.
fn reads_only_other_fields(
    name: &str,
    owner: &FunctionFact,
    touched: &str,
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
        if rest.trim_start().starts_with(['(', ':']) || names(touched, field) {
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
