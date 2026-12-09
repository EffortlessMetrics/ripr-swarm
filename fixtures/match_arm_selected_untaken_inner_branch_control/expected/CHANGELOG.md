# Golden Output Changes

## Pending — match_arm_selected_untaken_inner_branch_control (1)

Reason:
RIPR-SPEC-0229: a selected arm confirms a one-line body edit only when the arm always evaluates the changed part (#17871)

Command:
`cargo xtask goldens bless match_arm_selected_untaken_inner_branch_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
