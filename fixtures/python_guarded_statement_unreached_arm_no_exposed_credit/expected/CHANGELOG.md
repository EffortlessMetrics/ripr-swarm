# Golden Output Changes

## Pending — python_guarded_statement_unreached_arm_no_exposed_credit (1)

Reason:
RIPR-SPEC-0260: #15970 pins an assignment in an arm no test input enters as weakly exposed

Command:
`cargo xtask goldens bless python_guarded_statement_unreached_arm_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_guarded_statement_unreached_arm_no_exposed_credit (2)

Reason:
RIPR-SPEC-0260: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_guarded_statement_unreached_arm_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
