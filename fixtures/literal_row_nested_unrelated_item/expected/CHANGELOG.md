# Golden Output Changes

## Pending — literal_row_nested_unrelated_item (1)

Reason:
New control for RIPR-SPEC-0197 example 11 (#19523): an unrelated const in a nested for body must not withhold exposed.

Command:
`cargo xtask goldens bless literal_row_nested_unrelated_item --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
