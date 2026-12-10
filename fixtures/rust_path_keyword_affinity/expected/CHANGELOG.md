# Golden Output Changes

## Pending — rust_path_keyword_affinity (1)

Reason:
RIPR-SPEC-0172: new fixture, a path or declaration keyword (crate, union, macro_rules!) no longer relates an unrelated assertion test while a real identifier still does (#9171)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (2)

Reason:
RIPR-SPEC-0172: fixture now changes a pub union declaration line and a macro_rules! line, with unrelated sibling tests declaring their own union/macro, so declaration introducers are exercised (#9171)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (3)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (4)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (5)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (3)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (6)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (7)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (8)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (9)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals, the stub chooser and the no-static-path Next step (#11619)
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (10)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (11)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (12)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (13)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (14)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (15)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (16)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (17)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (18)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (19)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_path_keyword_affinity (20)

Reason:
RIPR-SPEC-0172: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (21)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_path_keyword_affinity (22)

Reason:
RIPR-SPEC-0172: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_path_keyword_affinity --reason "..."`

Updated:
- `expected/human.txt`
