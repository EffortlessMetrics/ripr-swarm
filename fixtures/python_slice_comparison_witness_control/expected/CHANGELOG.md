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
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_slice_comparison_witness_control --reason "..."`

Updated:
- `expected/human.txt`
