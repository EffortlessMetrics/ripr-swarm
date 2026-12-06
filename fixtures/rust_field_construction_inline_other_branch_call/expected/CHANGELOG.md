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
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/human.txt`
