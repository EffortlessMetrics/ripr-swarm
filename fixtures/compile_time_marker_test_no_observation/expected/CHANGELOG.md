# Golden Output Changes

## Pending — cross-surface annotation conformance (#12925)

Add the existing finding projection as `sarif.json` and `github.txt` under
RIPR-SPEC-0008 cross-surface conformance. Class, canonical identity,
configured severity and refusal guidance come from the existing producer;
the check/human goldens and analyzer behavior are unchanged.

## Pending — compile_time_marker_test_no_observation (1)

Reason:
RIPR-SPEC-0108 new non-promotion fixture compile_time_marker_test_no_observation (#10091)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (2)

Reason:
RIPR-SPEC-0108 new non-promotion fixture compile_time_marker_test_no_observation (#10091)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (3)

Reason:
RIPR-SPEC-0108: fixture owner gains a caller (peek) so reach stays weak after #10160; marker class unchanged, line numbers shift

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (4)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (5)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (6)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (7)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (8)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (9)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (10)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (11)

Reason:
RIPR-SPEC-0122: describe unestablished test reach without claiming owner invocation (#7330)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (12)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (13)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (14)

Reason:
RIPR-SPEC-0224: report no established path for an assertion-free file-proximity row (#14808).

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (15)

Reason:
RIPR-SPEC-0122: the Summary names findings whose reach is a test link ripr could not confirm (#15295)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (16)

Reason:
RIPR-SPEC-0008: SARIF alert messages are one plain line (#15374)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — compile_time_marker_test_no_observation (17)

Reason:
RIPR-SPEC-0008: SARIF message keeps weak reach uncertain (#15374)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — compile_time_marker_test_no_observation (18)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (19)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — compile_time_marker_test_no_observation (20)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (21)

Reason:
RIPR-SPEC-0108: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (22)

Reason:
RIPR-SPEC-0008: GitHub annotation and SARIF level follow the human unconfirmed-reach note severity (#17756)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/sarif.json`
- `expected/github.txt`

## Pending — compile_time_marker_test_no_observation (23)

Reason:
RIPR-SPEC-0017: annotation titles name the class (#17913)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/github.txt`

## Pending — compile_time_marker_test_no_observation (24)

Reason:
RIPR-SPEC-0122: the Summary's unconfirmed-link qualifier says no test is known to notice or reach the change (#18346)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_time_marker_test_no_observation (25)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless compile_time_marker_test_no_observation --reason "..."`

Updated:
- `expected/human.txt`
- `expected/github.txt`
