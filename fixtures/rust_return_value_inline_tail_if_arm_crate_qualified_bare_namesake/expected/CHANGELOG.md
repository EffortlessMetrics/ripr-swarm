# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake (1)

Reason:
RIPR-SPEC-0443: a bare namesake call or a rebound binding beside an own-crate qualified call stays below exposed on the one-line tail if arm (#16968)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake (2)

Reason:
RIPR-SPEC-0443: add the human-full projection the honesty corpus reads for the #16968 bare-namesake and rebound-binding cases

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake (4)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake --reason "..."`

Updated:
- `expected/human.txt`
