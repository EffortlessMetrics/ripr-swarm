# Golden Output Changes

## Pending — rust_field_construction_short_field_name_other_field (1)

Reason:
RIPR-SPEC-0001: a read of another field keeps a short changed field unconfirmed (#15274)

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_other_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_other_field (2)

Reason:
RIPR-SPEC-0001: re-bless #15274 fixture after merging main's summary wording; method_call reading scoped to the short-field path

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_other_field --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_other_field (3)

Reason:
RIPR-SPEC-0001: re-bless #15274 control after merging main's human wording

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_other_field --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_short_field_name_other_field (4)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_other_field --reason "..."`

Updated:
- `expected/human.txt`
