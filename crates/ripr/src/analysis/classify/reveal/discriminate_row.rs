//! Which assertion rows may have established a `yes` on discriminate (#13453).
//!
//! The stage reads the strongest oracle strength among the related
//! assertions. An assertion at that strength can still pass on both versions:
//! under `a * 2` to `a + 2`, `d(2) == 4` holds before and after, and `d(3) == 5`
//! does not. Neither its strength nor being the only such assertion shows that
//! it notices the change.
//!
//! So a row a rule already compared on both versions is settled here, and the
//! other confirmed rows are only candidates. The caller names one after it has
//! evaluated the owner on both versions, and names none otherwise.

use crate::domain::RelatedTestRowIdentity;

/// The confirmed or separating rows at the highest such strength seen so far.
#[derive(Default)]
pub(super) struct DiscriminateRow {
    rank: u8,
    separating: Option<RelatedTestRowIdentity>,
    candidates: Vec<RelatedTestRowIdentity>,
}

impl DiscriminateRow {
    /// Reads one credited assertion. `separates` is whether a rule compared
    /// its outcome on both versions and found them different; `confirmed` is
    /// whether it is known to observe the change.
    pub(super) fn read(
        &mut self,
        rank: u8,
        separates: bool,
        confirmed: bool,
        identity: impl FnOnce() -> RelatedTestRowIdentity,
    ) {
        if rank < self.rank || !(separates || confirmed) {
            return;
        }
        if rank > self.rank {
            *self = Self {
                rank,
                ..Self::default()
            };
        }
        if separates {
            self.separating.get_or_insert_with(identity);
        } else {
            self.candidates.push(identity());
        }
    }

    /// The settled row and the candidates at `winning_rank`.
    pub(super) fn at(
        self,
        winning_rank: u8,
    ) -> (Option<RelatedTestRowIdentity>, Vec<RelatedTestRowIdentity>) {
        if self.rank == winning_rank {
            (self.separating, self.candidates)
        } else {
            (None, Vec::new())
        }
    }
}

#[cfg(test)]
mod tests;
