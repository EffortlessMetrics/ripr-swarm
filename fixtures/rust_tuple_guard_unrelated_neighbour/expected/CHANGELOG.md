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
RIPR-SPEC-0108: history-sync join of public ripr 58944b24 with swarm main f50e3192 keeps the public oracle-identity reading (#17712)

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_tuple_guard_unrelated_neighbour (4)

Reason:
RIPR-SPEC-0001: an assertion that holds the changed function's own value supplies the oracle identity again, as before the public history sync (#17712)

Command:
`cargo xtask goldens bless rust_tuple_guard_unrelated_neighbour --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
