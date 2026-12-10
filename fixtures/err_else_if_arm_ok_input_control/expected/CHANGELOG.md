# Golden Output Changes

## Pending — err_else_if_arm_ok_input_control (1)

Reason:
RIPR-SPEC-0197: else-if chain error arm owner pin (#15274)

Command:
`cargo xtask goldens bless err_else_if_arm_ok_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_else_if_arm_ok_input_control (2)

Reason:
RIPR-SPEC-0197: recapture after #17185 moved the evidence legend

Command:
`cargo xtask goldens bless err_else_if_arm_ok_input_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — err_else_if_arm_ok_input_control (3)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless err_else_if_arm_ok_input_control --reason "..."`

Updated:
- `expected/human.txt`
