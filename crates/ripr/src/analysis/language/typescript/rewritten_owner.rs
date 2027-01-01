//! RIPR-SPEC-0243: one of several changed lines of a function, beside a test
//! that compares the function's whole result (#21212).
//!
//! The ladder reads one changed line at a time. When it cannot tie that line
//! to an assertion it says so and still reports `weakly_exposed`, a gap. For
//! a function whose only edit is that line this is a fair guess: both versions
//! of the function are known up to one line, and the change-specific rules
//! have looked at the tested inputs. With several changed
//! lines it is not: what the line adds to the result depends on the other
//! changed lines, and an exact assertion on the whole result reads all of them
//! together. The finding then reads `infection_unknown` and names that test.
//! Nothing is credited.
//!
//! Lines of the signature do not count as changed lines: reflowing the
//! parameters rewrites nothing.
//!
//! These keep the gap, because the finding knows something concrete:
//! - a boundary on a parameter (`if (total > 100)`), where the missing input
//!   can be written down. The comparison may be the value of a local
//!   (`const big = total > 100;`), and the `if` may test that local. A test of
//!   a parameter itself (`if (httpOnly)`, `if (!options.raw)`) and of the text
//!   it holds (`input.startsWith('data:')`) name their input in the same way;
//! - an `if` whose arm throws: a test that compares a result never entered it;
//! - a `case` whose label no related test names, in any spelling
//!   (`v.isoTime()` names `"iso_time"`);
//! - a line no test has to run: it is in an arm, it holds its own arm, an
//!   earlier `return` already gives the expected literal, or it is in a loop and
//!   the test passes nothing to loop over;
//! - a test that checks anything but the owner's own result.

use super::*;

/// The infection shape of this reading.
pub(super) const SHAPE: &str = "several_owner_lines_changed";

/// The assertion the unknown reading names.
pub(super) struct WholeResultCheck {
    pub(super) test_name: String,
    pub(super) test_file: PathBuf,
    pub(super) line: usize,
}

/// The first exact assertion on the whole result of a call to `owner`, when
/// the changed line leaves nothing concrete to ask for.
pub(super) fn whole_result_check(
    owner: &TypeScriptOwner,
    (line, line_text): (usize, &str),
    boundary: &TsPredicateBoundary,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<WholeResultCheck> {
    let source = owner.source_text.as_deref()?;
    let masked = super::classifier::mask_comments_and_strings(source);
    let offset = line.checked_sub(owner.start_line)?;
    if offset < signature_lines(&masked)
        || !boundary_is_out_of_reach(owner, boundary)
        || reads_a_parameter_boundary(owner, &masked, offset)
        || guards_a_throw(&masked, offset)
    {
        return None;
    }
    let repeats = runs_whenever_called(&masked, offset)?;
    if holds_its_own_arm(&masked, offset) {
        return None;
    }
    let eligible = || {
        candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
    };
    if let Some(label) = case_label(line_text)
        && !eligible().any(|candidate| names_text(&candidate.test.body_text, label))
    {
        return None;
    }
    eligible().find_map(|candidate| {
        let test = candidate.test;
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        test.assertions
            .iter()
            .find(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    && matches!(
                        assertion.oracle_kind,
                        OracleKind::ExactValue | OracleKind::WholeObjectEquality
                    )
                    && assertion_expected_side_is_pinned(assertion)
                    && assertion
                        .expected_value_or_variant
                        .as_deref()
                        .is_none_or(|expected| {
                            !says_little(expected, repeats)
                                && !may_leave_earlier(source, &masked, offset, expected)
                        })
                    && ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                        .is_some_and(|arguments| {
                            !repeats || arguments.iter().any(|argument| holds_elements(argument))
                        })
            })
            .map(|assertion| WholeResultCheck {
                test_name: test.name.clone(),
                test_file: test.file.clone(),
                line: assertion.line,
            })
    })
}

/// Whether more than one of the changed `lines` is in the body of `owner`.
pub(super) fn rewritten_body(owner: &TypeScriptOwner, lines: impl Iterator<Item = usize>) -> bool {
    let signature = owner.source_text.as_deref().map_or(0, |source| {
        signature_lines(&super::classifier::mask_comments_and_strings(source))
    });
    lines
        .filter(|line| (owner.start_line + signature..=owner.end_line).contains(line))
        .nth(1)
        .is_some()
}

/// How many lines the owner's signature takes: up to the `)` that closes the
/// parameters, or the first line alone when that one opens none.
fn signature_lines(masked: &str) -> usize {
    let first = masked.find('\n').unwrap_or(masked.len());
    let Some(open) = masked.get(..first).and_then(|line| line.find('(')) else {
        return 1;
    };
    let mut depth = 0usize;
    for (at, ch) in masked.char_indices().skip_while(|(at, _)| *at < open) {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => continue,
        }
        if depth == 0 {
            return masked.get(..at).unwrap_or_default().matches('\n').count() + 1;
        }
    }
    1
}

/// Whether the changed line names no boundary input a test could be given:
/// no comparison was read, or it compares only locals of the owner.
fn boundary_is_out_of_reach(owner: &TypeScriptOwner, boundary: &TsPredicateBoundary) -> bool {
    let TsPredicateBoundary::Parsed { left, right, .. } = boundary else {
        return true;
    };
    let roots = [root_identifier(left), root_identifier(right)];
    let is_parameter = |root: &&str| owner.params.iter().any(|param| param == root);
    !roots.iter().flatten().any(is_parameter)
        && roots
            .iter()
            .flatten()
            .any(|root| declares_local(owner, root))
}

/// Whether line `offset` of the owner compares a parameter, tests one in an
/// `if`, or tests a local that holds such a comparison.
fn reads_a_parameter_boundary(owner: &TypeScriptOwner, masked: &str, offset: usize) -> bool {
    let Some(text) = masked.lines().nth(offset) else {
        return false;
    };
    let names_an_input = |text: &str| {
        compares_a_parameter(owner, masked, text) || looks_into_a_parameter(owner, masked, text)
    };
    names_an_input(text)
        || if_condition(text).is_some_and(|condition| {
            tests_a_parameter(owner, masked, condition)
                || condition
                    .split(|ch| !is_word(ch))
                    .filter(|word| !word.is_empty())
                    .filter_map(|word| initializer(masked, word))
                    .any(names_an_input)
        })
}

/// Whether an operand of `condition` is a parameter, its member, or the
/// negation of one (`httpOnly && !options.raw`).
fn tests_a_parameter(owner: &TypeScriptOwner, masked: &str, condition: &str) -> bool {
    let mut depth = 0usize;
    let end = condition.find(|ch| match ch {
        '(' => {
            depth += 1;
            false
        }
        ')' if depth == 0 => true,
        ')' => {
            depth -= 1;
            false
        }
        _ => false,
    });
    condition
        .get(..end.unwrap_or(condition.len()))
        .unwrap_or_default()
        .split(['&', '|'])
        .map(|operand| operand.trim().trim_start_matches(['!', '(', ' ']))
        .map(|operand| operand.trim_end_matches([')', ' ']))
        .any(|operand| {
            operand
                .chars()
                .all(|ch| is_word(ch) || matches!(ch, '.' | '?'))
                && root_identifier(operand)
                    .is_some_and(|root| holds_a_parameter(owner, masked, root))
        })
}

/// Whether `text` asks what a parameter starts with, ends with or holds, and
/// writes that text down (`input.startsWith('data:')`).
fn looks_into_a_parameter(owner: &TypeScriptOwner, masked: &str, text: &str) -> bool {
    [".startsWith(", ".endsWith(", ".includes("]
        .iter()
        .flat_map(|method| {
            text.match_indices(method)
                .map(|(at, _)| (at, at + method.len()))
        })
        .any(|(at, argument)| {
            let receiver = text.get(..at).unwrap_or_default();
            let start = receiver
                .rfind(|ch: char| !is_word(ch) && !matches!(ch, '.' | '?'))
                .map_or(0, |found| {
                    found + receiver[found..].chars().next().map_or(1, char::len_utf8)
                });
            text.get(argument..)
                .is_some_and(|argument| argument.trim_start().starts_with(['"', '\'', '`']))
                && receiver
                    .get(start..)
                    .and_then(root_identifier)
                    .is_some_and(|root| holds_a_parameter(owner, masked, root))
        })
}

/// Whether `text` holds a comparison with an operand on a parameter
/// (`total > 100`, `10 <= items.length`).
fn compares_a_parameter(owner: &TypeScriptOwner, masked: &str, text: &str) -> bool {
    text.char_indices()
        .filter(|(at, ch)| {
            matches!(ch, '<' | '>' | '=' | '!')
                && !text
                    .get(..*at)
                    .is_some_and(|before| before.ends_with(['<', '>', '=', '!']))
        })
        .any(|(at, _)| {
            let rest = text.get(at..).unwrap_or_default();
            let after = rest.trim_start_matches(['<', '>', '=', '!']);
            let operator = rest.get(..rest.len() - after.len()).unwrap_or_default();
            if !matches!(
                operator,
                "<" | ">" | "<=" | ">=" | "==" | "!=" | "===" | "!=="
            ) {
                return false;
            }
            let before = text.get(..at).unwrap_or_default().trim_end();
            let start = before
                .rfind(|ch: char| !is_word(ch) && !matches!(ch, '.' | '?' | '[' | ']'))
                .map_or(0, |found| {
                    found + before[found..].chars().next().map_or(1, char::len_utf8)
                });
            [before.get(start..).unwrap_or_default(), after.trim_start()]
                .iter()
                .filter_map(|operand| root_identifier(operand))
                .any(|root| holds_a_parameter(owner, masked, root))
        })
}

/// Whether `name` is a parameter, or a local that is a plain copy of one or of
/// its member (`const size = items.length;`, `const { size } = options;`).
fn holds_a_parameter(owner: &TypeScriptOwner, masked: &str, name: &str) -> bool {
    let is_parameter = |name: &str| owner.params.iter().any(|param| param == name);
    is_parameter(name)
        || initializer(masked, name).is_some_and(|value| {
            let value = value.trim();
            value
                .chars()
                .all(|ch| is_word(ch) || matches!(ch, '.' | '?'))
                && root_identifier(value).is_some_and(is_parameter)
        })
}

/// The value the owner declares `name` with, up to the end of its line.
fn initializer<'a>(masked: &'a str, name: &str) -> Option<&'a str> {
    masked.lines().find_map(|line| {
        let line = line.trim_start();
        let declared = ["const ", "let ", "var "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))?;
        let equals = declared.find(" = ")?;
        let (target, value) = (declared.get(..equals)?, declared.get(equals + 3..)?);
        let target = if target.starts_with(['{', '[']) {
            target
        } else {
            target.split(':').next()?
        };
        target
            .split(|ch| !is_word(ch))
            .any(|word| word == name)
            .then(|| value.trim_end().trim_end_matches(';'))
    })
}

/// The condition of an `if (..)` that starts on this line, as far as the line
/// holds it.
fn if_condition(text: &str) -> Option<&str> {
    let text = text.trim_start().trim_start_matches('}').trim_start();
    let text = text.strip_prefix("else").unwrap_or(text).trim_start();
    text.strip_prefix("if")?.trim_start().strip_prefix('(')
}

/// Whether an exact check for `expected` says too little about the lines that
/// led to it. `true` or `null` may stay the answer when one of them breaks, and
/// a line that `repeats` never ran for an empty input, which leaves nothing,
/// zero or one.
fn says_little(expected: &str, repeats: bool) -> bool {
    let plain: String = expected.chars().filter(|ch| !ch.is_whitespace()).collect();
    matches!(plain.as_str(), "true" | "false" | "null" | "undefined")
        || (repeats
            && (matches!(plain.as_str(), "[]" | "{}" | "\"\"" | "''" | "``")
                || matches!(
                    plain.as_str(),
                    "0" | "-0" | "+0" | "0.0" | "1" | "+1" | "1.0"
                )))
}

/// `None` when line `offset` of the owner runs only behind a condition: it is
/// in the block of an `if`, `else`, `case`, `default` or `catch`, or it is the
/// statement after an `if (..)` or `else` that opens no block. No test has to
/// enter it, whatever the result is compared with. Else, whether the line is in
/// a loop or a callback, which an empty input never enters.
fn runs_whenever_called(masked: &str, offset: usize) -> Option<bool> {
    let lines: Vec<&str> = masked.lines().collect();
    let line = lines.get(offset)?.trim_start();
    let unbraced = lines
        .get(..offset)
        .unwrap_or_default()
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
        .is_some_and(|before| {
            before == "else"
                || before.ends_with("} else")
                || (if_condition(before).is_some() && before.ends_with(')'))
        });
    if unbraced && !line.starts_with('{') {
        return None;
    }
    // What stands in front of each block that is open at the line. The braces
    // the line starts with belong to the block it closes.
    // A `;`, a pattern or a callback inside `for (..)` is part of that header.
    let mut open: Vec<(&str, usize, usize)> = Vec::new();
    let mut parens = 0usize;
    let before: usize = masked
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let end = before
        + (lines[offset].len() - line.len())
        + (line.len() - line.trim_start_matches(['}', ' ']).len());
    let mut from = 0usize;
    for (at, ch) in masked.get(..end).unwrap_or_default().char_indices() {
        match ch {
            '{' => {
                let header = masked.get(from..at).unwrap_or_default().trim();
                open.push((header, from, parens));
                parens = 0;
            }
            '}' => {
                let Some((header, start, outer)) = open.pop() else {
                    from = at + 1;
                    continue;
                };
                parens = outer;
                let in_header = ["for", "while", "if", "else", "switch"]
                    .contains(&header.split(|ch| !is_word(ch)).next().unwrap_or_default());
                let is_pattern = !header.ends_with("=>") && !header.ends_with(')');
                if outer > 0 && (in_header || is_pattern) {
                    from = start;
                    continue;
                }
            }
            '(' => {
                parens += 1;
                continue;
            }
            ')' => {
                parens = parens.saturating_sub(1);
                continue;
            }
            ';' if parens == 0 => {}
            _ => continue,
        }
        from = at + 1;
    }
    let is_label = |text: &str| text.starts_with("case ") || text.starts_with("default");
    // The first block is the body of the owner itself.
    let blocks = open.get(1..).unwrap_or_default();
    let conditional = blocks.iter().any(|(header, ..)| {
        if_condition(header).is_some()
            || header.starts_with("else")
            || header.starts_with("catch")
            || header.lines().any(|line| is_label(line.trim_start()))
            || (header.starts_with("switch") && !is_label(line))
    });
    (!conditional).then(|| {
        blocks.iter().any(|(header, ..)| {
            header.ends_with("=>")
                || header
                    .split(|ch| !is_word(ch))
                    .any(|word| matches!(word, "for" | "while" | "do" | "function"))
        })
    })
}

/// Whether line `offset` is an `if` with its arm on the same line
/// (`if (isBig(x)) total = 0;`): the condition runs, but no test has to enter
/// the arm.
fn holds_its_own_arm(masked: &str, offset: usize) -> bool {
    let Some(condition) = masked.lines().nth(offset).and_then(if_condition) else {
        return false;
    };
    let mut depth = 1usize;
    let arm = condition.char_indices().find_map(|(at, ch)| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        (depth == 0).then(|| condition.get(at + 1..))?
    });
    arm.is_some_and(|arm| !matches!(arm.trim(), "" | "{"))
}

/// Whether a `return` before line `offset` gives just what the test expects
/// (`if (isEmpty(x)) return 'few';` and `toBe('few')`): the test may have left
/// there and never run the line. A `return` in a callback does not leave the
/// owner, and what a computed one gives is not known.
fn may_leave_earlier(source: &str, masked: &str, offset: usize, expected: &str) -> bool {
    let end: usize = masked
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let Some(before) = masked.get(..end) else {
        return false;
    };
    let mut open: Vec<bool> = Vec::new();
    let mut from = 0usize;
    for (at, ch) in before.char_indices() {
        match ch {
            '{' => {
                let header = before.get(from..at).unwrap_or_default().trim_end();
                let is_callback = header.ends_with("=>")
                    || header
                        .split(|ch| !is_word(ch))
                        .any(|word| word == "function");
                open.push(is_callback && !open.is_empty());
                from = at + 1;
            }
            '}' => {
                open.pop();
                from = at + 1;
            }
            ';' => from = at + 1,
            'r' if !open.contains(&true) && is_return_at(before, at) => {
                let value = at + "return".len();
                let stop = masked
                    .get(value..)
                    .and_then(|rest| rest.find([';', '\n', '}']))
                    .map_or(masked.len(), |found| value + found);
                let returned = source.get(value..stop).unwrap_or_default().trim();
                if is_same_value(returned, expected) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_return_at(text: &str, at: usize) -> bool {
    text.get(at..)
        .and_then(|rest| rest.strip_prefix("return"))
        .is_some_and(|rest| !rest.starts_with(is_word))
        && !text
            .get(..at)
            .is_some_and(|before| before.ends_with(|ch: char| is_word(ch) || ch == '.'))
}

/// Whether two texts are the same literal, whatever quotes and spaces they use.
fn is_same_value(returned: &str, expected: &str) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .map(|ch| if matches!(ch, '"' | '`') { '\'' } else { ch })
            .collect()
    };
    plain(returned) == plain(expected)
}

/// Whether `argument` is a list or a text with something in it, so that a loop
/// over it runs.
fn holds_elements(argument: &str) -> bool {
    let argument = argument.trim();
    [('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')]
        .iter()
        .any(|(open, close)| {
            argument
                .strip_prefix(*open)
                .and_then(|rest| rest.strip_suffix(*close))
                .is_some_and(|inside| !inside.trim().is_empty())
        })
}

/// Whether line `offset` of the owner opens an `if` whose arm has a `throw`
/// among its own statements.
fn guards_a_throw(masked: &str, offset: usize) -> bool {
    let from: usize = masked
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let Some(condition) = masked.get(from..).and_then(if_condition) else {
        return false;
    };
    let mut depth = 1usize;
    let Some(arm) = condition.char_indices().find_map(|(at, ch)| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        (depth == 0).then(|| condition.get(at + 1..))?
    }) else {
        return false;
    };
    let arm = arm.trim_start();
    let Some(block) = arm.strip_prefix('{') else {
        return starts_with_throw(arm);
    };
    // The start of every statement at the block's own level.
    let mut depth = 0usize;
    let mut fresh = true;
    for (at, ch) in block.char_indices() {
        if depth == 0 && fresh && !ch.is_whitespace() {
            if starts_with_throw(block.get(at..).unwrap_or_default()) {
                return true;
            }
            fresh = false;
        }
        match ch {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => match depth.checked_sub(1) {
                Some(outer) => {
                    depth = outer;
                    fresh = fresh || (outer == 0 && ch == '}');
                }
                None => return false,
            },
            ';' | '\n' if depth == 0 => fresh = true,
            _ => {}
        }
    }
    false
}

fn starts_with_throw(text: &str) -> bool {
    text.strip_prefix("throw")
        .is_some_and(|rest| !rest.starts_with(is_word))
}

/// `entry` of `entry.index`, or `None` for a literal.
fn root_identifier(operand: &str) -> Option<&str> {
    let operand = operand.trim_start_matches(['-', '+', '!', ' ']);
    let end = operand.find(|ch| !is_word(ch)).unwrap_or(operand.len());
    let root = operand.get(..end)?;
    (root.starts_with(|ch: char| !ch.is_ascii_digit())
        && !matches!(root, "true" | "false" | "null" | "undefined" | "this"))
    .then_some(root)
}

/// `const name`, `let name` or `var name` in the owner, a loop header included.
fn declares_local(owner: &TypeScriptOwner, name: &str) -> bool {
    owner.source_text.as_deref().is_some_and(|source| {
        ["const ", "let ", "var "].iter().any(|keyword| {
            source.match_indices(keyword).any(|(at, _)| {
                source[at + keyword.len()..]
                    .trim_start()
                    .strip_prefix(name)
                    .is_some_and(|rest| !rest.starts_with(is_word))
            })
        })
    })
}

/// The label of a `case <label>:` line: the text of a string, else the last
/// name or number (`7`, `Hearts` of `Suit.Hearts`).
fn case_label(line: &str) -> Option<&str> {
    let label = line.trim().strip_prefix("case ")?.trim_start();
    if let Some(quote) = label.chars().next().filter(|ch| matches!(ch, '"' | '\'')) {
        let text = label.get(1..)?;
        return text
            .get(..text.find(quote)?)
            .filter(|text| !text.is_empty());
    }
    label
        .get(..label.find(':')?)?
        .split(|ch| !is_word(ch))
        .rfind(|word| !word.is_empty())
}

/// Whether a word or a string of `body` reads as `label` once case, `_` and
/// `-` are dropped.
fn names_text(body: &str, label: &str) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = plain(label);
    let is_number = label.starts_with(|ch: char| ch.is_ascii_digit());
    (!is_number && body.contains(label))
        || (!wanted.is_empty()
            && body
                .split(|ch| !(is_word(ch) || ch == '-'))
                .any(|word| plain(word) == wanted))
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}
