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
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless typescript_plain_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`
