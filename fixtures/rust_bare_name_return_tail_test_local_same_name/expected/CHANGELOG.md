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
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_bare_name_return_tail_test_local_same_name --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_bare_name_return_tail_test_local_same_name (4)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_bare_name_return_tail_test_local_same_name --reason "..."`

Updated:
- `expected/human.txt`
