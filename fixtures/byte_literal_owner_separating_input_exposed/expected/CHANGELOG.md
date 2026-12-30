# Golden Output Changes

## Pending — byte_literal_owner_separating_input_exposed (1)

Reason:
RIPR-SPEC-0197: byte literals are read as u8 integers by the both-versions fold (#19705)

Command:
`cargo xtask goldens bless byte_literal_owner_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
