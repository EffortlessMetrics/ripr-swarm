# Golden Output Changes

## Pending — rust_field_construction_closure_operand_custom_default (1)

Reason:
RIPR-SPEC-0225: record the independently verified receiver identity on both findings for issue #16551.

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_construction_closure_operand_custom_default (2)

Reason:
RIPR-SPEC-0225: retain the full human verdict for both receiver-provenance corpus rows.

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_construction_closure_operand_custom_default (3)

Reason:
RIPR-SPEC-0225: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/human.txt`
