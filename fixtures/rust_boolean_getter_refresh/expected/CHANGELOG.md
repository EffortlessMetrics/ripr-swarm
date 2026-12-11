# Golden Output Changes

## Pending — rust_boolean_getter_refresh (1)

Reason:
RIPR-SPEC-0094: a direct getter observes the false-to-true flag transition at five units (#18531)

Command:
`cargo xtask goldens bless rust_boolean_getter_refresh --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_boolean_getter_refresh (2)

Reason:
RIPR-SPEC-0094: retain the direct getter observer in the full human view (#18531)

Command:
`cargo xtask goldens bless rust_boolean_getter_refresh --reason "..."`

Updated:
- `expected/human-full.txt`
