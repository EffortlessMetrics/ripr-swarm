# Golden Output Changes

## Pending — rust_qualified_foreign_receiver (1)

Reason:
RIPR-SPEC-0005 and RIPR-SPEC-0108: qualified foreign receiver initializers cannot prove local owner reach (#8782); base/candidate and native controls retained

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (2)

Reason:
RIPR-SPEC-0005: gap withholding on main reports the unresolved foreign-owner receivers as static_unknown (gap_evidence_unresolved) instead of weakly_exposed; still no promotion to exposed (#8782 item 1)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (3)

Reason:
RIPR-SPEC-0005: confidence on the static_unknown finding moved 0.66 to 0.56 with current main; class, stop reason and relation rows unchanged (#8782 item 1)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (4)

Reason:
RIPR-SPEC-0319: explain verdict recipe is conditional on an unresolved reach edge (#10220)
RIPR-SPEC-0319: main #9449 added Next guidance lines under static limitations without reblessing these fixtures (inherited red goldens); human.txt also carries this PR's RIPR-SPEC-0122 clipped-to-wrap line

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (5)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (6)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (7)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (8)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (9)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (10)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (11)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (12)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (13)

Reason:
RIPR-SPEC-0001: evidence-first human output now states a repeated related-test miss sentence once per test and the explain verdict block references the Evidence row instead of re-listing the assertion and reason; every fact remains exactly once (agent-efficiency study, Nov 2-4)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (14)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (15)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_qualified_foreign_receiver (16)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (17)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_qualified_foreign_receiver (18)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (19)

Reason:
RIPR-SPEC-0090: the all-no-path note no longer calls related tests typed no-call-path "statically linked" (#15051)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (20)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_qualified_foreign_receiver (21)

Reason:
RIPR-SPEC-0005: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_qualified_foreign_receiver (22)

Reason:
RIPR-SPEC-0108: #16609 discriminate summary says assertions exist but none is established as observing the change, instead of no assertion found

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — rust_qualified_foreign_receiver (23)

Reason:
RIPR-SPEC-0122: a gap the admission policy withheld (gap_evidence_unresolved) prints no test stub or hand-written test route; its limitation guidance is the only next action (#17360)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_qualified_foreign_receiver (24)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless rust_qualified_foreign_receiver --reason "..."`

Updated:
- `expected/human.txt`
