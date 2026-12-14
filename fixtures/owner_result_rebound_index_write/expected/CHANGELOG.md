# Golden Output Changes

## Pending — owner_result_rebound_index_write (1)

Reason:
RIPR-SPEC-0108: #17998 an owner-result binding rewritten before the assertion is not credited

Command:
`cargo xtask goldens bless owner_result_rebound_index_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_result_rebound_index_write (2)

Reason:
RIPR-SPEC-0108: #17998 owner-result binding rewritten before the assertion

Command:
`cargo xtask goldens bless owner_result_rebound_index_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_result_rebound_index_write (3)

Reason:
RIPR-SPEC-0108: #17998 index-write fixture now binds the owner result directly (Vec owner, compound index write)

Command:
`cargo xtask goldens bless owner_result_rebound_index_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_result_rebound_index_write (4)

Reason:
RIPR-SPEC-0108: #17998 fixture owner returns an indexable array with no macro so the index-write rule alone decides the read

Command:
`cargo xtask goldens bless owner_result_rebound_index_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_result_rebound_index_write (5)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless owner_result_rebound_index_write --reason "..."`

Updated:
- `expected/human.txt`
