# Golden Output Changes

## Pending — rust_field_construction_other_branch_call (1)

Reason:
RIPR-SPEC-0443: a call that takes the other branch does not confirm a changed literal (#16524)

Command:
`cargo xtask goldens bless rust_field_construction_other_branch_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
