# Golden Output Changes

## Pending — typescript_vitest_renamed_import_off_boundary (1)

Reason:
RIPR-SPEC-0224: a renamed owner import witnesses the boundary like the owner name (#16452)

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (2)

Reason:
RIPR-SPEC-0224: re-bless on current main's glossary wording (#16452)

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (3)

Reason:
RIPR-SPEC-0224: refresh Terms wording after #16460

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (4)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (5)

Reason:
RIPR-SPEC-0088 (#16710). The imported applyDiscount returns 180 at 200 on both revisions. At the changed boundary of 100 its result changes from 100 to 90. Keep the observed call at 200 and project the suggested call at 100 in JSON and both human variants.

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (6)

Reason:
RIPR-SPEC-0224: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_vitest_renamed_import_off_boundary (7)

Reason:
RIPR-SPEC-0224: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless typescript_vitest_renamed_import_off_boundary --reason "..."`

Updated:
- `expected/human.txt`
