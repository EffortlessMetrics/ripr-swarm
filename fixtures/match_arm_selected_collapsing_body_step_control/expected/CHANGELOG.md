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

## Pending — match_arm_selected_collapsing_body_step_control (2)

Reason:
RIPR-SPEC-0122 (#20283): the Write a test for it block names the inputs its stub already holds, on one added line above the command; no class, route or JSON change. The bless also writes the Evidence terms block at its current place above Start here (#17835), which the comparison already accepted.

Command:
`cargo xtask goldens bless match_arm_selected_collapsing_body_step_control --reason "..."`

Updated:
- `expected/human.txt`
