//! How the changed lines of a check are handed to the classify pool (#8629).

use rayon::prelude::*;

/// `classify` over `items`, in order, each one its own task on the current
/// pool.
///
/// rayon splits a list into a few blocks for each worker, and an idle worker
/// can take a whole block but no part of one. The changed lines of one file
/// stand together, and a line of a function that thousands of tests reach
/// takes seconds. Such a block kept one worker busy for minutes while the
/// others had nothing left to take. One line costs far more than one task, so
/// the finer split has no price.
pub(super) fn classify_each<T: Sync, R: Send>(
    items: &[T],
    classify: impl Fn(&T) -> R + Sync + Send,
) -> Vec<R> {
    items.par_iter().with_max_len(1).map(classify).collect()
}

#[cfg(test)]
mod tests;
