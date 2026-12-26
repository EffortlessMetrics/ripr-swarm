//! Which assertion rows may have established a `yes` on discriminate (#13453).
//!
//! The stage reads the strongest oracle strength among the related
//! assertions. An assertion at that strength can still pass on both versions:
//! under `a * 2` to `a + 2`, `d(2) == 4` holds before and after, and `d(3) == 5`
//! does not. It can also fail on the change: an integer sign test is credited
//! because its answer differs between the versions, whichever of them it
//! passes on.
//!
//! So these rows are only candidates. The caller names one after it has
//! evaluated the owner on both versions, and names none otherwise.

use crate::domain::RelatedTestRowIdentity;

/// The confirmed rows at the highest such strength seen so far.
#[derive(Default)]
pub(super) struct DiscriminateRow {
    rank: u8,
    candidates: Vec<RelatedTestRowIdentity>,
}

impl DiscriminateRow {
    /// Reads one credited assertion. `confirmed` is whether it is known to
    /// observe the change.
    pub(super) fn read(
        &mut self,
        rank: u8,
        confirmed: bool,
        identity: impl FnOnce() -> RelatedTestRowIdentity,
    ) {
        if rank < self.rank || !confirmed {
            return;
        }
        if rank > self.rank {
            *self = Self {
                rank,
                ..Self::default()
            };
        }
        self.candidates.push(identity());
    }

    /// The candidates at `winning_rank`.
    pub(super) fn at(self, winning_rank: u8) -> Vec<RelatedTestRowIdentity> {
        if self.rank == winning_rank {
            self.candidates
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests;
