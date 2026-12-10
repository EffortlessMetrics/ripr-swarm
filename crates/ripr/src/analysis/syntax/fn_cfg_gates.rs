//! Run-memoized [`owner_pin::unestablished_cfg_gates_of_fn`] (#13868).
//!
//! The refusal-miss split asks for the `cfg` gates of a test and of its owner
//! once per refused assertion, and each answer parsed the whole file. A large
//! test file with many related tests was re-parsed for every one, which made
//! a scoped check of a small edit run past an hour. The answer is a pure
//! function of the source text, the function name and its line, so it is
//! memoized for the run like the other per-source syntax products.

use super::owner_pin;
use super::run_memo::{Product, memoize_with};
use std::collections::BTreeSet;

/// [`owner_pin::unestablished_cfg_gates_of_fn`], computed once per
/// `(source, name, line)` inside a run memo scope.
pub(crate) fn unestablished_cfg_gates_of_fn(
    source: &str,
    name: &str,
    line: usize,
) -> Option<BTreeSet<String>> {
    memoize_with(Product::FnCfgGates, line, name, source, || {
        owner_pin::unestablished_cfg_gates_of_fn(source, name, line)
    })
}

#[cfg(test)]
mod tests;
