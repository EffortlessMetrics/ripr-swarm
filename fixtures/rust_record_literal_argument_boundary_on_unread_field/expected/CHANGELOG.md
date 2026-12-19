# Golden Output Changes

## Pending — rust_record_literal_argument_boundary_on_unread_field (1)

Reason:
RIPR-SPEC-0001: #17961 a record literal argument feeds the owner only the fields it reads

Command:
`cargo xtask goldens bless rust_record_literal_argument_boundary_on_unread_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_record_literal_argument_boundary_on_unread_field (2)

Reason:
RIPR-SPEC-0001: history-sync join of main 22dd87bf; the joined reading is recorded, intended reading tracked in #17712

Command:
`cargo xtask goldens bless rust_record_literal_argument_boundary_on_unread_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
