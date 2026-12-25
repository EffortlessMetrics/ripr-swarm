# Golden Output Changes

## Pending — invisible_change_byte_literal_input (1)

Reason:
RIPR-SPEC-0197: byte literals are read as u8 integers by the both-versions fold (#19705)

Command:
`cargo xtask goldens bless invisible_change_byte_literal_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
