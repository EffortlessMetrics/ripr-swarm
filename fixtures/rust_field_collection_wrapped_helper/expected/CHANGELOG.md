# Golden Output Changes

## Pending — rust_field_collection_wrapped_helper (1)

Reason:
RIPR-SPEC-0228: a helper wrapped in a struct literal or turbofish Ok stays weakly exposed (#19097)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_collection_wrapped_helper (2)

Reason:
RIPR-SPEC-0228: record human-full output for the honesty case (#19097)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (3)

Reason:
RIPR-SPEC-0228: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/human.txt`
