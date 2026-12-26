# Golden Output Changes

## Pending — unindexed_call_proximity_oracle_control (1)

Reason:
RIPR-SPEC-0240: an unindexed derived or std call does not keep a non-reaching same-file test's exact assertion credited (#17469)

Command:
`cargo xtask goldens bless unindexed_call_proximity_oracle_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — unindexed_call_proximity_oracle_control (2)

Reason:
RIPR-SPEC-0240: history-sync join of main 22dd87bf; the joined reading is recorded, intended reading tracked in #17712

Command:
`cargo xtask goldens bless unindexed_call_proximity_oracle_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
