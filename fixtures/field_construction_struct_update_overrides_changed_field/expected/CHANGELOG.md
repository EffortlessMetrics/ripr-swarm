# Golden Output Changes

## Pending — field_construction_struct_update_overrides_changed_field (1)

Reason:
RIPR-SPEC-0094: #18807 a struct update that sets the changed field does not carry the owner value

Command:
`cargo xtask goldens bless field_construction_struct_update_overrides_changed_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_construction_struct_update_overrides_changed_field (2)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless field_construction_struct_update_overrides_changed_field --reason "..."`

Updated:
- `expected/human.txt`
