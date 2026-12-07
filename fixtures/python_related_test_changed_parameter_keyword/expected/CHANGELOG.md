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
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_related_test_changed_parameter_keyword --reason "..."`

Updated:
- `expected/human.txt`
