# Golden Output Changes

## Pending — match_arm_selected_kept_value_branch_control (1)

Reason:
RIPR-SPEC-0229: whole-body arm rewrite keeping the old value in a branch stays weakly_exposed (#19182)

Command:
`cargo xtask goldens bless match_arm_selected_kept_value_branch_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
