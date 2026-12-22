//! Per-fixture inventory of Python repair cards by oracle alignment (#18468).
//!
//! `python_repair_card_corpus_pins_alignment_inventory` requires every
//! `fixtures/python*` fixture whose `expected/check.json` carries a Python
//! repair card to keep a `repair_cards.toml` beside its `SPEC.md`, with one
//! `[[card]]` table per alignment category and the number of cards in that
//! category:
//!
//! ```toml
//! [[card]]
//! alignment = "Orthogonal"
//! count = 1
//! ```
//!
//! A card that appears, disappears or changes category therefore changes a
//! reviewed file inside its own fixture, and two pull requests that add
//! different fixtures never edit the same file. The file sits outside
//! `expected/` because it is a hand-reviewed pin, not a golden: re-blessing
//! must not rewrite it. The reason a fixture carries its card lives in that
//! fixture's `SPEC.md`.

use serde::Deserialize;
use std::collections::BTreeMap;

/// File name of the per-fixture inventory, beside the fixture's `SPEC.md`.
pub(super) const REPAIR_CARDS_FILE: &str = "repair_cards.toml";

/// Alignment category of one Python repair card in the corpus inventory.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RepairCardAlignment {
    /// A strong oracle observes the changed sink by token, but the boundary
    /// gate found no call that places the changed input (#19864). The ledger
    /// has no delegatable route for this pair. Never delegated.
    ChangedSinkToken,
    /// A strong oracle observes the changed owner by name or on a bound
    /// receiver. Packet-eligible.
    Direct,
    /// A strong oracle observes the owner call through its module
    /// (`import src.lib`). The ledger has no delegatable route for this pair,
    /// so the card stays out of agent packets (#16973).
    DirectThroughModule,
    /// `no_family_relevant_assertion` or an `unknown`
    /// `other_behavior_assertion_passed_over` card. Never delegated.
    FamilySelection,
    /// `unknown` alignment with `no_strong_oracle`. Packet-eligible.
    NoStrongOracle,
    /// A strong oracle observes a different sink, or another behavior's
    /// assertion was passed over. Never delegated.
    Orthogonal,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepairCardsFile {
    #[serde(default)]
    card: Vec<RepairCardRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepairCardRow {
    alignment: RepairCardAlignment,
    count: usize,
}

/// Parses one fixture's `repair_cards.toml` into its rows.
///
/// A file that lists no card, repeats a category or pins a zero count is
/// refused: each of those would let a fixture keep a file that pins nothing.
pub(super) fn parse_repair_cards_file(
    text: &str,
) -> Result<BTreeMap<RepairCardAlignment, usize>, String> {
    let file: RepairCardsFile = toml::from_str(text).map_err(|error| error.to_string())?;
    if file.card.is_empty() {
        return Err("lists no [[card]] table; delete the file or list the cards".to_string());
    }
    let mut rows = BTreeMap::new();
    for row in file.card {
        if row.count == 0 {
            return Err(format!(
                "{:?} has count = 0; remove the table instead",
                row.alignment
            ));
        }
        if rows.insert(row.alignment, row.count).is_some() {
            return Err(format!(
                "{:?} is listed twice; keep one table per alignment",
                row.alignment
            ));
        }
    }
    Ok(rows)
}
