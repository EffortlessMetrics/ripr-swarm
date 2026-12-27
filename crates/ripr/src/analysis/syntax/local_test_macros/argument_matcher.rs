//! The matcher of comma-separated `$name:fragment` metavariables, each with an
//! optional literal label: axum's
//! `($name:ident, uri = $uri:literal, expected = $expected:expr,)`.
//!
//! A label is one identifier and `=` or `:`. rustc compares it token by token,
//! so an argument without that label does not match the arm.

use super::{Argument, element_text, inner_elements, is_identifier};
use ra_ap_syntax::{NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};

/// A literal `uri =` before a metavariable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Label {
    name: String,
    separator: SyntaxKind,
}

/// Whether the invocation may, must or must not end with a comma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrailingComma {
    Refused,
    Required,
    Optional,
}

impl TrailingComma {
    pub(super) fn accepts(self, written: bool) -> bool {
        match self {
            Self::Refused => !written,
            Self::Required => written,
            Self::Optional => true,
        }
    }
}

pub(super) struct ArgumentMatcher {
    /// One per variable.
    pub(super) labels: Vec<Option<Label>>,
    /// `(name, fragment)`.
    pub(super) variables: Vec<(String, String)>,
    pub(super) trailing_comma: TrailingComma,
}

/// Reads `matcher`; `None` for any other shape.
pub(super) fn argument_matcher(matcher: &SyntaxNode) -> Option<ArgumentMatcher> {
    let elements = inner_elements(matcher);
    let mut labels = Vec::new();
    let mut variables = Vec::new();
    let mut trailing_comma = TrailingComma::Refused;
    let mut rest = elements.as_slice();
    while !rest.is_empty() {
        let label = match rest {
            [name, separator, after @ ..]
                if is_identifier(name.kind())
                    && matches!(separator.kind(), SyntaxKind::EQ | SyntaxKind::COLON)
                    && after
                        .first()
                        .is_some_and(|next| next.kind() == SyntaxKind::DOLLAR) =>
            {
                rest = after;
                Some(Label {
                    name: element_text(name),
                    separator: separator.kind(),
                })
            }
            _ => None,
        };
        let [dollar, name, colon, fragment, after @ ..] = rest else {
            return None;
        };
        if dollar.kind() != SyntaxKind::DOLLAR
            || !is_identifier(name.kind())
            || colon.kind() != SyntaxKind::COLON
            || !is_identifier(fragment.kind())
        {
            return None;
        }
        labels.push(label);
        variables.push((element_text(name), element_text(fragment)));
        rest = match after {
            [] => after,
            [comma] if comma.kind() == SyntaxKind::COMMA => {
                trailing_comma = TrailingComma::Required;
                &[]
            }
            [comma, after @ ..] if comma.kind() == SyntaxKind::COMMA => after,
            optional if is_optional_comma(optional) => {
                trailing_comma = TrailingComma::Optional;
                &[]
            }
            _ => return None,
        };
    }
    Some(ArgumentMatcher {
        labels,
        variables,
        trailing_comma,
    })
}

/// `$(,)?` or `$(,)*`. The splitter refuses two commas in a row, so `*` reads
/// as at most one.
fn is_optional_comma(elements: &[NodeOrToken<SyntaxNode, SyntaxToken>]) -> bool {
    let [dollar, NodeOrToken::Node(group), repeat] = elements else {
        return false;
    };
    dollar.kind() == SyntaxKind::DOLLAR
        && matches!(repeat.kind(), SyntaxKind::QUESTION | SyntaxKind::STAR)
        && element_text(&NodeOrToken::Node(group.clone())).starts_with('(')
        && matches!(inner_elements(group).as_slice(), [comma] if comma.kind() == SyntaxKind::COMMA)
}

/// `arguments` without their labels. `Some(None)` when an argument does not
/// carry its label, where rustc tries the next arm. The outer `None` means
/// ripr cannot tell.
pub(super) fn without_labels(
    labels: &[Option<Label>],
    arguments: &[Argument],
) -> Option<Option<Vec<Argument>>> {
    let mut values = Vec::new();
    for (label, argument) in labels.iter().zip(arguments) {
        let Some(label) = label else {
            values.push(argument.clone());
            continue;
        };
        let [name, separator, kinds @ ..] = argument.kinds.as_slice() else {
            return Some(None);
        };
        let named = argument.text.strip_prefix(label.name.as_str());
        let Some(named) = named.filter(|_| is_identifier(*name) && *separator == label.separator)
        else {
            return Some(None);
        };
        let sign = if label.separator == SyntaxKind::EQ {
            '='
        } else {
            ':'
        };
        // A longer identifier (`urics = 1` for `uri = 1`) is another label.
        let Some(value) = named.trim_start().strip_prefix(sign) else {
            return if named.trim_start().starts_with('/') {
                None
            } else {
                Some(None)
            };
        };
        let value = value.trim_start();
        // `==`, `=>` and `::` are one token to rustc, and a comment here may
        // hide where the value starts.
        if kinds.is_empty() || value.starts_with(['/', '=', '>', ':']) {
            return None;
        }
        values.push(Argument {
            text: value.to_string(),
            kinds: kinds.to_vec(),
        });
    }
    Some(Some(values))
}

#[cfg(test)]
mod tests;
