# Golden Output Changes

## Pending — python_slice_comparison_witness_control (1)

Reason:
RIPR-SPEC-0028: new honesty-corpus subject for a changed slice comparison (#15287)

Command:
`cargo xtask goldens bless python_slice_comparison_witness_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_slice_comparison_witness_control (2)

Reason:
RIPR-SPEC-0028: re-render after merging main; the human report wording changed on main, check.json and every class are unchanged (#15287)

Command:
`cargo xtask goldens bless python_slice_comparison_witness_control --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_slice_comparison_witness_control (3)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_slice_comparison_witness_control --reason "..."`

Updated:
- `expected/human.txt`
