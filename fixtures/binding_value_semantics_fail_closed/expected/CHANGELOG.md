# Golden Output Changes

## Pending — binding_value_semantics_fail_closed (1)

Reason:
Native Rust and public API red/green controls reject signed host-index folding and skipped eager defaults; preserve unknown predicate boundaries under RIPR-SPEC-0158.

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (2)

Reason:
RIPR-SPEC-0158: retain full human output alongside JSON so the independent honesty corpus checks both projections of the two unknown predicate boundaries.

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (3)

Reason:
RIPR-SPEC-0158 and RIPR-SPEC-0319: compose with merged #9449 guidance by retaining the two current-main stop-reason Next lines; JSON, classifications, stages and default human output remain unchanged.

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (4)

Reason:
RIPR-SPEC-0158 and RIPR-SPEC-0319: retain the complete missing-discriminator prose under accepted #10258 compact-human wrapping. Exact observed merge8272 reproduces only this owned human.txt drift; JSON and human-full are byte-identical. Preserve the unknown predicates and existing returned-comparison residual.

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (5)

Reason:
RIPR-SPEC-0158: add the native-confirmed shadowed usize=u8 direct-expression counterexample. Independent assertions require exactly three unknown predicates with no equality or missing input; preserve the separate inherited returned-comparison fallback, not a correctness claim for it.

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (6)

Reason:
RIPR-SPEC-0158: retain accepted main terminology legend (#10426) and repair recovery guidance (#10382) in this owned compact-human fixture; JSON, human-full and predicate unknown states remain unchanged

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (7)

Reason:
RIPR-SPEC-0158: compose with current main plain-language summary and related-test guidance (#11104); classifications, stages and unknown predicates unchanged, only summary/recommended_next_step wording from main

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (8)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (9)

Reason:
RIPR-SPEC-0197: #10046 returned comparisons share the predicate lens's unresolved-input reading, so a returned comparison whose boundary input is a computed call result or an unresolved owner call is infection_unknown instead of the inherited exposed fallback; no gap or equality is invented

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (10)

Reason:
RIPR-SPEC-0122 / #10692: plain wording for the stage legend, evidence row and repair-start refusal on the integrated tree

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (11)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (12)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (13)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (14)

Reason:
RIPR-SPEC-0122: the check digest states each fact once (no Why hint the Analyzer limit line repeats; no stage detail that repeats the missing-evidence line)

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (15)

Reason:
RIPR-SPEC-0122: a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (16)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (17)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (18)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — binding_value_semantics_fail_closed (19)

Reason:
RIPR-SPEC-0158: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_semantics_fail_closed (20)

Reason:
RIPR-SPEC-0158: the unresolved-boundary step no longer promises that literal inputs settle it (#20570)

Command:
`cargo xtask goldens bless binding_value_semantics_fail_closed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
