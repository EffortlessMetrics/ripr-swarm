# Golden Output Changes

## Pending — rust_moved_threshold_equal_branches (1)

Reason:
RIPR-SPEC-0197: a separating input where both branches return the same value is not a boundary test (#20308)

Command:
`cargo xtask goldens bless rust_moved_threshold_equal_branches --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
