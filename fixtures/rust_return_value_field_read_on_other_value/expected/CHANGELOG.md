# Golden Output Changes

## Pending — rust_return_value_field_read_on_other_value (1)

Reason:
RIPR-SPEC-0225: new #16551 shadowed or foreign field-read control

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_field_read_on_other_value (2)

Reason:
RIPR-SPEC-0225: add the full human golden for the #16551 control

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_field_read_on_other_value (3)

Reason:
RIPR-SPEC-0411: history-sync join with main (#16016); the joined tree reproduces main's expected output or keeps the import's classification with main's refusal wording

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
