# Golden Output Changes

## Pending — rust_qualified_foreign_annotation_receiver (1)

Reason:
RIPR-SPEC-0197: a multi-segment annotation stops naming the workspace type only when its qualifier is shown foreign; std::path::Path leaves the receiver untyped (#19560)

Command:
`cargo xtask goldens bless rust_qualified_foreign_annotation_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_annotation_receiver (2)

Reason:
RIPR-SPEC-0088: a reach-family static limitation's Next replaces the generic transitive_reach_unresolved Next (#18905)

Command:
`cargo xtask goldens bless rust_qualified_foreign_annotation_receiver --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_annotation_receiver (3)

Reason:
RIPR-SPEC-0114: name the test file and the function behind an unfollowed path (#21363)

Command:
`cargo xtask goldens bless rust_qualified_foreign_annotation_receiver --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
