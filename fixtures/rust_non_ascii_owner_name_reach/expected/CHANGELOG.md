# Golden Output Changes

## Pending — rust_non_ascii_owner_name_reach (1)

Reason:
RIPR-SPEC-0115: new fixture, a non-ASCII owner name keeps its caller's reach (#18124)

Command:
`cargo xtask goldens bless rust_non_ascii_owner_name_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_non_ascii_owner_name_reach (2)

Reason:
RIPR-SPEC-0115: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_non_ascii_owner_name_reach --reason "..."`

Updated:
- `expected/human.txt`
