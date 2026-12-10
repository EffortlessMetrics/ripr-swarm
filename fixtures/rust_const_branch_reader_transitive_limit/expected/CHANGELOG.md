# Golden Output Changes

## Pending — rust_const_branch_reader_transitive_limit (1)

Reason:
RIPR-SPEC-0114: new fixture for a static_unknown const change that names its transitive test path (#19011)

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
