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
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_operator_branch_not_driven --reason "..."`

Updated:
- `expected/human.txt`
