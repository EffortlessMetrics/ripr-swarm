//! The integers tried to find an input that tells two versions apart.

use super::super::SEPARATION_WIDE_GRID;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, AstToken, SyntaxKind, ast};

/// The values that each of `inputs` integers takes: fixed ones, then those
/// that either version spells and their neighbours, as comparisons turn there.
pub(super) fn separation_grid(inputs: usize, current: &str, baseline: &str) -> Vec<i128> {
    let (mut grid, most) = match inputs {
        1 => (SEPARATION_WIDE_GRID.to_vec(), 24),
        2 | 3 => (vec![0, 1, 2, 3, 5, 6, 7, 10], 16),
        _ => (vec![0, 1], 8),
    };
    let mut spelled = spelled_integers(current);
    spelled.extend(spelled_integers(baseline));
    let above = spelled.iter().filter_map(|value| value.checked_add(1));
    let below = spelled.iter().filter_map(|value| value.checked_sub(1));
    for value in spelled.iter().copied().chain(above).chain(below) {
        if grid.len() < most && !grid.contains(&value) {
            grid.push(value);
        }
    }
    grid
}

/// The integer literals in the body of `function`, also negated after a minus.
fn spelled_integers(function: &str) -> Vec<i128> {
    let body = parse_clean_source_file_memoized(function).and_then(|parse| {
        let tree = parse.tree();
        tree.syntax().descendants().find_map(ast::Fn::cast)?.body()
    });
    let mut values = Vec::new();
    let mut after_minus = false;
    let elements = body
        .iter()
        .flat_map(|body| body.syntax().descendants_with_tokens());
    for token in elements.filter_map(|element| element.into_token()) {
        if token.kind().is_trivia() {
            continue;
        }
        after_minus = match ast::IntNumber::cast(token.clone()).map(|number| number.value()) {
            Some(Ok(value)) => {
                if let Ok(value) = i128::try_from(value) {
                    values.extend(after_minus.then_some(-value));
                    values.push(value);
                }
                false
            }
            _ => token.kind() == SyntaxKind::MINUS,
        };
    }
    values
}
