# Golden Output Changes

## Pending — rust_return_value_field_read_on_other_value (1)

Reason:
RIPR-SPEC-0225: new #16551 shadowed or foreign field-read control

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_field_read_on_other_value (2)

Reason:
RIPR-SPEC-0225: add the full human golden for the #16551 control

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_field_read_on_other_value (3)

Reason:
RIPR-SPEC-0225: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_return_value_field_read_on_other_value --reason "..."`

Updated:
- `expected/human.txt`
