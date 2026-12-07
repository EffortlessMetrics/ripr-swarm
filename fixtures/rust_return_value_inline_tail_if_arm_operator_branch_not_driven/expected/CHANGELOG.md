# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_operator_branch_not_driven (1)

Reason:
RIPR-SPEC-0001: graduate the #16150 operator-branch false promotion into the honesty corpus (#15274)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_operator_branch_not_driven --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_operator_branch_not_driven (2)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_operator_branch_not_driven --reason "..."`

Updated:
- `expected/human.txt`
