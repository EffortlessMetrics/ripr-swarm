//! Compound predicate atom boundary (#18217).
//!
//! A changed relational atom inside a multi-atom `and`/`or` condition whose
//! operands are not owner parameters (receiver attributes, locals derived from
//! them) behaves differently only when those operands sit on the comparison
//! boundary. Owner-call argument evidence does not read receiver state, so
//! reach plus a strong owner-result oracle must not read `exposed` when static
//! evidence cannot place the changed atom.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    BoundaryActivation, ObservedCalls, literal_value, operand_name, python_boundary_evidence,
};
use super::discriminators::python_string_literal_value;
use super::guard_atoms::split_top_level;
use super::related_tests::PythonRelatedCandidate;

/// Boundary gap for one changed atom when the whole-line gate abstains.
pub(super) fn python_compound_atom_boundary_evidence(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<super::boundary::PythonBoundaryEvidence> {
    let old_line = old_line_text?;
    let (old_atom, new_atom) = changed_comparison_atom(old_line, line_text)?;
    let old_condition = condition_fragment(old_line);
    let new_condition = condition_fragment(line_text);
    if !is_multi_atom_compound(&old_condition) && !is_multi_atom_compound(&new_condition) {
        return None;
    }
    if !atom_has_receiver_state_operand(owner, &new_atom)
        && !atom_has_receiver_state_operand(owner, &old_atom)
    {
        return None;
    }
    let evidence = match python_boundary_evidence(
        &synthetic_predicate_line(&new_atom),
        Some(&synthetic_predicate_line(&old_atom)),
        owner,
        None,
        related_candidates,
        focus,
    ) {
        Some(evidence) => evidence,
        None => {
            return Some(super::boundary::PythonBoundaryEvidence {
                activation: BoundaryActivation::Missing,
                observed_calls: ObservedCalls::default(),
                discriminator: None,
                observed_values: Vec::new(),
                reason: "static evidence does not place a related test input at the changed compound predicate atom".to_string(),
            });
        }
    };
    match evidence.activation {
        BoundaryActivation::Observed => None,
        BoundaryActivation::Missing
        | BoundaryActivation::UnreadInput
        | BoundaryActivation::UnplacedOperand
        | BoundaryActivation::UnplacedSplat
        | BoundaryActivation::Unresolved => Some(evidence),
    }
}

fn synthetic_predicate_line(atom: &str) -> String {
    format!("if {atom}:")
}

/// Whether the fragment contains more than one top-level `and`/`or` atom.
fn is_multi_atom_compound(fragment: &str) -> bool {
    let text = strip_outer_parens(fragment.trim());
    split_top_level(text, " and ").len() >= 2 || split_top_level(text, " or ").len() >= 2
}

/// The one conjunct that changed between two condition fragments, if any.
fn changed_comparison_atom(old_line: &str, new_line: &str) -> Option<(String, String)> {
    let old_fragment = condition_fragment(old_line);
    let new_fragment = condition_fragment(new_line);
    if old_fragment == new_fragment {
        return None;
    }
    changed_compound_atom_pair(&old_fragment, &new_fragment).or(Some((old_fragment, new_fragment)))
}

fn changed_compound_atom_pair(old: &str, new: &str) -> Option<(String, String)> {
    changed_top_level_atom_pair(old, new, " or ")
        .or_else(|| changed_top_level_atom_pair(old, new, " and "))
}

fn changed_top_level_atom_pair(old: &str, new: &str, separator: &str) -> Option<(String, String)> {
    let old_atoms: Vec<&str> = split_top_level(strip_outer_parens(old), separator)
        .into_iter()
        .map(str::trim)
        .collect();
    let new_atoms: Vec<&str> = split_top_level(strip_outer_parens(new), separator)
        .into_iter()
        .map(str::trim)
        .collect();
    if old_atoms.len() != new_atoms.len() || old_atoms.len() <= 1 {
        return None;
    }
    let mut pair = None;
    for (old_atom, new_atom) in old_atoms.iter().zip(&new_atoms) {
        if old_atom == new_atom {
            continue;
        }
        if pair.is_some() {
            return None;
        }
        let old_atom = (*old_atom).to_string();
        let new_atom = (*new_atom).to_string();
        pair = changed_compound_atom_pair(&old_atom, &new_atom).or(Some((old_atom, new_atom)));
    }
    pair
}

fn condition_fragment(line_text: &str) -> String {
    let mut text =
        predicate_expression_fragment(&super::boundary::predicate_condition(line_text)).to_string();
    loop {
        let trimmed = text.trim();
        let stripped = trimmed
            .strip_prefix("or ")
            .or_else(|| trimmed.strip_prefix("and "))
            .map(str::trim);
        match stripped {
            Some(rest) if rest != trimmed => text = rest.to_string(),
            _ => return trimmed.to_string(),
        }
    }
}

/// RHS of a simple assignment used as a predicate-shaped expression.
fn predicate_expression_fragment(line_text: &str) -> String {
    let trimmed = line_text.trim();
    if trimmed.contains("==")
        || trimmed.contains("!=")
        || trimmed.contains("<=")
        || trimmed.contains(">=")
    {
        return trimmed.to_string();
    }
    let Some((lhs, rhs)) = trimmed.split_once('=') else {
        return trimmed.to_string();
    };
    let lhs = lhs.trim();
    if lhs.is_empty()
        || lhs.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        || !lhs
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return trimmed.to_string();
    }
    rhs.trim().to_string()
}

fn strip_outer_parens(text: &str) -> &str {
    let text = text.trim();
    if !text.starts_with('(') {
        return text;
    }
    let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return text;
    };
    if inner.contains(['(', ')']) {
        text
    } else {
        inner.trim()
    }
}

fn atom_has_receiver_state_operand(owner: &PythonOwner, atom: &str) -> bool {
    comparison_pieces(atom).into_iter().any(|piece| {
        let piece = piece.trim();
        if literal_value(piece).is_some() || python_string_literal_value(piece).is_some() {
            return false;
        }
        if piece == "self" || piece.starts_with("self.") {
            return true;
        }
        let root = operand_name(piece);
        let base = root.split('.').next().unwrap_or(root);
        if owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == base)
        {
            // Qualified parameter reads (for example `response.status_code`)
            // are still call-input projections, not receiver state (#18217).
            return false;
        }
        piece.contains('.')
    })
}

/// Splits a comparison atom on relational and equality operators outside quotes.
fn comparison_pieces(atom: &str) -> Vec<String> {
    let bytes = atom.as_bytes();
    let mut pieces = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'=' if bytes.get(index + 1) == Some(&b'=')
                && bytes.get(index.wrapping_sub(1)) != Some(&b'!') =>
            {
                push_piece(atom, &mut pieces, &mut start, index);
                index += 2;
                start = index;
            }
            b'!' if bytes.get(index + 1) == Some(&b'=') => {
                push_piece(atom, &mut pieces, &mut start, index);
                index += 2;
                start = index;
            }
            b'<' | b'>' => {
                let len = usize::from(bytes.get(index + 1) == Some(&b'=')) + 1;
                push_piece(atom, &mut pieces, &mut start, index);
                index += len;
                start = index;
            }
            _ => index += 1,
        }
    }
    push_piece(atom, &mut pieces, &mut start, bytes.len());
    pieces
}

fn push_piece(source: &str, pieces: &mut Vec<String>, start: &mut usize, end: usize) {
    if end > *start
        && let Some(piece) = source.get(*start..end)
    {
        let piece = piece.trim();
        if !piece.is_empty() {
            pieces.push(piece.to_string());
        }
    }
    *start = end;
}

#[cfg(test)]
mod atom_pair_tests {
    use super::changed_comparison_atom;

    #[test]
    fn parameter_only_or_branch_is_not_a_receiver_atom_gate() -> Result<(), String> {
        let pair = changed_comparison_atom(
            "        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
            "        if token != \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
        )
        .ok_or_else(|| "fixture must identify one changed atom".to_string())?;
        assert_eq!(pair.0, "token == \"\"");
        assert_eq!(pair.1, "token != \"\"");
        Ok(())
    }

    #[test]
    fn or_then_and_branch_locates_receiver_atom() -> Result<(), String> {
        let pair = changed_comparison_atom(
            "        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
            "        if token == \"\" or (token == \"rc\" and self.minor == self.patch >= 0):",
        )
        .ok_or_else(|| "fixture must identify one changed atom".to_string())?;
        assert_eq!(pair.0, "self.minor == self.patch == 0");
        assert_eq!(pair.1, "self.minor == self.patch >= 0");
        Ok(())
    }
}
