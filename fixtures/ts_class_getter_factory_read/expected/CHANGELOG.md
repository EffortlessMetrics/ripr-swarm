# Golden Output Changes

## Pending — cross-surface annotation conformance (#12925)

Add the existing finding projection as `sarif.json` and `github.txt` under
RIPR-SPEC-0008 cross-surface conformance. Class, canonical identity,
configured severity and refusal guidance come from the existing producer;
the check/human goldens and analyzer behavior are unchanged.

## Pending — ts_class_getter_factory_read (1)

Reason:
RIPR-SPEC-0243 decision 23 (#10402): a getter read on a receiver built by an exported factory of the owner class is related, weakly exposed at most

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_class_getter_factory_read (2)

Reason:
RIPR-SPEC-0243 decision 23 (#10402): add the human-full projection the honesty corpus case reads

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (3)

Reason:
RIPR-SPEC-0243: regenerate after merging main so findings carry a confidence basis

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (4)

Reason:
RIPR-SPEC-0122: #11229 name the preview adapter when a script assertion's observation is unconfirmed

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (5)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording names the changed behavior, not a branch

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (6)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording says the adapter cannot confirm observation, not reach

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (7)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording states the adapter could not confirm observation without a causal claim

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (8)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (9)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (10)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (11)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (12)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (13)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (14)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_class_getter_factory_read (15)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (16)

Reason:
RIPR-SPEC-0008: preview-language GitHub file= and SARIF uris anchored at the checkout top level (#15367)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/sarif.json`
- `expected/github.txt`

## Pending — ts_class_getter_factory_read (17)

Reason:
RIPR-SPEC-0008: SARIF alert messages are one plain line (#15374)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — ts_class_getter_factory_read (18)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_class_getter_factory_read (19)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — ts_class_getter_factory_read (20)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_class_getter_factory_read (21)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_class_getter_factory_read (22)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_class_getter_factory_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
- `expected/sarif.json`
- `expected/github.txt`
