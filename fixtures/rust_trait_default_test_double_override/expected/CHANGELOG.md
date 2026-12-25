# Golden Output Changes

## Pending — rust_trait_default_test_double_override (1)

Reason:
RIPR-SPEC-0001: #17958 a test double that overrides a trait default gives the changed default no owner credit

Command:
`cargo xtask goldens bless rust_trait_default_test_double_override --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_default_test_double_override (2)

Reason:
RIPR-SPEC-0122: the Summary's unconfirmed-link qualifier says no test is known to notice or reach the change (#18346)

Command:
`cargo xtask goldens bless rust_trait_default_test_double_override --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_trait_default_test_double_override (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless rust_trait_default_test_double_override --reason "..."`

Updated:
- `expected/human.txt`
