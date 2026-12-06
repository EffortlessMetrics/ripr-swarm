# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_neither_version (1)

Reason:
RIPR-SPEC-0443: an own-crate qualified exact pin on a one-line tail if arm is credited only where the call takes the changed arm and pins one version's value (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_neither_version --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_neither_version (2)

Reason:
RIPR-SPEC-0443: add the human-full projection the honesty corpus reads for the one-line arm crate-qualified pin cases (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_neither_version --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_neither_version (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_neither_version --reason "..."`

Updated:
- `expected/human.txt`
