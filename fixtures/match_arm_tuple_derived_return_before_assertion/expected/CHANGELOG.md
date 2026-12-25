# Golden Output Changes

## Pending — match_arm_tuple_derived_return_before_assertion (1)

Reason:
RIPR-SPEC-0093/RIPR-SPEC-0108: #4068 review — new fixture pins the derived tuple-arm return-boundary non-promotion (relation assertion after a direct return stays weakly_exposed)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (2)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (3)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (4)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (5)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — match_arm_tuple_derived_return_before_assertion (6)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`
## Pending — match_arm_tuple_derived_return_before_assertion (5)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (7)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — match_arm_tuple_derived_return_before_assertion (8)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — match_arm_tuple_derived_return_before_assertion (9)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (10)

Reason:
RIPR-SPEC-0224: a matched related test keeps its oracle kind and strength in full output and adds why it still misses; verdicts unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (11)

Reason:
RIPR-SPEC-0224, #5508: observation_unconfirmed now reads 'ripr could not confirm that this assertion observes the changed behavior'; human-full re-blessed after rebase onto #5424. No verdict change.

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (12)

Reason:
RIPR-SPEC-0224, #5508: an observation_unconfirmed row is labelled 'unconfirmed:' instead of 'misses:' in human-full. No verdict change.

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (13)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (14)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: review fix #5268 - quoted string/char literals are now byte-encoded in the Rust gap discriminator key so distinct predicates never share one identity; golden-drift.json shows zero semantic flips on the re-run

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (15)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (16)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (17)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (18)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (19)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (20)

Reason:
RIPR-SPEC-0122: #8389 Summary names base-side findings, Hidden total equals listed bullets, all-unknown footer no longer claims a found absence

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (21)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (22)

Reason:
RIPR-SPEC-0152: base-side findings render at note severity in human output (#9004)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (23)

Reason:
RIPR-SPEC-0122: human output drops the observation_unverified token

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (24)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (25)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (27)

Reason:
RIPR-SPEC-0122: a head-only match-arm after row tells the reader to open the arm at its head line to read the new body (#9244)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (28)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (29)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (30)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (29)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (31)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (32)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (33)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (34)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (35)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (36)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (37)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (38)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (39)

Reason:
RIPR-SPEC-0001: evidence-first human output now states a repeated related-test miss sentence once per test and the explain verdict block references the Evidence row instead of re-listing the assertion and reason; every fact remains exactly once (agent-efficiency study, Nov 2-4)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (40)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (41)

Reason:
RIPR-SPEC-0001: head-only match-arm rows and their propagation sink name the arm's same-line result (#14420)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (42)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (43)

Reason:
RIPR-SPEC-0259: #13037 amendment, a weak finding whose related test already asserts an exact value names the unestablished link instead of the strengthen template; static class unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (44)

Reason:
RIPR-SPEC-0259: #13037 review repair, the match_arm and field_construction exact-oracle steps add an if-it-does branch naming the unconfirmed observation link; static class unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (45)

Reason:
RIPR-SPEC-0259: #13037 review repair, the match_arm exact-oracle step names an arm whose result is replaced before the assertion; static class unchanged

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (46)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (47)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (48)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (49)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (50)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`

## Pending — match_arm_tuple_derived_return_before_assertion (51)

Reason:
RIPR-SPEC-0151: the human-full source line names the old-file line of removed code (#15335)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (52)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (53)

Reason:
RIPR-SPEC-0093: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (54)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (55)

Reason:
RIPR-SPEC-0197: an assertion after a root return is not listed as an observed value (#19595)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_tuple_derived_return_before_assertion (56)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless match_arm_tuple_derived_return_before_assertion --reason "..."`

Updated:
- `expected/human.txt`
