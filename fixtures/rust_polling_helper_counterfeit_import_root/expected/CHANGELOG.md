# Golden Output Changes

## Pending — rust_polling_helper_counterfeit_import_root (1)

Reason:
RIPR-SPEC-0197: genuine core primitives do not verify a counterfeit std trait import; independent native control exits before completion, and honesty corpus requires static_unknown.

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

Retained full rendering:
- `expected/human-full.txt` from the same successful fixture producer invocation above.
- The producer's `check.json` bytes match the blessed file exactly; one return-value subject and its independent literal classification were checked before copying the retained rendering.

## Pending — rust_polling_helper_counterfeit_import_root (2)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (3)

Reason:
RIPR-SPEC-0122: check now prints one hand-written-test step when a gap has neither a repair start nor a stub, and only stub commands that produce a stub (#10710)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (4)

Reason:
RIPR-SPEC-0122: check prints an async-aware hand-written test step, withholds it when the repair view already counts the seam as noticed, and prints only stub commands that succeed (#10710)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (5)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (6)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (7)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (8)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (9)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (10)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (11)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_polling_helper_counterfeit_import_root (12)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_polling_helper_counterfeit_import_root (13)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_polling_helper_counterfeit_import_root (14)

Reason:
RIPR-SPEC-0122: a gap the admission policy withheld (gap_evidence_unresolved) prints no test stub or hand-written test route; its limitation guidance is the only next action (#17360)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_polling_helper_counterfeit_import_root (15)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_polling_helper_counterfeit_import_root --reason "..."`

Updated:
- `expected/human.txt`
