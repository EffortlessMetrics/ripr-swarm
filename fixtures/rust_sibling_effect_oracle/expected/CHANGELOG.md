# Golden Output Changes

## Pending — rust_sibling_effect_oracle (1)

Reason:
RIPR-SPEC-0094 #7794: parser-only equalities cannot confirm an aggregation effect by oracle kind

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (2)

Reason:
RIPR-SPEC-0094 #7794: parser-only equalities remain unconfirmed for aggregation effects

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (3)

Reason:
RIPR-SPEC-0094: refresh human renderer wording after merging main; formatting-only

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (4)

Reason:
RIPR-SPEC-0094: merged main; reach summary no longer lists parser-only decoy tests and human output carries main's repair-not-ready line; verdicts unchanged

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (5)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (6)

Reason:
RIPR-SPEC-0197: effect assertions in the retained module need execution admission; json! at line 101 mentions format, so the line-374 assert_eq! is refused and the finding reads reachable_unrevealed (#8927)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (7)

Reason:
RIPR-SPEC-0224: multi-line related-test oracle collapses to one human evidence row (#9165); formatting only, no verdict change

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (7)

Reason:
RIPR-SPEC-0122: human output drops the observation_unverified token

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (8)

Reason:
RIPR-SPEC-0122: #9373 item 1 bounded Evidence stage and state legend; preserve current analysis, JSON and human-full

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (9)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (10)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (11)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (12)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (11)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (13)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (14)

Reason:
RIPR-SPEC-0122: check now prints one hand-written-test step when a gap has neither a repair start nor a stub, and only stub commands that produce a stub (#10710)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (15)

Reason:
RIPR-SPEC-0122: check human output drops the no-repair-route clause beside a repair advisory that names its own route or recovery (#10710)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (16)

Reason:
RIPR-SPEC-0094: restore JSON source-text backslashes the golden normalizer wrongly folded to '/' on non-Windows hosts (#11119)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_sibling_effect_oracle (17)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (18)

Reason:
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (19)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (20)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (21)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (22)

Reason:
RIPR-SPEC-0221: inert miss wording says shape that can keep the assertion from running

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (23)

Reason:
RIPR-SPEC-0122: the full human report keeps the assertion-not-credited evidence line the standard report shows (#14038)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (24)

Reason:
RIPR-SPEC-0122: the check digest states each fact once (no Why hint the Analyzer limit line repeats; no stage detail that repeats the missing-evidence line)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (25)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (26)

Reason:
RIPR-SPEC-0122: the call_deletion change type reads "a line that makes a call changed"; the family names the probe ripr runs on a changed call, not the edit (#15271); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (27)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (28)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (29)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (30)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (31)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_sibling_effect_oracle (32)

Reason:
RIPR-SPEC-0151: the human-full source line names the old-file line of removed code (#15335)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_sibling_effect_oracle (33)

Reason:
RIPR-SPEC-0229 #15401: the changed or_default seam sits inside the Ok(mut bytes) match arm of a file read no test input is read as selecting, so activation reads unknown and the missing-value list names a test input that reaches the changed code (human.txt only)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (34)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (35)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (36)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_sibling_effect_oracle (37)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless rust_sibling_effect_oracle --reason "..."`

Updated:
- `expected/human.txt`
