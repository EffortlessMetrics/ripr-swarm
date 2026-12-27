# Golden Output Changes

## Pending — python_field_default_read_control (1)

Reason:
RIPR-SPEC-0238: a read of the changed field default keeps its credit (#20389)

Command:
`cargo xtask goldens bless python_field_default_read_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
