# Golden Output Changes

## Pending — rust_qualified_foreign_annotation_receiver (1)

Reason:
RIPR-SPEC-0197: a multi-segment annotation names the workspace type only through a local qualifier; std::path::Path leaves the receiver untyped (#19560)

Command:
`cargo xtask goldens bless rust_qualified_foreign_annotation_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
