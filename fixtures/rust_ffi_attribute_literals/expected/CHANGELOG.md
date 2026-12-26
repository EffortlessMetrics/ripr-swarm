# Golden Output Changes

## Pending — rust_ffi_attribute_literals (1)

Reason:
RIPR-SPEC-0062: raw doc strings and comments are not FFI attributes; preserve the real unsafe(no_mangle) after raw documentation. Three public check_workspace controls fail before and pass after the lexical split repair.

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (2)

Reason:
RIPR-SPEC-0002: #7755 double-colon fix (language counts use =); #7756 labelled human lines carry no terminal period

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (3)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (4)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (5)

Reason:
RIPR-SPEC-0122: no_static_path Weakness list no longer restates the Evidence block (#9033)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (6)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (7)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (8)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (9)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (10)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (11)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (12)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (11)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (13)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (14)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (15)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals, the stub chooser and the no-static-path Next step (#11619)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (16)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (17)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (18)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (19)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged
Reach summary of a workspace-unreferenced owner now ends '(unreferenced in workspace)' (RIPR-SPEC-0219, #12766); class unchanged

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`
Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (20)
Reason:
Unreferenced-in-workspace marker withheld: the owner carries an exporting attribute or its name appears elsewhere as a whole word (RIPR-SPEC-0219 review fix, #12766); class unchanged

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (21)

Reason:
RIPR-SPEC-0423: merge of origin/main union re-bless; additive evidence_stages rows combined with main-side bless entries and wording updates

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (22)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (23)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (24)

Reason:
RIPR-SPEC-0062: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (25)

Reason:
RIPR-SPEC-0113: give an ordinary Rust change with an empty test inventory a concrete first-test action.

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ffi_attribute_literals (26)

Reason:
RIPR-SPEC-0122: Hidden rows print their reason whole, and a gap row may name its test file (#20248)

Command:
`cargo xtask goldens bless rust_ffi_attribute_literals --reason "..."`

Updated:
- `expected/human.txt`
