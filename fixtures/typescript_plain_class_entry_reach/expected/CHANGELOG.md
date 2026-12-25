# Golden Output Changes

## Pending — typescript_plain_class_entry_reach (1)

Reason:
RIPR-SPEC-0243: #15928 methods of a module-private class that an exported entry constructs and calls, and a function only such a method calls, are reached through the entry as static_unknown; a method off the call path and a class whose name the entry rebinds stay no_static_path

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (3)

Reason:
RIPR-SPEC-0099: the no-config limitation now advises compilerOptions.paths with or without baseUrl (#12760)

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (4)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (5)

Reason:
RIPR-SPEC-0114 RIPR-SPEC-0246 (#17084): name the traced test edge instead of no related test; static_unknown cannot show an assertion is unneeded

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_plain_class_entry_reach (6)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (7)

Reason:
RIPR-SPEC-0099/#16971: unresolved name-matched alias gap reads static_unknown for off-path describe owner

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (8)

Reason:
RIPR-SPEC-0099/#16971: exclude test-framework imports from alias-gap name match

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (9)

Reason:
RIPR-SPEC-0088: runner-neutral no-related-test reason; projects on mocha/node:test are not told Jest/Vitest (#18348)

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_plain_class_entry_reach (10)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
