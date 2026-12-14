# Golden Output Changes

## Pending — rust_relational_boundary_guard_passed (1)

Reason:
RIPR-SPEC-0164: #17955 a call that passes the earlier guard keeps its boundary row

Command:
`cargo xtask goldens bless rust_relational_boundary_guard_passed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_relational_boundary_guard_passed (2)

Reason:
RIPR-SPEC-0164: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_relational_boundary_guard_passed --reason "..."`

Updated:
- `expected/human.txt`
