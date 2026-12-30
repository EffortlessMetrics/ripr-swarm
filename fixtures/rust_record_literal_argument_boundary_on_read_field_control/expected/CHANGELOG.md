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

## Pending — rust_record_literal_argument_boundary_on_read_field_control (2)

Reason:
RIPR-SPEC-0186: #16114 same-test pairing reads a record literal's read-field initializer, so the predicate pairs too

Command:
`cargo xtask goldens bless rust_record_literal_argument_boundary_on_read_field_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_record_literal_argument_boundary_on_read_field_control (3)

Reason:
RIPR-SPEC-0001: the finding names the test call at which the old and the new condition give different answers (#21440)

Command:
`cargo xtask goldens bless rust_record_literal_argument_boundary_on_read_field_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
