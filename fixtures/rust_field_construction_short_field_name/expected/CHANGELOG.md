# Golden Output Changes

## Pending — rust_field_construction_short_field_name (1)

Reason:
RIPR-SPEC-0001: a short changed field read on the owner's result confirms the field (#15274)

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name (2)

Reason:
RIPR-SPEC-0001: re-bless #15274 fixture after merging main's summary wording; method_call reading scoped to the short-field path

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name (3)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name --reason "..."`

Updated:
- `expected/human.txt`
