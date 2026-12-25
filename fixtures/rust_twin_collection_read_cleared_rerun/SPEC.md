# Fixture: rust_twin_collection_read_cleared_rerun

Spec: RIPR-SPEC-0228

## Given

`c.add(20)` runs the owner. The other compared side `d` runs the owner, clears the compared field (`d.items.clear()`) and runs the owner again; then `assert_eq!(c.items, d.items)` compares the collections (#19220). The clear erases `d`'s first call, so both sides hold only the owner's value and a wrong push moves them together.

## When

`ripr check` analyzes the changed push argument (`x + 1` -> `x`).

## Then

The finding is not `exposed`: each side's history starts at its last unconditional full rewrite of the compared field, and the two histories match.

## Must Not

Credit the comparison as an observer of the pushed value.
