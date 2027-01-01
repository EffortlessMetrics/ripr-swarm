//! The integer arguments at which two versions of an owner are compared to
//! find a call that tells them apart.
//!
//! #21289: a fixed list of small values missed every change behind a larger
//! one. `a > 0 && n > 50` differs from `a > 0 && n >= 50` only at `n == 50`,
//! so no difference was found, the reading stopped, and a test of `f(1, 90)`
//! and `f(0, 50)` kept its `exposed` reading. The values that an owner
//! spells, and their neighbours, are where its comparisons turn, so they are
//! tried too.

use super::owner_fold::OwnerFold;
use super::{SEPARATION_WIDE_GRID, Token, tokenize};

const SMALL_GRID: [i128; 8] = [0, 1, 2, 3, 5, 6, 7, 10];
/// Every parameter takes each value, so this bounds the calls folded for a
/// three-parameter owner to 16 cubed.
const MAX_SPELLED_VALUES: usize = 8;
/// #21321: four parameters take eight values each, which is as many calls.
/// The ones that the versions spell matter most.
const LEAST_GRID: [i128; 2] = [0, 1];
const MAX_VALUES_OF_FOUR: usize = 8;
/// The neighbours of the last `char` and of the surrogates between two ranges
/// of `char`. A `char` parameter is read as a number (#21280) and never holds
/// one of these, so a difference there is none for any call.
const NEVER_A_CHAR: [i128; 3] = [0xd800, 0xdfff, 0x11_0000];

/// The values each of `parameters` parameters takes: the fixed values, then
/// those that either version spells, including their shared guards.
pub(super) fn separation_grid(
    parameters: usize,
    current: &OwnerFold,
    baseline: &OwnerFold,
    guards: Option<&str>,
) -> Vec<i128> {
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
    let spelled = spelled_integers(current.text())
        .into_iter()
        .chain(spelled_integers(baseline.text()))
        .chain(guards.into_iter().flat_map(spelled_integers))
        .collect::<Vec<_>>();
    // The spelled values first: a neighbour matters only for a comparison
    // that shifts its operand (`n + 1 > 50`).
    let above = spelled.iter().filter_map(|value| value.checked_add(1));
    let below = spelled.iter().filter_map(|value| value.checked_sub(1));
    let beside = above
        .chain(below)
        // A sign guard such as `n.is_positive()` compares to an implicit
        // zero. The fixed grid already tries +1 but has no negative input.
        .chain(guards.map(|_| -1))
        .filter(|value| !NEVER_A_CHAR.contains(value));
    for value in spelled.iter().copied().chain(beside) {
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
/// minus sign stands before it.
fn spelled_integers(function: &str) -> Vec<i128> {
    let Some(tokens) = function
        .find('{')
        .and_then(|open| tokenize(&function[open..]))
    else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut after_minus = false;
    for token in &tokens {
        if let Token::Int(value) = token {
            if after_minus {
                values.extend(value.checked_neg());
            }
            values.push(*value);
        }
        after_minus = matches!(token, Token::Symbol("-"));
    }
    values
}

#[cfg(test)]
mod tests;
