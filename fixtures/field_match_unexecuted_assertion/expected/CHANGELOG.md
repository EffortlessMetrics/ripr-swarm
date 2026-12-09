# Golden Output Changes

## Pending — field_match_unexecuted_assertion (1)

Reason:
RIPR-SPEC-0229: an unexecuted direct-record assertion is refused by shared execution admission; unchanged runtime test passes a wrong arm

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (2)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (3)

Reason:
RIPR-SPEC-0224: cause-neutral assertion_not_credited sentence (#8780)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (4)

Reason:
RIPR-SPEC-0152: base-side findings render at note severity in human output (#9004)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (5)

Reason:
RIPR-SPEC-0224: JSON evidence_path words a test with no assertion 'uses no oracle' (#8747)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (6)

Reason:
RIPR-SPEC-0197: use generic Human assertion guidance when refusal provenance does not establish a macro identity; verdict and evidence unchanged (#8927)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (7)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (8)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (9)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (10)

Reason:
RIPR-SPEC-0122: a head-only match-arm after row tells the reader to open the arm at its head line to read the new body (#9244)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (11)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (12)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (13)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (12)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (14)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (15)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (16)

Reason:
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (17)

Reason:
RIPR-SPEC-0122 plain wording: non-Rust terminal says spot list / missing check, Python preview next step says missing check (#11619)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (18)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (19)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (20)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (21)

Reason:
RIPR-SPEC-0221: inert miss wording says shape that can keep the assertion from running

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (22)

Reason:
RIPR-SPEC-0122: the full human report keeps the assertion-not-credited evidence line the standard report shows (#14038)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (23)

Reason:
RIPR-SPEC-0122: the check digest states each fact once (no Why hint the Analyzer limit line repeats; no stage detail that repeats the missing-evidence line)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (24)

Reason:
RIPR-SPEC-0001: head-only match-arm rows and their propagation sink name the arm's same-line result (#14420)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (25)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (26)

Reason:
RIPR-SPEC-0224: inert row names the construct its refusals agree on (#15337)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (27)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (28)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (29)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (30)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/check.json`

## Pending — field_match_unexecuted_assertion (31)

Reason:
RIPR-SPEC-0151: the human-full source line names the old-file line of removed code (#15335)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — field_match_unexecuted_assertion (32)

Reason:
RIPR-SPEC-0229: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (33)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — field_match_unexecuted_assertion (34)

Reason:
RIPR-SPEC-0229: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`
