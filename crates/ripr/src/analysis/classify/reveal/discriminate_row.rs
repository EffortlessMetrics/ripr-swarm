//! Which assertion row, if any, established a `yes` on discriminate (#13453).
//!
//! The stage reads the strongest oracle strength among the related
//! assertions. That strength often has several holders, and only one of them
//! may notice the change: under `a * 2` to `a + 2`, `d(2) == 4` passes on both
//! versions and `d(3) == 5` does not, yet both are strong exact assertions.
//! Naming the first holder would name a test that cannot notice the change.
//!
//! A row is therefore recorded only when the choice is settled:
//!
//! - a rule that evaluated the assertion on both versions found they differ;
//!   or
//! - it is the only row at the winning strength whose observation of the
//!   change is confirmed.
//!
//! In every other case no row is recorded, and the stage carries no `tests`.

use crate::domain::RelatedTestRowIdentity;

/// The confirmed or separating rows at the highest such strength seen so far,
/// reduced to what the final choice needs.
#[derive(Default)]
pub(super) struct DiscriminateRow {
    rank: u8,
    separating: Option<RelatedTestRowIdentity>,
    only: Option<RelatedTestRowIdentity>,
    tied: bool,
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
        let identity = identity();
        if separates && self.separating.is_none() {
            self.separating = Some(identity.clone());
        }
        match &self.only {
            None => self.only = Some(identity),
            // The same assertion can be read through two relations.
            Some(only) => self.tied |= *only != identity,
        }
    }

    /// The row that established the stage at `winning_rank`, when settled.
    pub(super) fn established(self, winning_rank: u8) -> Option<RelatedTestRowIdentity> {
        if self.rank != winning_rank {
            return None;
        }
        self.separating.or(self.only.filter(|_| !self.tied))
    }
}

#[cfg(test)]
mod tests;
