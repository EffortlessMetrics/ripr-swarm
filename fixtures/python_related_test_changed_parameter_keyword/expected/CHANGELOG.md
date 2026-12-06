# Golden Output Changes

## Pending — python_related_test_changed_parameter_keyword (1)

Reason:
RIPR-SPEC-0238: related rows lead with a test passing the changed parameter by keyword (#15292)

Command:
`cargo xtask goldens bless python_related_test_changed_parameter_keyword --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_related_test_changed_parameter_keyword (2)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_related_test_changed_parameter_keyword --reason "..."`

Updated:
- `expected/human.txt`
