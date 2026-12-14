# Golden Output Changes

## Pending — vec_index_first_element_zero_input_control (1)

Reason:
RIPR-SPEC-0197: a one-element vec index of a call reads as the bare call at a literal input where both versions agree (#18860)

Command:
`cargo xtask goldens bless vec_index_first_element_zero_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — vec_index_first_element_zero_input_control (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless vec_index_first_element_zero_input_control --reason "..."`

Updated:
- `expected/human.txt`
