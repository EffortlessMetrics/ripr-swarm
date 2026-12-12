# Golden Output Changes

## Pending — rust_field_construction_inline_other_branch_call (1)

Reason:
RIPR-SPEC-0443: the literal call skips the edited initializer on the shared source line

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_construction_inline_other_branch_call (2)

Reason:
RIPR-SPEC-0443: retain both field and return explanations for the corpus

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_construction_inline_other_branch_call (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_inline_other_branch_call (4)

Reason:
RIPR-SPEC-0443: #18328 skip-reading summaries now say every related test that can run the owner, since tests linked only by file or name are dropped

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
