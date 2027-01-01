# Golden Output Changes

## Pending — python_earlier_return_arm_takes_the_input (1)

Reason:
RIPR-SPEC-0260: an early exit beside an enclosing guard keeps its rows off the guarded line (#17848)

Command:
`cargo xtask goldens bless python_earlier_return_arm_takes_the_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
