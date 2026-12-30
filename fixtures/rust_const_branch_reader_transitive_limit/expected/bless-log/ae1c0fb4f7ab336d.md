# Golden output change: rust_const_branch_reader_transitive_limit

Reason:
RIPR-SPEC-0114: a static_unknown line behind a caller names the test to read and claims a match by name only (#21363)

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
