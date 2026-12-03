# Golden Output Changes

## Pending — rust_field_construction_long_field_name_loop_shadow (1)

Reason:
RIPR-SPEC-0225: new #16551 shadowed or foreign field-read control

Command:
`cargo xtask goldens bless rust_field_construction_long_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_construction_long_field_name_loop_shadow (2)

Reason:
RIPR-SPEC-0225: add the full human golden for the #16551 control

Command:
`cargo xtask goldens bless rust_field_construction_long_field_name_loop_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_construction_long_field_name_loop_shadow (3)

Reason:
RIPR-SPEC-0225: The independent loop record's lift assertion cannot observe the owner's result. Keep weak classifications and show only the genuine p.x assertion on the owner (#16551).

Command:
`cargo xtask goldens bless rust_field_construction_long_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
