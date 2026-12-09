# Golden Output Changes

## Pending — rust_tuple_guard_unrelated_neighbour (1)

Reason:
RIPR-SPEC-0443: an unrelated same-file test that never names f cannot run the edited then arm (#18328)

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
