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
//!
//! [`LEGACY_PYTHON_REPAIR_CARD_ROWS`] holds the fixtures not yet moved from
//! the earlier shared table. The admission size cap kept the move to two pull
//! requests; the table only shrinks and a new fixture never adds a row to it.

use self::RepairCardAlignment::{Direct, FamilySelection, NoStrongOracle, Orthogonal};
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

/// `(fixture directory, alignment category, number of cards)` for fixtures
/// still pinned here instead of in their own `{REPAIR_CARDS_FILE}`.
///
/// Do not add rows: give the fixture its file. A fixture with both a row and
/// a file is refused, so moving one is deleting its row and adding its file.
pub(super) const LEGACY_PYTHON_REPAIR_CARD_ROWS: &[(&str, RepairCardAlignment, usize)] = &[
    ("python_route_response_shadowed_dict", Orthogonal, 1),
    ("python_route_response_sibling", Orthogonal, 1),
    ("python_route_response_tuple_dict", Orthogonal, 1),
    ("python_route_response_unpacked_options", Orthogonal, 1),
    ("python_same_line_duplicate_collapse", NoStrongOracle, 1),
    ("python_same_stem_sibling_owner_not_related", Direct, 1),
    (
        "python_self_container_record_unread_no_exposed_credit",
        Direct,
        1,
    ),
    (
        "python_sibling_raise_message_pattern_no_credit",
        FamilySelection,
        1,
    ),
    ("python_slice_comparison_no_witness", Direct, 1),
    ("python_sort_direction_no_exposed_credit", Direct, 1),
    ("python_src_layout_package_import", Direct, 1),
    ("python_src_layout_repair_gap", NoStrongOracle, 1),
    ("python_star_import_rival_binding", Orthogonal, 1),
    (
        "python_string_transform_far_input_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_strip_side_no_exposed_credit", Direct, 1),
    ("python_test_placement_verify", NoStrongOracle, 2),
    ("python_truthiness_swap_no_exposed_credit", Direct, 1),
    ("python_try_handler_unentered_weakly_exposed", Direct, 1),
    (
        "python_uncredited_bool_assert_off_boundary",
        NoStrongOracle,
        1,
    ),
    (
        "python_unittest_assert_true_overridden_in_class_weak",
        NoStrongOracle,
        1,
    ),
    ("python_unittest_basic", NoStrongOracle, 1),
    ("python_unittest_oracle_shapes", NoStrongOracle, 1),
    (
        "python_unittest_patched_class_receivers_weak",
        NoStrongOracle,
        1,
    ),
    ("python_unreached_get_default", Direct, 1),
    ("python_unreached_get_default_unused_helper", Direct, 1),
    ("python_unreached_match_arm", Direct, 1),
    ("python_while_counter_past_bound", Direct, 1),
    ("python_wrong_receiver_assertion", Orthogonal, 1),
];

/// Number of fixtures in [`LEGACY_PYTHON_REPAIR_CARD_ROWS`] when the table
/// was frozen. Lower it as fixtures move; never raise it.
pub(super) const LEGACY_FIXTURE_CEILING: usize = 28;
