# Golden Output Changes

## Pending — typescript_built_class_entry_reach (1)

Reason:
RIPR-SPEC-0243: #15928 a class built in an immediately invoked function and a function passed by reference to a synchronous array callback are reached through the exported entry as static_unknown; a deferred reference stays no_static_path

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_built_class_entry_reach (2)

Reason:
RIPR-SPEC-0243: #15928 the deferred control passes arguments to the timer so the fixture module runs as written; readings unchanged

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_built_class_entry_reach (3)

Reason:
RIPR-SPEC-0243: with main's closure edges (#13592) the setTimeout control compareLengths reads static_unknown as value-passing reach, never a call edge or repair; the class and compareStrings readings are unchanged

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_built_class_entry_reach (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_built_class_entry_reach (5)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_built_class_entry_reach (6)

Reason:
RIPR-SPEC-0114 RIPR-SPEC-0246 (#17084): name the traced test edge instead of no related test; static_unknown cannot show an assertion is unneeded

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_built_class_entry_reach (7)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless typescript_built_class_entry_reach --reason "..."`

Updated:
- `expected/human.txt`
