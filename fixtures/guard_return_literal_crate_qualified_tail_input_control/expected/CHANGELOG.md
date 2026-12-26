# Golden Output Changes

## Pending — guard_return_literal_crate_qualified_tail_input_control (1)

Reason:
RIPR-SPEC-0443: crate-qualified guard-return pin (#15274)

Command:
`cargo xtask goldens bless guard_return_literal_crate_qualified_tail_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — guard_return_literal_crate_qualified_tail_input_control (2)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless guard_return_literal_crate_qualified_tail_input_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_return_literal_crate_qualified_tail_input_control (3)

Reason:
RIPR-SPEC-0005: #21486 compares the two versions of a body that has an `if` before its tail; `capped(2)` returns `2` on both, so infection now reads weak instead of yes (the class stays `weakly_exposed`)

Command:
`cargo xtask goldens bless guard_return_literal_crate_qualified_tail_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
