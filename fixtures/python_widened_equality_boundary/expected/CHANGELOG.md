# Golden Output Changes

## Pending — python_widened_equality_boundary (1)

Reason:
RIPR-SPEC-0238: a call at equality takes the same branch after widening (#18448)

Command:
`cargo xtask goldens bless python_widened_equality_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
