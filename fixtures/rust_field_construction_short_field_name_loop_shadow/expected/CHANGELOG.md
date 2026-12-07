# Golden Output Changes

## Pending — rust_field_construction_short_field_name_loop_shadow (1)

Reason:
RIPR-SPEC-0001: new #15274 short-field control fixture

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (2)

Reason:
RIPR-SPEC-0001: re-bless #15274 control after merging main's human wording

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (3)

Reason:
RIPR-SPEC-0225: #16551 the shadowed or reassigned receiver now also names the missing field check

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (4)

Reason:
RIPR-SPEC-0001: The independent loop record's y assertion cannot observe the owner's result. Keep weak classifications and show only the genuine p.x assertion on the owner (#16551).

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_short_field_name_loop_shadow (5)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_field_construction_short_field_name_loop_shadow --reason "..."`

Updated:
- `expected/human.txt`
