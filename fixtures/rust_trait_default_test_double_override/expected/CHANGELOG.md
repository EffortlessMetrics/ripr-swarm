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
RIPR-SPEC-0152: #17794 check JSON severity is the effective finding severity (unconfirmed reach or base-side warning reads note)

Command:
`cargo xtask goldens bless rust_trait_default_test_double_override --reason "..."`

Updated:
- `expected/check.json`
