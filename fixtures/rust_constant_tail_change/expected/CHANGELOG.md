# Golden Output Changes

## Pending — rust_constant_tail_change (1)

Reason:
RIPR-SPEC-0197 (#14852): returned constant replaced by a different constant; positive controls and counterexamples

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (2)

Reason:
RIPR-SPEC-0197: adopt the #14780 unknown-class next-step hedge wording; classification, evidence and oracle fields unchanged

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_constant_tail_change (3)

Reason:
RIPR-SPEC-0197: the -delta counterexample pinned at zero now reads infection_unknown through the merged #14815 unary-tail path

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (4)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (5)

Reason:
RIPR-SPEC-0197: off() rewrites false as !true, the same value, so the line seeds no probe (#14938)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (6)

Reason:
RIPR-SPEC-0001: #7807 a removed line read as static_unknown only for lack of context is not reported again when its block replacement's modeled probe carries the whole removed text as before

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (7)

Reason:
RIPR-SPEC-0197 (#14936): the deleted same-value guard of pick reads weakly_exposed; gate's guard discriminate stage reads weak

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (8)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (9)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (10)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (11)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_constant_tail_change (12)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (13)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_constant_tail_change (14)

Reason:
RIPR-SPEC-0197: #17956 neg(d) with let d = 0 folds equal on both versions, so the finding moves from infection_unknown to weakly_exposed

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (15)

Reason:
RIPR-SPEC-0197: a constant new body earns credit only through the pin (#21004)
RIPR-SPEC-0197: a changed tail constant names the value both versions return (#21011)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (16)

Reason:
RIPR-SPEC-0197: a constant or whole true or false body earns credit only through the pin (#21004, #21084)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_constant_tail_change (17)

Reason:
RIPR-SPEC-0197: a guard in front of a constant body cannot tell whether the change is seen (#21084, #20803)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
