# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_repeated_value (1)

Reason:
RIPR-SPEC-0001: a one-line tail if arm edit probes the changed arm (#15274)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value (2)

Reason:
RIPR-SPEC-0122: rebless after merging main's #15336 Terms glosses; classes unchanged

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value (3)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/human.txt`
