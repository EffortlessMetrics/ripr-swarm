//! RIPR-SPEC-0243 rule 4 (#18868): a message payload pinned by another
//! throw site of the owner does not tell the changed line apart.
//!
//! `assert.throws(() => parse(''), { message: 'invalid media type' })`
//! separates a message-only change of one throw line when it equals exactly
//! one side's message. When another, unchanged line of the same owner can
//! throw that pinned message too, the assertion may be satisfied there on
//! both versions: the edited line is never shown to be the one the test
//! reaches. This module records the messages the rest of the owner can
//! produce, so the payload guard withholds the credit when the pinned
//! message is among them.

use super::*;

/// What the owner's source outside the changed line can throw as a
/// message, as far as rule 4 reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OtherSiteMessages {
    /// Every string literal, interpolated template and joined thrown
    /// message outside the changed line, read as fixed text around holes.
    shapes: Vec<MessageShape>,
    /// Lines ripr could not tokenize (an open multi-line template, a regex
    /// holding a quote). Their raw text is searched instead.
    unread_lines: Vec<String>,
}

impl OtherSiteMessages {
    /// Read the owner source after the change, skipping the first line
    /// whose trimmed text is the changed line. When the changed line is not
    /// found every line is read, which can only withhold more.
    pub(crate) fn read(owner_source: &str, changed_line: &str) -> Self {
        let mut skipped = false;
        let mut messages = Self::default();
        for line in owner_source.lines() {
            if !skipped && line.trim() == changed_line.trim() {
                skipped = true;
                continue;
            }
            let Some(tokens) = tokenize(line) else {
                messages.unread_lines.push(line.to_string());
                continue;
            };
            for token in &tokens {
                match token {
                    LineToken::Literal(value) => messages.shapes.push(MessageShape {
                        pieces: vec![value.clone()],
                        holes: Vec::new(),
                    }),
                    LineToken::Template {
                        pieces,
                        interpolations,
                    } => messages.shapes.push(MessageShape {
                        pieces: pieces.clone(),
                        holes: interpolations.clone(),
                    }),
                    LineToken::Other(_) => {}
                }
            }
            // A thrown message joined from `+` literals is no single literal.
            if let Some((_, throw)) = split_at_throw(&tokens)
                && let Some(shape) = thrown_message_shape(throw)
            {
                messages.shapes.push(shape);
            }
        }
        messages
    }

    /// Whether the rest of the owner may produce `message`: a literal or
    /// template there can equal it, or an unread line contains its text.
    pub(crate) fn may_produce(&self, message: &str) -> bool {
        self.shapes.iter().any(|shape| shape.can_equal(message))
            || (!message.is_empty() && self.unread_lines.iter().any(|line| line.contains(message)))
    }
}

#[cfg(test)]
mod tests;
