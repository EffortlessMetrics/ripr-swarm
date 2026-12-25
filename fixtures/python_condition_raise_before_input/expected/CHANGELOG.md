# Golden Output Changes

## Pending — python_condition_raise_before_input (1)

Reason:
RIPR-SPEC-0028: a call that never reaches the changed condition is no boundary witness (#20271)

Command:
`cargo xtask goldens bless python_condition_raise_before_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_condition_raise_before_input (2)

Reason:
RIPR-SPEC-0028: a call that never reaches the changed condition is no boundary witness (#20271)

Command:
`cargo xtask goldens bless python_condition_raise_before_input --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_condition_raise_before_input (3)

Reason:
RIPR-SPEC-0028: the refusal names the step shown to raise a TypeError instead of the expected exception (#20271)

Command:
`cargo xtask goldens bless python_condition_raise_before_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
