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
RIPR-SPEC-0411: history-sync join (#16016); the import's #12010 sink-identity refusal reads a closure-projected field assertion as identity_unresolved, an under-credit against main's #16551 expectation tracked for repair after the join

Command:
`cargo xtask goldens bless rust_field_construction_closure_operand_custom_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
