# Golden Output Changes

## Pending — cross-surface annotation conformance (#12925)

Add the existing finding projection as `sarif.json` and `github.txt` under
RIPR-SPEC-0008 cross-surface conformance. Class, canonical identity,
configured severity and refusal guidance come from the existing producer;
the check/human goldens and analyzer behavior are unchanged.

## Pending — asserting_same_file_test_positive_control (1)

Reason:
RIPR-SPEC-0108 new positive-control fixture asserting_same_file_test_positive_control (#10091)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (2)

Reason:
RIPR-SPEC-0108 add marker test beside asserting test in positive control (#10091)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (3)

Reason:
RIPR-SPEC-0108: fixture owner gains a caller (peek) so reach stays weak after #10160; marker class unchanged, line numbers shift

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (4)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (5)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (6)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (7)

Reason:
RIPR-SPEC-0122 plain wording: non-Rust terminal says spot list / missing check, Python preview next step says missing check (#11619)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (8)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (9)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (10)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (11)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (12)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (13)

Reason:
RIPR-SPEC-0122: the all-clear Start here says no test gap was found and that nothing is needed (#14080); human text only, check.json unchanged

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (14)

Reason:
RIPR-SPEC-0224: report no established path for an assertion-free file-proximity row (#14808).

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (15)

Reason:
RIPR-SPEC-0008: SARIF alert messages are one plain line (#15374)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — asserting_same_file_test_positive_control (16)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (17)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (18)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — asserting_same_file_test_positive_control (19)

Reason:
RIPR-SPEC-0108: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (20)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (21)

Reason:
RIPR-SPEC-0122: first-run Evidence terms legend prints above Start here (#17835)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — asserting_same_file_test_positive_control (22)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless asserting_same_file_test_positive_control --reason "..."`

Updated:
- `expected/github.txt`
