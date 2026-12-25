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
RIPR-SPEC-0228: a format!/as_slice wrapper alike on both operands cannot hide an owner helper (#19582)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (4)

Reason:
RIPR-SPEC-0228: a wrapped expected value bound to a local is read in place (#19658)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (5)

Reason:
RIPR-SPEC-0228: withhold helper-fed .len() expected sides in block/if/match (#19093)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (6)

Reason:
RIPR-SPEC-0228: a wrapped or block-wrapped helper compare stays withheld before a later weak assertion (#19658)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (7)

Reason:
RIPR-SPEC-0228: a wrapped helper comparison inside a same-file test helper is withheld (#19658)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (8)

Reason:
RIPR-SPEC-0228: a helper result passed as a helper's expected argument stays withheld (#20007)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_field_collection_wrapped_helper (9)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless rust_field_collection_wrapped_helper --reason "..."`

Updated:
- `expected/human.txt`
