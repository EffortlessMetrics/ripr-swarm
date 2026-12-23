# Golden Output Changes

## Pending — match_arm_selected_collapsing_body_step_control (1)

Reason:
RIPR-SPEC-0229: a value-collapsing step in a selected arm's body leaves the arm unconfirmed (#17871)

Command:
`cargo xtask goldens bless match_arm_selected_collapsing_body_step_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
