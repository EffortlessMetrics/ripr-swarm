# Golden Output Changes

## Pending — python_raise_continuation_fstring_no_credit (1)

Reason:
RIPR-SPEC-0108: an f-string message on a multi-line raise's continuation line stays weakly_exposed under success-only exact tests (#15246)

Command:
`cargo xtask goldens bless python_raise_continuation_fstring_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raise_continuation_fstring_no_credit (2)

Reason:
RIPR-SPEC-0108: refresh human snapshots for the #16429 legend wording

Command:
`cargo xtask goldens bless python_raise_continuation_fstring_no_credit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raise_continuation_fstring_no_credit (3)

Reason:
RIPR-SPEC-0028:superseded-alignment-reason-field

Command:
`cargo xtask goldens bless python_raise_continuation_fstring_no_credit --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_raise_continuation_fstring_no_credit (4)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_raise_continuation_fstring_no_credit --reason "..."`

Updated:
- `expected/human.txt`
