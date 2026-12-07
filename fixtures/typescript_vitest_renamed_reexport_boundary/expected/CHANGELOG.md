# Golden Output Changes

## Pending — typescript_vitest_renamed_reexport_boundary

Reason:
RIPR-SPEC-0224: re-export locals witness the boundary (#16470)

Command:
`cargo xtask goldens bless typescript_vitest_renamed_reexport_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_vitest_renamed_reexport_boundary (1)

Reason:
RIPR-SPEC-0224: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless typescript_vitest_renamed_reexport_boundary --reason "..."`

Updated:
- `expected/human.txt`
