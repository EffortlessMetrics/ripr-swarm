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
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_qualified_foreign_annotation_receiver --reason "..."`

Updated:
- `expected/human.txt`
