# Golden Output Changes

## Pending — rust_field_collection_method_arg_helper (1)

Reason:
RIPR-SPEC-0228: a helper call inline in a twin method argument runs the owner, so the comparison stays weakly_exposed (#19377)

Command:
`cargo xtask goldens bless rust_field_collection_method_arg_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_collection_method_arg_helper (2)

Reason:
RIPR-SPEC-0228: a helper call inline in a twin method argument runs the owner, so the comparison stays weakly_exposed (#19377)

Command:
`cargo xtask goldens bless rust_field_collection_method_arg_helper --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_field_collection_method_arg_helper (3)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless rust_field_collection_method_arg_helper --reason "..."`

Updated:
- `expected/human.txt`
