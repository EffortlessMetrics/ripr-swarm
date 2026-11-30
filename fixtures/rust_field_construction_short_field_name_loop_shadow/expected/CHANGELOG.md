# Golden Output Changes

## Pending — rust_field_construction_short_field_name_loop_shadow (1)

Reason:
RIPR-SPEC-0001: new #15274 short-field control fixture

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (2)

Reason:
RIPR-SPEC-0001: re-bless #15274 control after merging main's human wording

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (3)

Reason:
RIPR-SPEC-0225: #16551 the shadowed or reassigned receiver now also names the missing field check

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
