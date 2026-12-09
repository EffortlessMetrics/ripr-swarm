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
