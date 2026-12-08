# Golden Output Changes

## Pending — python_bool_boundary_call_computed_argument_no_card (1)

Reason:
RIPR-SPEC-0028: a truthiness assertion whose owner call passes a repeated-string or computed input to the changed comparison withholds the Python repair target and card (#17344)

Command:
`cargo xtask goldens bless python_bool_boundary_call_computed_argument_no_card --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
