# Golden Output Changes

## Pending — python_match_or_mixed_sequence (1)

Reason:
RIPR-SPEC-0260: a test exercising the retained sequence misses the removed literal (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_match_or_mixed_sequence (2)

Reason:
RIPR-SPEC-0260: pin the full human verdict for the mixed sequence case (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_match_or_mixed_sequence (3)

Reason:
RIPR-SPEC-0260: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human.txt`
