# Golden Output Changes

## Pending — python_recorded_container_size_only_reader (1)

Reason:
RIPR-SPEC-0238: size-only recorded-container reader does not confirm a recorded-value change (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_size_only_reader --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_recorded_container_size_only_reader (2)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_recorded_container_size_only_reader --reason "..."`

Updated:
- `expected/human.txt`
