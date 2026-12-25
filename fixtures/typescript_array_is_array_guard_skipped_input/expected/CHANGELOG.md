# Golden Output Changes

## Pending — typescript_array_is_array_guard_skipped_input (1)

Reason:
RIPR-SPEC-0243: a literal input that fails the Array.isArray / typeof guard never enters the changed arm (#15261)

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_array_is_array_guard_skipped_input (2)

Reason:
RIPR-SPEC-0243: re-bless on current main; observation reads weak for the skipped-arm row (#15261)

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_array_is_array_guard_skipped_input (3)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_array_is_array_guard_skipped_input (4)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_array_is_array_guard_skipped_input (5)

Reason:
RIPR-SPEC-0085: #17346 Jest verify command runs with --coverage=false so a global coverage threshold cannot fail a single-file run

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_array_is_array_guard_skipped_input (6)

Reason:
RIPR-SPEC-0027: a TypeScript branch skipped by every related test input names the missing input in the safe next action and suggested assertion shape (#10705)

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_array_is_array_guard_skipped_input (7)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_array_is_array_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
