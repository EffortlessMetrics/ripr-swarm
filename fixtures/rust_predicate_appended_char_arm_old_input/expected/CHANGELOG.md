# Golden Output Changes

## Pending — rust_predicate_appended_char_arm_old_input (1)

Reason:
RIPR-SPEC-0001: a char-literal appended-arm tail reaches the return sink like its integer twin (#15029)

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_predicate_appended_char_arm_old_input (2)

Reason:
RIPR-SPEC-0259: a -> bool owner whose reaching related tests already assert its exact result with assert!(owner(..)) / assert!(!owner(..)) gets a next step naming the missing deciding input instead of the broad-assertion template (#15149); classification, stages and evidence unchanged

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_predicate_appended_char_arm_old_input (3)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_predicate_appended_char_arm_old_input (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_predicate_appended_char_arm_old_input (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_predicate_appended_char_arm_old_input (6)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_predicate_appended_char_arm_old_input (7)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_predicate_appended_char_arm_old_input (8)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_predicate_appended_char_arm_old_input (9)

Reason:
RIPR-SPEC-0197: a char parameter is read as its code point, so the reading sees that ',' and '.' give the same answer on both versions (#21280)

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_predicate_appended_char_arm_old_input (10)

Reason:
RIPR-SPEC-0001: the char literal ',' passed by comma_separates is now read as one argument, so it appears in the observed c values; classes, stages and the missing ';' input are unchanged (#7990). merged with the reading of #21280

Command:
`cargo xtask goldens bless rust_predicate_appended_char_arm_old_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
