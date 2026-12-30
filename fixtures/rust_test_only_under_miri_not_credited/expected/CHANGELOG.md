# Golden Output Changes

## Pending — rust_test_only_under_miri_not_credited (1)

Reason:
RIPR-SPEC-0240: a cargo test build never sets miri (#17332)

Command:
`cargo xtask goldens bless rust_test_only_under_miri_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
