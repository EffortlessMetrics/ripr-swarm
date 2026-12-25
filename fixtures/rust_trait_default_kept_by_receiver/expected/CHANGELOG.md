# Golden Output Changes

## Pending — rust_trait_default_kept_by_receiver (1)

Reason:
RIPR-SPEC-0001: #17958 a receiver whose type keeps the trait default keeps credit

Command:
`cargo xtask goldens bless rust_trait_default_kept_by_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_default_kept_by_receiver (2)

Reason:
RIPR-SPEC-0108: history-sync join of public ripr 58944b24 with swarm main f50e3192 keeps the public oracle-identity reading (#17712)

Command:
`cargo xtask goldens bless rust_trait_default_kept_by_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_default_kept_by_receiver (3)

Reason:
RIPR-SPEC-0001: an assertion that holds the changed function's own value supplies the oracle identity again, as before the public history sync (#17712)

Command:
`cargo xtask goldens bless rust_trait_default_kept_by_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
