# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding (1)

Reason:
RIPR-SPEC-0443: a bare namesake call or a rebound binding beside an own-crate qualified call stays below exposed on the one-line tail if arm (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding (2)

Reason:
RIPR-SPEC-0443: add the human-full projection the honesty corpus reads for the #16968 bare-namesake and rebound-binding cases

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding --reason "..."`

Updated:
- `expected/human.txt`
