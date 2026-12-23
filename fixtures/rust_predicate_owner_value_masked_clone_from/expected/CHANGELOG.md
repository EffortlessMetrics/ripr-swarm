# Golden Output Changes

## Pending — rust_predicate_owner_value_masked_clone_from (1)

Reason:
RIPR-SPEC-0094: clone_from overwrite masks the owner value

Command:
`cargo xtask goldens bless rust_predicate_owner_value_masked_clone_from --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
