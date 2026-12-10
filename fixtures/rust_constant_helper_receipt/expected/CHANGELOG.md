# Golden Output Changes

## Pending — rust_constant_helper_receipt (1)

Reason:
RIPR-SPEC-0094: a test-local helper returning literal fields cannot carry the inventory write (#18454)

Command:
`cargo xtask goldens bless rust_constant_helper_receipt --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
