//! RIPR-SPEC-0247 rule 7: a call that gains a literal default, read by a test
//! that names the literal only as the payload.
//!
//! ```ts
//! if (position) devtools.setPosition(position)   // before
//! devtools.setPosition(position || 'bottom')     // after
//! ```
//!
//! `expect(setPositionMock).toHaveBeenCalledWith('bottom')` passes only when
//! some call hands `'bottom'` over. The owner names it once, on the changed
//! line; the old call passed the same expression without it; and the test
//! shows that it leaves that value out ([`absent_value`]), so no prop or
//! argument carries the literal. The mock need not be passed to the owner: it stands for the called method of a
//! class the test file replaces (`this.setPosition = setPositionMock`) or
//! spies on (`vi.spyOn(Devtools.prototype, 'setPosition')`).

mod absent_value;

use self::absent_value::{Input, OwnerUses};
use super::super::classifier::ts_mask_literals_and_comments;
use super::super::{TypeScriptMockPayload, TypeScriptMockPayloadKind, TypeScriptTest};
use super::{identifier_offsets, is_identifier_part, is_identifier_start};
use std::path::{Path, PathBuf};

/// The changed call and the mocks that stand for its method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewDefault {
    method: String,
    /// The content of the string literal.
    literal: String,
    /// `(test file, mock)` for each file-level mock bound to `method`.
    file_mocks: Vec<(PathBuf, String)>,
    /// `||` or `??`.
    operator: &'static str,
    /// What the owner reads in front of the default.
    input: Input,
    /// What each test file passes for it.
    uses: Vec<(PathBuf, OwnerUses)>,
}

/// The function that holds the changed line.
pub(crate) struct OwnerModule<'a> {
    pub(crate) name: &'a str,
    pub(crate) file: &'a Path,
    pub(crate) start_line: usize,
    /// The text of `file`.
    pub(crate) module: &'a str,
}

impl NewDefault {
    /// `removed` holds the lines the diff removes from the file.
    pub(super) fn read(
        line: &str,
        owner_source: &str,
        removed: &[String],
        owner: &OwnerModule<'_>,
    ) -> Option<Self> {
        let (method, argument) = whole_method_call(line)?;
        let (operator, (value, literal)) = ["||", "??"]
            .into_iter()
            .find_map(|operator| Some((operator, argument.rsplit_once(operator)?)))?;
        let value = value.trim();
        let literal = string_content(literal.trim())?;
        let masked = ts_mask_literals_and_comments(owner_source);
        // A second call of the method, or a second place the literal comes
        // from, may satisfy the payload without this line.
        if !is_path(value)
            || literal.is_empty()
            || method_calls(&masked, method) != 1
            || spellings(owner_source, literal) != 1
        {
            return None;
        }
        let same_value = |argument: &str| {
            argument == value
                || (is_name(argument)
                    && removed.iter().any(|line| {
                        line.trim()
                            .trim_end_matches(';')
                            .strip_prefix("const ")
                            .and_then(|binding| binding.split_once('='))
                            .is_some_and(|(name, bound)| {
                                name.trim() == argument && bound.trim() == value
                            })
                    }))
        };
        let from_the_caller = removed.iter().all(|line| {
            spellings(line, literal) == 0
                && match method_calls(&ts_mask_literals_and_comments(line), method) {
                    0 => true,
                    1 => plain_argument(line, method).is_some_and(same_value),
                    _ => false,
                }
        });
        if !from_the_caller {
            return None;
        }
        Some(Self {
            method: method.to_string(),
            literal: literal.to_string(),
            file_mocks: Vec::new(),
            operator,
            input: Input::find(owner.file, owner.module, owner.start_line, line, value)?,
            uses: Vec::new(),
        })
    }

    /// Records the mocks `source`, the text of the test file, puts in place of
    /// the method: `this.m = mock`, `m: mock`, for `const mock = vi.fn(..)`.
    /// Reads what the file passes to `owner` too.
    pub(super) fn admit_file(&mut self, file: &Path, source: &str, owner: &str) {
        let Some(uses) = OwnerUses::read(
            file,
            source,
            owner,
            &self.input,
            self.operator,
            &self.literal,
        ) else {
            return;
        };
        self.uses.push((file.to_path_buf(), uses));
        let masked = ts_mask_literals_and_comments(source);
        for (at, _) in masked.match_indices(self.method.as_str()) {
            let before = &masked[..at];
            let after = masked[at + self.method.len()..].trim_start();
            let bound = if before.ends_with("this.") {
                after.strip_prefix('=')
            } else if before.trim_end().ends_with(['{', ',']) {
                after.strip_prefix(':')
            } else {
                None
            };
            let Some(bound) = bound.map(str::trim_start) else {
                continue;
            };
            let end = bound
                .find(|ch| !is_identifier_part(ch))
                .unwrap_or(bound.len());
            let mock = &bound[..end];
            // The declaration and this one binding. A second binding would
            // make the mock stand for another method too.
            let bindings = identifier_offsets(&masked, mock)
                .into_iter()
                .filter(|at| {
                    let lead = masked[..*at].trim_end();
                    lead.ends_with([':', '=']) || lead.ends_with("return")
                })
                .count();
            if is_name(mock) && bindings == 1 && is_mock_function(&masked, mock) {
                self.file_mocks.push((file.to_path_buf(), mock.to_string()));
            }
        }
    }

    pub(super) fn credits(&self, payload: &TypeScriptMockPayload, test: &TypeScriptTest) -> bool {
        payload.kind == TypeScriptMockPayloadKind::CalledWith
            && string_content(payload.expected.trim()) == Some(self.literal.as_str())
            && spellings(&test.body_text, &self.literal) == 1
            && self
                .uses
                .iter()
                .any(|(file, uses)| *file == test.file && uses.leave_the_value_out(test.line))
            && if spies_on(&test.body_text, &payload.target, &self.method) {
                other_uses(&test.body_text, &payload.target) == 1
            } else {
                self.file_mocks
                    .iter()
                    .any(|(file, mock)| *file == test.file && *mock == payload.target)
                    && other_uses(&test.body_text, &payload.target) == 0
            }
    }
}

/// Mentions of `mock` that neither check nor reset it: its declaration, or a
/// place that may call it.
fn other_uses(body: &str, mock: &str) -> usize {
    let masked = ts_mask_literals_and_comments(body);
    identifier_offsets(&masked, mock)
        .into_iter()
        .filter(|at| {
            let checked = masked[..*at].trim_end().ends_with("expect(");
            !checked && !masked[at + mock.len()..].starts_with(".mock")
        })
        .count()
}

/// `method` and the argument text of `receiver.method(argument)` as a whole
/// line, with one argument.
fn whole_method_call(line: &str) -> Option<(&str, &str)> {
    let call = line.trim().trim_end_matches(';').trim_end();
    let masked = ts_mask_literals_and_comments(call);
    let open = masked.find('(')?;
    let (receiver, method) = call.get(..open)?.rsplit_once('.')?;
    let argument = call.get(open + 1..)?.strip_suffix(')')?;
    let code = masked.get(open + 1..masked.len().checked_sub(1)?)?;
    (is_path(receiver) && is_name(method) && !code.contains([',', '(', ')', '`', '{', '[']))
        .then_some((method, argument))
}

/// `position` of `if (position) devtools.setPosition(position);`: what the one
/// call of `method` on the line passes, up to the first `)`.
fn plain_argument<'a>(line: &'a str, method: &str) -> Option<&'a str> {
    let (_, call) = line.split_once(&format!(".{method}("))?;
    let (argument, _) = call.split_once(')')?;
    Some(argument.trim())
}

/// `.method(` in masked code.
fn method_calls(masked: &str, method: &str) -> usize {
    masked
        .match_indices(method)
        .filter(|(at, _)| {
            masked[..*at].ends_with('.')
                && !masked[at + method.len()..].starts_with(is_identifier_part)
        })
        .count()
}

/// How often `text` holds `content` between two equal quotes.
fn spellings(text: &str, content: &str) -> usize {
    ['\'', '"', '`']
        .iter()
        .map(|quote| text.matches(&format!("{quote}{content}{quote}")).count())
        .sum()
}

fn string_content(literal: &str) -> Option<&str> {
    let quote = literal
        .chars()
        .next()
        .filter(|ch| matches!(ch, '\'' | '"'))?;
    let content = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    (!content.contains(['\\', quote])).then_some(content)
}

fn is_name(text: &str) -> bool {
    text.starts_with(is_identifier_start) && text.chars().all(is_identifier_part)
}

fn is_path(text: &str) -> bool {
    text.split('.')
        .all(|part| is_name(part.trim_end_matches(['?', '!'])))
}

/// `const mock = vi.fn(..)` or `jest.fn(..)`, with or without type arguments.
fn is_mock_function(masked: &str, mock: &str) -> bool {
    identifier_offsets(masked, mock).into_iter().any(|at| {
        masked[..at].trim_end().ends_with("const")
            && masked[at + mock.len()..]
                .trim_start()
                .strip_prefix('=')
                .map(str::trim_start)
                .is_some_and(|made| {
                    ["vi.fn", "jest.fn"]
                        .iter()
                        .filter_map(|factory| made.strip_prefix(factory))
                        .any(|rest| rest.starts_with(['(', '<']))
                })
    })
}

/// `const mock = vi.spyOn(Devtools.prototype, 'method')` in the test body.
fn spies_on(body: &str, mock: &str, method: &str) -> bool {
    let plain: String = body.split_whitespace().collect();
    if !is_name(mock) || plain.matches(&format!("const{mock}=")).count() != 1 {
        return false;
    }
    let Some((_, made)) = plain.split_once(&format!("const{mock}=")) else {
        return false;
    };
    ["vi.spyOn(", "jest.spyOn("]
        .iter()
        .filter_map(|spy| made.strip_prefix(spy))
        .filter_map(|rest| rest.split_once(')'))
        .filter_map(|(arguments, _)| arguments.trim_end_matches(',').split_once(','))
        .any(|(target, name)| is_path(target) && string_content(name) == Some(method))
}
