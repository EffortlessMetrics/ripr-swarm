# Golden Output Changes

## Pending — rust_record_literal_argument_boundary_on_read_field_control (1)

Reason:
RIPR-SPEC-0001: #17961 a record literal argument feeds the owner only the fields it reads

Command:
`cargo xtask goldens bless rust_record_literal_argument_boundary_on_read_field_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
