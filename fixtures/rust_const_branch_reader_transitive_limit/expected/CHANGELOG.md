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
RIPR-SPEC-0088: a reach-family static limitation's Next replaces the generic transitive_reach_unresolved Next (#18905)

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_const_branch_reader_transitive_limit (4)

Reason:
RIPR-SPEC-0122: the no-path Note says tests through the public API cannot close ripr's tracing limitation, as the finding's next step does (#17336); human text only

Command:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
