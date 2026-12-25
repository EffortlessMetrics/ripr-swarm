//! The integer arguments at which two versions of an owner are compared to
//! find a call that tells them apart.
//!
//! #21289: a fixed list of small values missed every change behind a larger
//! one. `a > 0 && n > 50` differs from `a > 0 && n >= 50` only at `n == 50`,
//! so no difference was found, the reading stopped, and a test of `f(1, 90)`
//! and `f(0, 50)` kept its `exposed` reading. The values that an owner
//! spells, and their neighbours, are where its comparisons turn, so they are
//! tried too.

use super::SEPARATION_WIDE_GRID;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, AstToken, SyntaxKind, ast};

const SMALL_GRID: [i128; 8] = [0, 1, 2, 3, 5, 6, 7, 10];
/// Every parameter takes each value, so this bounds the calls folded for a
/// three-parameter owner to 16 cubed.
const MAX_SPELLED_VALUES: usize = 8;
/// #21321: four parameters take eight values each, which is as many calls.
/// The ones that the versions spell matter most.
const LEAST_GRID: [i128; 2] = [0, 1];
const MAX_VALUES_OF_FOUR: usize = 8;

/// The values each of `parameters` parameters takes: the fixed values, then
/// those that either version spells.
pub(super) fn separation_grid(parameters: usize, current: &str, baseline: &str) -> Vec<i128> {
    let mut grid = match parameters {
        1 => SEPARATION_WIDE_GRID.to_vec(),
        2 | 3 => SMALL_GRID.to_vec(),
        _ => LEAST_GRID.to_vec(),
    };
    let most = if parameters > 3 {
        MAX_VALUES_OF_FOUR
    } else {
        grid.len() + MAX_SPELLED_VALUES
    };
    let spelled = spelled_integers(current)
        .into_iter()
        .chain(spelled_integers(baseline))
        .collect::<Vec<_>>();
    // The spelled values first: a neighbour matters only for a comparison
    // that shifts its operand (`n + 1 > 50`).
    let above = spelled.iter().filter_map(|value| value.checked_add(1));
    let below = spelled.iter().filter_map(|value| value.checked_sub(1));
    for value in spelled.iter().copied().chain(above).chain(below) {
        if grid.len() == most {
            break;
        }
        if !grid.contains(&value) {
            grid.push(value);
        }
    }
    grid
}

/// The integer literals in the body of `function`, each also negated when a
/// minus sign stands before it. They are read from the syntax, so a body with
/// statements (#21486) spells its values too.
fn spelled_integers(function: &str) -> Vec<i128> {
    let Some(body) = parse_clean_source_file_memoized(function).and_then(|parse| {
        parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?
            .body()
    }) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut after_minus = false;
    for token in body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
    {
        if let Some(value) = ast::IntNumber::cast(token.clone())
            .and_then(|number| i128::try_from(number.value().ok()?).ok())
        {
            if after_minus {
                values.extend(value.checked_neg());
            }
            values.push(value);
        }
        after_minus = token.kind() == SyntaxKind::MINUS;
    }
    values
}

#[cfg(test)]
mod tests;
