# Golden Output Changes

## Pending — rust_effect_receipt_before_handoff (1)

Reason:
RIPR-SPEC-0094: a shared helper cannot change a receipt computed before its call (#18405)

Command:
`cargo xtask goldens bless rust_effect_receipt_before_handoff --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receipt_before_handoff (2)

Reason:
RIPR-SPEC-0094: pin the full human rendering alongside the receipt classification (#18405)

Command:
`cargo xtask goldens bless rust_effect_receipt_before_handoff --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_effect_receipt_before_handoff (3)

Reason:
RIPR-SPEC-0094: normalize patch context for the shared hand-off fixture (#18405)

Command:
`cargo xtask goldens bless rust_effect_receipt_before_handoff --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_effect_receipt_before_handoff (4)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_effect_receipt_before_handoff --reason "..."`

Updated:
- `expected/human.txt`
