# Golden Output Changes

## Pending — rust_field_construction_other_branch_call (1)

Reason:
RIPR-SPEC-0443: a call that takes the other branch does not confirm a changed literal (#16524)

Command:
`cargo xtask goldens bless rust_field_construction_other_branch_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_other_branch_call (2)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_field_construction_other_branch_call --reason "..."`

Updated:
- `expected/human.txt`
