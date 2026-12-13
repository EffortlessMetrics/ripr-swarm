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
RIPR-SPEC-0225: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_closure_operand_custom_default (4)

Reason:
RIPR-SPEC-0411: history-sync join (#16016); the import's #12010 sink-identity refusal reads a closure-projected field assertion as identity_unresolved, an under-credit against main's #16551 expectation tracked for repair after the join

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_construction_closure_operand_custom_default (5)

Reason:
RIPR-SPEC-0001: history-sync join of public ripr 17006048 with swarm main cbf02183 (#17103)

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_field_construction_closure_operand_custom_default (6)

Reason:
RIPR-SPEC-0225: the composed record-field credit route resolves the closure-projected field read through the test-local alias default; both rows read exposed as on main (#17109, #17352)

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
