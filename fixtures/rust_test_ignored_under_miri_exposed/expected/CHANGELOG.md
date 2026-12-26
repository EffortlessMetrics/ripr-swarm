# Golden Output Changes

## Pending — rust_test_ignored_under_miri_exposed (1)

Reason:
RIPR-SPEC-0240: a cargo test build never sets miri (#17332)

Command:
`cargo xtask goldens bless rust_test_ignored_under_miri_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
