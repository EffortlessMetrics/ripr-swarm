//! #15484: the route to a complete run when no budget raise can select the
//! whole diff.

use super::PartialDiffScope;

/// The sentence every CLI partial-scope surface adds after its widen
/// instruction when the whole diff cannot be selected in one run.
pub(crate) const NARROW_DIFF_ROUTE: &str = "The whole diff exceeds the current analysis-cost \
    limits, so each raise selects only one more part of it: to analyze every changed file, \
    narrow the diff with a PATH argument (`ripr check <path>...`) or a nearer `--base`";

impl PartialDiffScope {
    /// [`NARROW_DIFF_ROUTE`] when a file was left out and no budget pair
    /// selects the whole diff ([`Self::whole_diff_budgets`] is `None`).
    /// Following the next-file minimums then adds one file per run and never
    /// completes, so the widen advice alone would loop. `None` when the
    /// raise can complete the run, including when every enabled file was
    /// already selected. The route is CLI-shaped, so the editor surface does
    /// not use it.
    pub(crate) fn narrow_diff_route(&self) -> Option<&'static str> {
        (self.whole_diff_budgets.is_none() && self.next_file_changed_lines.is_some())
            .then_some(NARROW_DIFF_ROUTE)
    }
}

#[cfg(test)]
mod tests;
