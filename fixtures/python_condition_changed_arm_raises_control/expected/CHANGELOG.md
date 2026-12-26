# Golden Output Changes

## Pending — python_condition_changed_arm_raises_control (1)

Reason:
RIPR-SPEC-0238: #20393 new control, a raises pin whose input changes arm keeps exposed

Command:
`cargo xtask goldens bless python_condition_changed_arm_raises_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
