# Golden Output Changes

## Pending — invisible_change_tuple_receiver_separating_input (1)

Reason:
RIPR-SPEC-0197: tuple-field receiver fold pair for #19009

Command:
`cargo xtask goldens bless invisible_change_tuple_receiver_separating_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — invisible_change_tuple_receiver_separating_input (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless invisible_change_tuple_receiver_separating_input --reason "..."`

Updated:
- `expected/human.txt`
