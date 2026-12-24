# Golden Output Changes

## Pending — rust_predicate_owner_value_masked_clone_from (1)

Reason:
RIPR-SPEC-0186: #20121 a write that replaces the owner's value before the assertion voids the boundary pairing

Command:
`cargo xtask goldens bless rust_predicate_owner_value_masked_clone_from --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
