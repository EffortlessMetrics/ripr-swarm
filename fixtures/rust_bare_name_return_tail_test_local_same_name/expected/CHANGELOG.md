# Golden Output Changes

## Pending — rust_bare_name_return_tail_test_local_same_name (1)

Reason:
RIPR-SPEC-0443: a bare parameter or local returned as the changed tail reaches the return sink (#13037)

Command:
`cargo xtask goldens bless rust_bare_name_return_tail_test_local_same_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_bare_name_return_tail_test_local_same_name (2)

Reason:
RIPR-SPEC-0443: refresh human output for main's Terms and summary wording

Command:
`cargo xtask goldens bless rust_bare_name_return_tail_test_local_same_name --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_bare_name_return_tail_test_local_same_name (3)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_bare_name_return_tail_test_local_same_name --reason "..."`

Updated:
- `expected/human.txt`
