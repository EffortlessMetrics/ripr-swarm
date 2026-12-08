# Golden Output Changes

## Pending — macro_site_scoped_rest_limit (1)

Reason:
RIPR-SPEC-0240: scoped deferred definitions retain uncertainty (#8265)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (2)

Reason:
RIPR-SPEC-0240 (#8265): preserve the foreign-glob scoped-site witness after #8388 trusts std/core. Use builtin alloc with an explicit extern declaration; inspected native output retains two static_unknown findings, both limitation codes, the unscoped alloc glob and no gap IDs. The extra declaration moves the changed bound to line 4.

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (3)

Reason:
RIPR-SPEC-0240: re-bless after merging main; wording only (assertion-not-credited reason, no-oracle phrasing, repair-start line), classes remain static_unknown with no gap IDs (#8265)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (4)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (5)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (6)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — macro_site_scoped_rest_limit (7)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (8)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (9)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (10)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (11)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (12)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (8)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — macro_site_scoped_rest_limit (13)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (14)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (15)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (16)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (17)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (18)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (19)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (20)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (21)

Reason:
RIPR-SPEC-0122: the full human report keeps the assertion-not-credited evidence line the standard report shows (#14038)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (22)

Reason:
RIPR-SPEC-0369: a foreign glob cannot rebind a core prelude macro (rustc E0659, #16060); glob-dependent fixtures now call vec!

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (23)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — macro_site_scoped_rest_limit (24)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — macro_site_scoped_rest_limit (25)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — macro_site_scoped_rest_limit (26)

Reason:
RIPR-SPEC-0240: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — macro_site_scoped_rest_limit (27)

Reason:
RIPR-SPEC-0240: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless macro_site_scoped_rest_limit --reason "..."`

Updated:
- `expected/human.txt`
