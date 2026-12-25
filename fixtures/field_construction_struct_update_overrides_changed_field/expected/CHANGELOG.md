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
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless field_construction_struct_update_overrides_changed_field --reason "..."`

Updated:
- `expected/human.txt`
