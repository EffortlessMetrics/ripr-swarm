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

## Pending — rust_const_branch_reader_transitive_limit (2)

Reason:
RIPR-SPEC-0118: main's #17789 qualifies the unresolved-edge next step to tests through the public API; re-bless after main merge

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_const_branch_reader_transitive_limit (3)

Reason:
RIPR-SPEC-0159: the spelled associated-function entry Req::parse(..) now relates the test to owner count through the helper chain (#5334; reach only, class stays static_unknown)

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
