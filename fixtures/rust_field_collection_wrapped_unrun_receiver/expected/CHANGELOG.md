# Golden Output Changes

## Pending — rust_field_collection_wrapped_unrun_receiver (1)

Reason:
RIPR-SPEC-0228: a wrapped field comparison on a receiver the owner never ran on stays below exposed (#20020)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_unrun_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_collection_wrapped_unrun_receiver (2)

Reason:
RIPR-SPEC-0228: record human-full output for the unrun receiver honesty case (#20020)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_unrun_receiver --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_unrun_receiver (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_unrun_receiver --reason "..."`

Updated:
- `expected/human.txt`
