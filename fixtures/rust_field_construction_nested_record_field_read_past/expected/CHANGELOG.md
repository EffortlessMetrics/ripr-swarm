# Golden Output Changes

## Pending — rust_field_construction_nested_record_field_read_past (1)

Reason:
RIPR-SPEC-0001: a read past a changed nested record field keeps both findings unconfirmed (#17154)

Command:
`cargo xtask goldens bless rust_field_construction_nested_record_field_read_past --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
