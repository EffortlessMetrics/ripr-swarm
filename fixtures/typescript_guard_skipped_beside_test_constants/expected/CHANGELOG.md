# Golden Output Changes

## Pending — typescript_guard_skipped_beside_test_constants (1)

Reason:
RIPR-SPEC-0243: a literal test-file constant no longer blocks the skipped-arm withhold (#15261)

Command:
`cargo xtask goldens bless typescript_guard_skipped_beside_test_constants --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_guard_skipped_beside_test_constants (2)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_guard_skipped_beside_test_constants --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_guard_skipped_beside_test_constants (3)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless typescript_guard_skipped_beside_test_constants --reason "..."`

Updated:
- `expected/human.txt`
