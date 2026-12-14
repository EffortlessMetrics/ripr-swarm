# Golden Output Changes

## Pending — rust_tuple_guard_unrelated_neighbour (1)

Reason:
RIPR-SPEC-0443: an unrelated same-file test that never names f cannot run the edited then arm (#18328)

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_tuple_guard_unrelated_neighbour (2)

Reason:
RIPR-SPEC-0443: #18328 skip-reading summaries now say every related test that can run the owner, since tests linked only by file or name are dropped

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_tuple_guard_unrelated_neighbour (3)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/human.txt`
