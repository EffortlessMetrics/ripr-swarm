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
RIPR-SPEC-0260: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_guarded_statement_unreached_arm_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
