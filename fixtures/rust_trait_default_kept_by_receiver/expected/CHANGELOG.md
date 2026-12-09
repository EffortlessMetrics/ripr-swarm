# Golden Output Changes

## Pending — rust_trait_default_kept_by_receiver (1)

Reason:
RIPR-SPEC-0001: #17958 a receiver whose type keeps the trait default keeps credit

Command:
`cargo xtask goldens bless rust_trait_default_kept_by_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
