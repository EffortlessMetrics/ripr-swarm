//! `check.json` prose migrations (#20800).
//!
//! `check.json` is a contract, so no wording migration touches it as text.
//! Six of its fields hold sentences written for a reader, and a rewording of
//! those sentences used to hold every queued fixture PR behind a cut-off. This
//! module accepts an old golden only when it differs from the output in
//!
//! - the string values of the fields named in [`JSON_PROSE`],
//! - by one listed old text replaced with its new text.
//!
//! The two documents are walked token by token. Every key, id, token, number,
//! verdict, count, bracket and space must be byte-identical, and so must every
//! string outside the named fields, so an added, missing, renamed or reordered
//! field, a changed verdict and an unlisted text are all still drift. So is
//! output that goes back to an old text. Coordinator decision of 26 December
//! 2026; bless and the plain comparison are unchanged.
//!
//! Sweep: once the queue has turned over, re-bless the goldens that still
//! carry an old text and delete the entries.

/// One listed rewording of one named field. `field` is the path of keys, with
/// `[]` for each array the value sits in.
pub(super) struct JsonProseMigration {
    /// The issue that changed the wording, for the sweep.
    pub(super) issue: u32,
    pub(super) fields: &'static [&'static str],
    pub(super) old: &'static str,
    pub(super) new: &'static str,
    /// The value is exactly `old`, not a sentence that contains it.
    pub(super) whole: bool,
}

/// The fields a guard sentence is printed in: the finding's missing evidence
/// and the two places that quote its discrimination summary.
const GUARD_FIELDS: &[&str] = &[
    "findings[].missing[]",
    "findings[].evidence_path[]",
    "findings[].ripr.discriminate.summary",
];

/// The two fields that print a finding's next step.
const NEXT_STEP_FIELDS: &[&str] = &[
    "findings[].recommended_next_step",
    "findings[].suggested_next_action",
];

pub(super) const JSON_PROSE: &[JsonProseMigration] = &[
    JsonProseMigration {
        issue: 19729,
        fields: &["findings[].typescript_preview_card.limits[]"],
        old: super::wording_migrations::RUNNER_LIMIT_OLD,
        new: super::wording_migrations::RUNNER_LIMIT_NEW,
        whole: true,
    },
    JsonProseMigration {
        issue: 17342,
        fields: GUARD_FIELDS,
        old: super::wording_migrations::GUARD_ENTERS_OLD,
        new: super::wording_migrations::GUARD_ENTERS_NEW,
        whole: false,
    },
    JsonProseMigration {
        issue: 17342,
        fields: GUARD_FIELDS,
        old: super::wording_migrations::GUARD_EXIT_OLD,
        new: super::wording_migrations::GUARD_EXIT_NEW,
        whole: false,
    },
    JsonProseMigration {
        issue: 17342,
        fields: GUARD_FIELDS,
        old: super::wording_migrations::GUARD_CATCH_OLD,
        new: super::wording_migrations::GUARD_CATCH_NEW,
        whole: false,
    },
    JsonProseMigration {
        issue: 17342,
        fields: GUARD_FIELDS,
        old: super::wording_migrations::GUARD_THROW_OLD,
        new: super::wording_migrations::GUARD_THROW_NEW,
        whole: false,
    },
    JsonProseMigration {
        issue: 20835,
        fields: NEXT_STEP_FIELDS,
        old: super::wording_migrations::PACKET_START_OLD,
        new: super::wording_migrations::PACKET_START_NEW,
        whole: false,
    },
];

pub(super) fn matches(expected: &str, actual: &str) -> bool {
    matches_with(JSON_PROSE, expected, actual)
}

fn matches_with(rules: &[JsonProseMigration], expected: &str, actual: &str) -> bool {
    let (Some(old), Some(new)) = (tokens(expected), tokens(actual)) else {
        return false;
    };
    old.len() == new.len()
        && old.iter().zip(&new).all(|(old, new)| {
            old.text == new.text
                || matches!((&old.field, &new.field), (Some(at), Some(there)) if at == there
                    && rules.iter().any(|rule| rule_matches(rule, at, old.text, new.text)))
        })
}

/// `old` and `new` are the raw literals, quotes included.
fn rule_matches(rule: &JsonProseMigration, field: &str, old: &str, new: &str) -> bool {
    let unquote = |literal: &str| -> Option<String> {
        Some(literal.strip_prefix('"')?.strip_suffix('"')?.to_string())
    };
    let (Some(old), Some(new)) = (unquote(old), unquote(new)) else {
        return false;
    };
    rule.issue != 0
        && rule.fields.contains(&field)
        && if rule.whole {
            old == rule.old && new == rule.new
        } else {
            old.contains(rule.old) && old.replace(rule.old, rule.new) == new
        }
}

struct Token<'a> {
    text: &'a str,
    /// The path of a string value; `None` for keys and everything else.
    field: Option<String>,
}

enum Frame {
    Object { key: String, wants_key: bool },
    Array,
}

/// Split a document into string literals and the text between them. `None`
/// when the brackets or a string do not close.
fn tokens(text: &str) -> Option<Vec<Token<'_>>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut plain_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                out.push(Token {
                    text: &text[plain_start..index],
                    field: None,
                });
                let end = string_end(bytes, index)?;
                let literal = &text[index..end];
                let field = match frames.last_mut() {
                    Some(Frame::Object { key, wants_key }) if *wants_key => {
                        *key = literal.trim_matches('"').to_string();
                        *wants_key = false;
                        None
                    }
                    _ => Some(path(&frames)),
                };
                out.push(Token {
                    text: literal,
                    field,
                });
                index = end;
                plain_start = end;
                continue;
            }
            b'{' => frames.push(Frame::Object {
                key: String::new(),
                wants_key: true,
            }),
            b'[' => frames.push(Frame::Array),
            b'}' => {
                if !matches!(frames.pop(), Some(Frame::Object { .. })) {
                    return None;
                }
            }
            b']' => {
                if !matches!(frames.pop(), Some(Frame::Array)) {
                    return None;
                }
            }
            b',' => {
                if let Some(Frame::Object { wants_key, .. }) = frames.last_mut() {
                    *wants_key = true;
                }
            }
            _ => {}
        }
        index += 1;
    }
    out.push(Token {
        text: &text[plain_start..],
        field: None,
    });
    frames.is_empty().then_some(out)
}

/// The index after the closing quote of the string that opens at `start`.
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'"' => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

fn path(frames: &[Frame]) -> String {
    let mut path = String::new();
    for frame in frames {
        match frame {
            Frame::Object { key, .. } => {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(key);
            }
            Frame::Array => path.push_str("[]"),
        }
    }
    path
}

#[cfg(test)]
mod tests;
