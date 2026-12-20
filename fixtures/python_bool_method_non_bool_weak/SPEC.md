# Fixture: python_bool_method_non_bool_weak

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

A class method whose `and` operand `self.at` may be a non-`bool` value, so the method does not
provably return `bool` (`P("").is_dir()` returns `""`). The only test is `assert P("").is_dir()`
on an inline constructor receiver.

## When

The changed return is analyzed.

## Then

One `weakly_exposed` finding: the bare assert stays a smoke oracle.

## Must Not

Credit a bare method assert as an exact pin when the method does not provably return `bool`
(#18687). The honesty corpus independently rejects promotion after an incorrect re-bless.

## Repair card

The finding stays `weakly_exposed` with a smoke oracle, so it carries one
`no_strong_oracle` Python repair card (inventory row in
`gap_decision_ledger/tests/python_repair_card_inventory.rs`).
