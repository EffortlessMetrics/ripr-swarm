# Golden Output Changes

## Pending — rust_record_literal_argument_field_overwritten_by_owner (1)

Reason:
RIPR-SPEC-0186: #16114 a field the owner overwrites carries no record-literal boundary input

Command:
`cargo xtask goldens bless rust_record_literal_argument_field_overwritten_by_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
