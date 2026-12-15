# Golden Output Changes

## Pending — rust_field_collection_inline_helper (1)

Reason:
RIPR-SPEC-0228: withhold credit when the inline comparison helper also runs the changed owner

Command:
`cargo xtask goldens bless rust_field_collection_inline_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_inline_helper (2)

Reason:
RIPR-SPEC-0228: correct diff.patch hunk start to the add() line (input identity only)

Command:
`cargo xtask goldens bless rust_field_collection_inline_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_inline_helper (3)

Reason:
RIPR-SPEC-0228: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_field_collection_inline_helper --reason "..."`

Updated:
- `expected/human.txt`
