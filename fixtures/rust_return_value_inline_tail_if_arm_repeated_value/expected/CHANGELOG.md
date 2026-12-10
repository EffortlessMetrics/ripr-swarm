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
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value (4)

Reason:
RIPR-SPEC-0443: the probe carries the changed arm's column, so the pin places the repeated None at the then-arm and the discriminating test reads exposed (#17463)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value (5)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value --reason "..."`

Updated:
- `expected/human.txt`
