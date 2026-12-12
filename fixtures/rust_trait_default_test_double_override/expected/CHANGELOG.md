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
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_trait_default_test_double_override --reason "..."`

Updated:
- `expected/human.txt`
