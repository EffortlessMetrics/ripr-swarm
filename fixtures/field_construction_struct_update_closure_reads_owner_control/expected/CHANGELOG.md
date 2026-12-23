# Golden Output Changes

## Pending — field_construction_struct_update_closure_reads_owner_control (1)

Reason:
RIPR-SPEC-0094: #18807 an owner value passed to a closure keeps its credit

Command:
`cargo xtask goldens bless field_construction_struct_update_closure_reads_owner_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
