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
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_unrun_receiver --reason "..."`

Updated:
- `expected/human.txt`
