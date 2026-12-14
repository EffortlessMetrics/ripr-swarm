# Golden Output Changes

## Pending — javascript_cjs_entry_orphaned_exports (1)

Reason:
RIPR-SPEC-0243: CommonJS entry aliasing forms forward the class (#18084)

Command:
`cargo xtask goldens bless javascript_cjs_entry_orphaned_exports --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_cjs_entry_orphaned_exports (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_cjs_entry_orphaned_exports --reason "..."`

Updated:
- `expected/human.txt`
