# Golden Output Changes

## Pending — guard_operand_dropped_agreement (1)

Reason:
RIPR-SPEC-0197: guard-operand agreement fixture for the evidence-promotion honesty corpus (#8361)

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — guard_operand_dropped_agreement (2)

Reason:
RIPR-SPEC-0197: adopt the #14780 unknown-class next-step hedge wording; classification, evidence and oracle fields unchanged

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — guard_operand_dropped_agreement (3)

Reason:
RIPR-SPEC-0053: restack #14194 on main d51a0a21e7 after #14944 changed the top-gap Safe next action line

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (4)

Reason:
RIPR-SPEC-0197: #15272 the fixture already reads weakly_exposed; the infection stage now says why (every asserted input folds to the same value on both versions) instead of yes

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — guard_operand_dropped_agreement (5)

Reason:
RIPR-SPEC-0259: a -> bool owner whose reaching related tests already assert its exact result with assert!(owner(..)) / assert!(!owner(..)) gets a next step naming the missing deciding input instead of the broad-assertion template (#15149); classification, stages and evidence unchanged

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (6)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (7)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (8)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — guard_operand_dropped_agreement (9)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (10)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — guard_operand_dropped_agreement (11)

Reason:
RIPR-SPEC-0233 (#17022): the only grid input where the versions differ is n = 0, where the new owner's n - 1 underflows u32 inside a comparison operand; the fold now leaves it unevaluated, so no separating input is confirmed and the RIPR-SPEC-0197 agreement downgrade of infection does not fire. Still weakly_exposed; no exposed promotion.

Command:
`cargo xtask goldens bless guard_operand_dropped_agreement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
