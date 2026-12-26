# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_other_branch (1)

Reason:
RIPR-SPEC-0443: an own-crate qualified exact pin on a one-line tail if arm is credited only where the call takes the changed arm and pins one version's value (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_other_branch (2)

Reason:
RIPR-SPEC-0443: add the human-full projection the honesty corpus reads for the one-line arm crate-qualified pin cases (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_other_branch --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_other_branch (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_other_branch --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_other_branch (4)

Reason:
RIPR-SPEC-0197: a path-qualified call at an input where both versions return the same value reads infection weak, as the imported call does; the class is unchanged (#20204)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
