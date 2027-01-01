# Golden output change: python_uncollected_file_beside_collected_test

Reason:
RIPR-SPEC-0238: the caller-reach advice on main no longer names an observer

Command:
`cargo xtask goldens bless python_uncollected_file_beside_collected_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
