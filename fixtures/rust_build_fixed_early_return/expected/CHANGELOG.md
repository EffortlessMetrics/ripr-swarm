# Golden Output Changes

## Pending — rust_build_fixed_early_return (1)

Reason:
RIPR-SPEC-0164: #21481 an early return behind a condition the build fixes takes a call away from a later relational comparison

Command:
`cargo xtask goldens bless rust_build_fixed_early_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
