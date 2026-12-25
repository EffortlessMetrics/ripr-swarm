//! One of several changed lines of a function, beside a test that calls the
//! function and compares its whole result, or the whole object it changed,
//! with an exact value (#21212).
//!
//! The classifier reads one changed line at a time. When no assertion text
//! names that line it reports `weakly_exposed` and "No strong discriminator
//! was detected". With several changed lines that is no evidence of a gap:
//! what the line adds to the result depends on the other changed lines, and
//! the exact comparison reads all of them together. The finding then reads
//! `infection_unknown` and names that test. Nothing is credited.
//!
//! These keep the gap, because the finding knows something concrete:
//! - a changed condition (also a guard in a `match` arm) or error path, and a
//!   line that fails on purpose (`Err(..)`, `panic!`), which a test that
//!   compares a result need not have entered;
//! - a line with `unsafe`, whose obligation has its own note;
//! - a line behind a condition (in an `if`, `else`, `match` arm or closure),
//!   which no test has to enter; an arm on a literal such a test names is
//!   entered;
//! - a line in a loop, when the test expects only what an empty input leaves
//!   (`0`, `[]`);
//! - an assertion on a part of the result (`rows.len()`), and one on a local
//!   the result was stored in: on real pull requests that form also hid a gap
//!   the tests do not catch;
//! - a line edited in place, where the diff pairs it with its old text: both
//!   versions are at hand, and the change-specific rules have read them;
//! - any finding that already names a limitation or a missing input.

use crate::analysis::classify;
use crate::analysis::classify::assert_eq_operands;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{
    Confidence, ExposureClass, Finding, OracleKind, OracleStrength, Probe, ProbeFamily,
    RelationReason, StageEvidence, StageState, StopReason,
};

const GENERIC_MISS: &str = "No strong discriminator was detected";

/// Turn a generic gap on one of several changed lines of a function into an
/// unknown when a related test compares the function's whole effect.
pub(super) fn withhold_rewritten_owner_gap(
    finding: &mut Finding,
    probe: &Probe,
    changed: &ChangedFile,
    index: &RustIndex,
) {
    if finding.class != ExposureClass::WeaklyExposed
        || finding.static_limit_kind.is_some()
        || !finding.activation.missing_discriminators.is_empty()
        || !matches!(finding.missing.as_slice(), [only] if only == GENERIC_MISS)
        || !matches!(
            probe.family,
            ProbeFamily::ReturnValue
                | ProbeFamily::CallDeletion
                | ProbeFamily::FieldConstruction
                | ProbeFamily::SideEffect
                | ProbeFamily::MatchArm
        )
        || changed.added_lines.iter().any(|added| {
            added.new_side_line == probe.location.line && is_concrete_on_its_own(&added.text)
        })
    {
        return;
    }
    let Some(owner) = probe
        .owner
        .as_ref()
        .and_then(|id| index.functions().iter().find(|function| function.id == *id))
    else {
        return;
    };
    if !is_one_of_several_changed_lines(changed, owner, probe.location.line)
        || changed
            .replaced_line_counterpart(probe.location.line)
            .is_some()
    {
        return;
    }
    let direct: Vec<&TestSummary> = finding
        .related_tests
        .iter()
        .filter(|related| related.relation_reason == Some(RelationReason::DirectOwnerCall))
        .filter_map(|related| {
            index.tests().iter().find(|test| {
                test.name == related.name
                    && (test.file == related.file || related.file.ends_with(&test.file))
                    && (test.start_line..=test.end_line).contains(&related.line)
            })
        })
        .collect();
    let Some(repeats) = runs_whenever_called(owner, probe.location.line, &direct) else {
        return;
    };
    let changes_receiver = changes_receiver(owner);
    let Some((test, line)) = direct.iter().find_map(|test| {
        Some((
            *test,
            whole_effect_check(test, owner, changes_receiver, repeats)?,
        ))
    }) else {
        return;
    };
    let reason = format!(
        "Several lines of `{}` changed, and ripr cannot tell what this one does to the outcome. The test `{}` ({}:{line}) compares the whole outcome with an exact value, so it may already notice a mistake here.",
        owner.name,
        test.name,
        test.file.to_string_lossy().replace('\\', "/"),
    );
    finding.class = ExposureClass::InfectionUnknown;
    let unknown = StageEvidence::new(StageState::Unknown, Confidence::Low, reason.clone());
    let stale = [
        finding.ripr.infect.summary.clone(),
        finding.ripr.reveal.discriminate.summary.clone(),
    ];
    finding.evidence.retain(|line| !stale.contains(line));
    finding.evidence.push(reason.clone());
    finding.evidence.sort();
    finding.ripr.infect = unknown.clone();
    finding.ripr.reveal.discriminate = unknown;
    finding.missing = vec![reason];
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(classify::confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    if !finding
        .stop_reasons
        .contains(&StopReason::InfectionEvidenceUnknown)
    {
        finding
            .stop_reasons
            .push(StopReason::InfectionEvidenceUnknown);
        finding
            .stop_reasons
            .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    }
    finding.recommended_next_step = Some(
        "Break this line on purpose and run the test named above. If it fails, the change is already tested; if it passes, add a check for what this line does."
            .to_string(),
    );
}

/// Whether the diff added `line` and at least one more line of code inside the
/// body of `owner`. Reflowing the signature rewrites nothing.
fn is_one_of_several_changed_lines(
    changed: &ChangedFile,
    owner: &FunctionSummary,
    line: usize,
) -> bool {
    let signature = mask_comments_and_strings(&owner.body)
        .split('{')
        .next()
        .map_or(0, |signature| signature.matches('\n').count());
    let inside: Vec<usize> = changed
        .added_lines
        .iter()
        .filter(|added| {
            (owner.start_line + signature + 1..=owner.end_line).contains(&added.new_side_line)
        })
        .filter(|added| {
            mask_comments_and_strings(&added.text)
                .chars()
                .any(char::is_alphanumeric)
        })
        .map(|added| added.new_side_line)
        .collect();
    inside.len() > 1 && inside.contains(&line)
}

/// Whether `owner` takes `&mut self`, so a test can see what it did on the
/// object it was called on.
fn changes_receiver(owner: &FunctionSummary) -> bool {
    owner
        .body
        .split('{')
        .next()
        .is_some_and(|signature| signature.contains("&mut self"))
}

/// Whether the whole changed line holds something a test has to enter: a
/// condition (also the guard of a `match` arm), a deliberate failure, or an
/// `unsafe` obligation, which has its own note.
fn is_concrete_on_its_own(line: &str) -> bool {
    let code = mask_comments_and_strings(line);
    ["Err(", "panic!", "unreachable", "bail!", "assert"]
        .iter()
        .any(|text| code.contains(text))
        || code
            .split(|ch| !is_word(ch))
            .any(|word| matches!(word, "if" | "unsafe"))
}

/// `None` when `line` of `owner` runs only behind a condition: it is in the
/// block of an `if`, `else`, `match` arm or closure. No test has to enter it,
/// whatever the outcome is compared with. An arm written on one line on a
/// literal that one of `tests` names is entered. Else, whether the line is in
/// a loop, which an empty input never enters.
fn runs_whenever_called(
    owner: &FunctionSummary,
    line: usize,
    tests: &[&TestSummary],
) -> Option<bool> {
    let masked = mask_comments_and_strings(&owner.body);
    let offset = line.checked_sub(owner.start_line)?;
    let before: usize = masked
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let mut open: Vec<&str> = Vec::new();
    let mut from = 0usize;
    for (at, ch) in masked.get(..before).unwrap_or_default().char_indices() {
        match ch {
            '{' => open.push(masked.get(from..at).unwrap_or_default().trim()),
            '}' => {
                open.pop();
            }
            ';' => {}
            _ => continue,
        }
        from = at + 1;
    }
    let has_word = |text: &str, wanted: &[&str]| {
        text.split(|ch| !is_word(ch))
            .any(|word| wanted.contains(&word))
    };
    // The first block is the body of the owner itself.
    let blocks = open.get(1..).unwrap_or_default();
    if blocks.iter().any(|header| {
        header.ends_with("=>") || header.ends_with('|') || has_word(header, &["if", "else"])
    }) {
        return None;
    }
    let unnamed_arm = blocks.last().is_some_and(|header| {
        has_word(header, &["match"])
            && !owner
                .body
                .lines()
                .nth(offset)
                .is_some_and(|arm| arm_literals_are_named(arm, tests))
    });
    (!unnamed_arm).then(|| {
        blocks
            .iter()
            .any(|header| has_word(header, &["for", "while", "loop"]))
    })
}

/// Whether `operand` is what a loop that never ran would leave: nothing,
/// zero, one or a flag (`0`, `[]`, `""`, `None`, `Vec::new()`).
fn is_left_by_no_round(operand: &str) -> bool {
    let plain: String = operand.chars().filter(|ch| !ch.is_whitespace()).collect();
    let plain = plain.trim_start_matches('&');
    plain.contains("[]")
        || plain.contains("\"\"")
        || plain.contains("{}")
        || plain.contains("::new()")
        || plain.contains("default()")
        || [
            "None",
            "true",
            "false",
            "()",
            "Ok(())",
            "Some(true)",
            "Some(false)",
        ]
        .contains(&plain)
        || {
            let number: &str = plain
                .strip_prefix("Some(")
                .or_else(|| plain.strip_prefix("Ok("))
                .and_then(|inner| inner.strip_suffix(')'))
                .unwrap_or(plain);
            let digits: String = number
                .chars()
                .take_while(|ch| !ch.is_alphabetic())
                .collect();
            digits
                .trim_end_matches('_')
                .parse::<f64>()
                .is_ok_and(|value| value == 0.0 || value == 1.0)
        }
}

/// Whether the arm's pattern has literals and one of `tests` names them all.
fn arm_literals_are_named(arm: &str, tests: &[&TestSummary]) -> bool {
    let masked = mask_comments_and_strings(arm);
    let Some(pattern) = masked.find("=>").and_then(|end| arm.get(..end)) else {
        return false;
    };
    let texts: Vec<&str> = if pattern.contains('"') {
        pattern.split('"').skip(1).step_by(2).collect()
    } else {
        pattern
            .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '\'')))
            .filter(|word| {
                word.starts_with(|ch: char| ch.is_ascii_digit())
                    || (word.starts_with('\'') && word.len() > 1 && word.ends_with('\''))
            })
            .collect()
    };
    !texts.is_empty()
        && tests
            .iter()
            .any(|test| texts.iter().all(|text| test.body.contains(text)))
}

/// The line of the first exact assertion in `test` on the whole result of a
/// call to `owner`, or on the whole object such a call changed. For a line that
/// `repeats`, the expected value must be more than an empty input leaves.
fn whole_effect_check(
    test: &TestSummary,
    owner: &FunctionSummary,
    changes_receiver: bool,
    repeats: bool,
) -> Option<usize> {
    let body: &str = &test.body;
    let masked = mask_comments_and_strings(body);
    // Each object such a call changed, and where the call ends.
    let mut holders: Vec<(&str, usize)> = Vec::new();
    for (at, call_end) in calls_of(&masked, owner) {
        let statement = statement_start(&masked, at);
        let lead = masked.get(statement..at).unwrap_or_default();
        if changes_receiver
            && let Some(receiver) = lead.strip_suffix('.').map(last_word)
            && !receiver.is_empty()
            && !lead
                .trim_end_matches('.')
                .trim_end_matches(is_word)
                .ends_with('.')
        {
            holders.push((receiver, call_end));
        }
    }
    test.assertions
        .iter()
        .find(|assertion| {
            assertion.strength.rank() >= OracleStrength::Strong.rank()
                && matches!(
                    assertion.kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality
                )
                && assert_eq_operands(&assertion.text).is_some_and(|(left, right)| {
                    if repeats && [&left, &right].iter().any(|side| is_left_by_no_round(side)) {
                        return false;
                    }
                    [left, right].iter().any(|operand| {
                        let operand = mask_comments_and_strings(operand);
                        is_whole_call(&operand, owner)
                            || holders.iter().any(|(name, from)| {
                                holds_whole(&operand, name)
                                    && body
                                        .get(*from..)
                                        .is_some_and(|rest| rest.contains(&assertion.text))
                            })
                    })
                })
        })
        .map(|assertion| assertion.line)
}

/// `(start of the name, end of the call)` of every call to `owner`. A path in
/// front of the name must name the owner's type or module: `String::new()` is
/// no call to `Controller::new`.
fn calls_of(masked: &str, owner: &FunctionSummary) -> Vec<(usize, usize)> {
    let name = owner.name.as_str();
    let is_owner_path = |before: &str| {
        let Some(path) = before.strip_suffix("::") else {
            return !before.ends_with(is_word) && !before.ends_with("fn ");
        };
        // `Rows::<T>::new`: the arguments are not the name.
        let path = path
            .strip_suffix('>')
            .and_then(|path| {
                path.rfind("::<")
                    .map(|at| path.get(..at).unwrap_or_default())
            })
            .unwrap_or(path);
        let qualifier = last_word(path);
        matches!(qualifier, "Self" | "self" | "super" | "crate")
            || (!qualifier.is_empty()
                && owner.id.0.split(|ch| !is_word(ch)).any(|w| w == qualifier))
    };
    masked
        .match_indices(name)
        .filter(|(at, _)| masked.get(..*at).is_some_and(is_owner_path))
        .filter_map(|(at, _)| {
            let mut open = at + name.len();
            if masked.get(open..)?.starts_with("::<") {
                open += masked.get(open..)?.find('(')?;
            }
            Some((at, matching_close(masked, open)?))
        })
        .collect()
}

/// The byte after the `)` that closes the `(` at `open`.
fn matching_close(masked: &str, open: usize) -> Option<usize> {
    let rest = masked.get(open..)?;
    if !rest.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (at, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn statement_start(masked: &str, at: usize) -> usize {
    masked
        .get(..at)
        .and_then(|text| text.rfind([';', '{', '}']))
        .map_or(0, |found| found + 1)
}

/// `&`, a path and a chain of receivers: nothing that works on the call's
/// value (`total + owner(..)`, `other(owner(..))`).
fn is_plain_chain(lead: &str) -> bool {
    let lead = lead.trim().trim_start_matches(['&', '*']);
    let mut depth = 0usize;
    for ch in lead.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => match depth.checked_sub(1) {
                Some(rest) => depth = rest,
                None => return false,
            },
            _ if depth > 0 || is_word(ch) || matches!(ch, '.' | ':' | '?') => {}
            _ if ch.is_whitespace() => {}
            _ => return false,
        }
    }
    depth == 0
}

/// Method calls that hand the whole value on.
fn only_unwraps(tail: &str) -> bool {
    let mut tail = tail.trim();
    while !tail.is_empty() {
        if let Some(rest) = tail.strip_prefix('?') {
            tail = rest.trim_start();
            continue;
        }
        let Some(call) = tail.strip_prefix('.').map(str::trim_start) else {
            return false;
        };
        let end = call.find(|ch| !is_word(ch)).unwrap_or(call.len());
        let name = call.get(..end).unwrap_or_default();
        let rest = call.get(end..).unwrap_or_default();
        if name == "await" {
            tail = rest.trim_start();
            continue;
        }
        if !matches!(
            name,
            "unwrap"
                | "expect"
                | "unwrap_err"
                | "as_deref"
                | "as_ref"
                | "as_str"
                | "as_slice"
                | "as_bytes"
                | "clone"
                | "cloned"
                | "copied"
                | "to_string"
                | "to_vec"
                | "to_owned"
                | "into_owned"
                | "iter"
                | "into_iter"
                | "collect"
        ) {
            return false;
        }
        let Some(open) = rest.find('(') else {
            return false;
        };
        let Some(close) = matching_close(rest, open) else {
            return false;
        };
        tail = rest.get(close..).unwrap_or_default().trim_start();
    }
    true
}

fn is_whole_call(operand: &str, owner: &FunctionSummary) -> bool {
    calls_of(operand, owner).iter().any(|(at, end)| {
        is_plain_chain(operand.get(..*at).unwrap_or_default())
            && only_unwraps(operand.get(*end..).unwrap_or_default())
    })
}

/// Whether `operand` is the object `name` as a whole, or hands it to one call by
/// reference (`values_of(&headers, KEY)`).
fn holds_whole(operand: &str, name: &str) -> bool {
    let plain = operand.trim().trim_start_matches(['&', '*']);
    let plain = plain.strip_prefix("mut ").unwrap_or(plain).trim_start();
    let whole = plain
        .strip_prefix(name)
        .is_some_and(|rest| !rest.starts_with(is_word) && only_unwraps(rest));
    whole
        || (operand.match_indices(name).any(|(at, _)| {
            let before = operand.get(..at).unwrap_or_default().trim_end();
            let before = before.strip_suffix("&mut").unwrap_or(before);
            let after = operand
                .get(at + name.len()..)
                .unwrap_or_default()
                .trim_start();
            before.ends_with('&')
                && before
                    .trim_end_matches('&')
                    .trim_end()
                    .strip_suffix(['(', ','])
                    .is_some_and(|text| text.contains(is_word))
                && after.starts_with([',', ')'])
        }))
}

fn last_word(text: &str) -> &str {
    let start = text.rfind(|ch| !is_word(ch)).map_or(0, |found| {
        found + text[found..].chars().next().map_or(1, char::len_utf8)
    });
    text.get(start..).unwrap_or_default()
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
