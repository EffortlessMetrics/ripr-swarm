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

## Pending — match_arm_selected_kept_value_branch_control (2)

Reason:
RIPR-SPEC-0122: no stub block when repair finds the bound seam gripped whole (#19534)

Command:
`cargo xtask goldens bless match_arm_selected_kept_value_branch_control --reason "..."`

Updated:
- `expected/human.txt`
