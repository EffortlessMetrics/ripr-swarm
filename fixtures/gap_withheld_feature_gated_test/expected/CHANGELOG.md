# Golden Output Changes

## Pending — gap_withheld_feature_gated_test (1)

Reason:
RIPR-SPEC-0240: paired fixture for gap withholding on analyzer-limit assertion refusals

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (2)

Reason:
RIPR-SPEC-0240: related tests carry #5424 per-test miss reasons

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (3)

Reason:
RIPR-SPEC-0240: rebased onto main, where finding paths render workspace-relative and gaps carry canonical_gap_id

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (4)

Reason:
RIPR-SPEC-0240: a withheld gap claims no missing test, so it gets no test-writing route, and its next step no longer points at the not-credited note

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (5)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (6)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (7)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (8)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (9)

Reason:
RIPR-SPEC-0224: cause-neutral assertion_not_credited sentence (#8780)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (10)

Reason:
RIPR-SPEC-0224: JSON evidence_path words a test with no assertion 'uses no oracle' (#8747)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (11)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (12)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (13)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (14)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (15)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (16)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (17)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (18)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (19)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (20)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (21)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (22)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (23)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (24)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (25)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (26)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (27)

Reason:
RIPR-SPEC-0122: the full human report keeps the assertion-not-credited evidence line the standard report shows (#14038)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (28)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (29)

Reason:
RIPR-SPEC-0240: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/human.txt`

## Pending — gap_withheld_feature_gated_test (30)

Reason:
RIPR-SPEC-0240: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless gap_withheld_feature_gated_test --reason "..."`

Updated:
- `expected/human.txt`
