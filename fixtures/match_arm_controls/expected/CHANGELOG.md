# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0164: computed-value, guard, bare-identifier, and char-scrutinee match variants stay weakly_exposed with zero hop provenance

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (3)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (4)

Reason:
RIPR-SPEC-0122: discriminator evidence line no longer says yes on findings that are not exposed

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (5)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (6)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (7)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (8)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — match_arm_controls (9)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — match_arm_controls (10)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (11)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (12)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: review fix #5268 - quoted string/char literals are now byte-encoded in the Rust gap discriminator key so distinct predicates never share one identity; golden-drift.json shows zero semantic flips on the re-run

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (13)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (14)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (15)

Reason:
RIPR-SPEC-0001 unresolved boundary input (#6674, #6693): an operand ripr cannot map to related-test inputs reads infection_unknown 'Changed boundary input is unresolved' instead of a missing equality discriminator with 'observed values: unknown'; no exposed finding

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (16)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (17)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (18)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (19)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (20)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (21)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (22)

Reason:
RIPR-SPEC-0001: an unmapped local boundary operand and a neutral input-free fallback name the literal inputs that would settle the unknown (#9276)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (23)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (24)

Reason:
RIPR-SPEC-0122: infection_unknown next step names a concrete action (#9244 item 5); wording only, no classification change

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (25)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (27)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (28)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (29)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (30)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (31)

Reason:
RIPR-SPEC-0164: alternatives, char scrutinee and literal-tail callee resolve; computed-value and char probes read weakly_exposed (tests pin one row)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (32)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (33)

Reason:
RIPR-SPEC-0164: guard-variant probe moves infection_unknown -> weakly_exposed because an exactly evaluable match guard (spec-b-0164-guard-arm) now resolves the helper operand; the bare-identifier variant stays fail-closed; mirrors the #10196 literal-callee/char moves

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (34)

Reason:
RIPR-SPEC-0164: guard-variant probe credits on the combined tree; union-resolve the pending-entry reason with main's #10426 evidence-legend rewording

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (35)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (36)

Reason:
One-sided equality swap (RIPR-SPEC-0032, #10304): the single pinned row sits on the replaced constant, so it flips under the edit; all four runtime mutants are killed, so gap and unknown become exposed. The bare binding is read as a catch-all (RIPR-SPEC-0164 Example 4).

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (37)

Reason:
RIPR-SPEC-0032: one-sided equality swap, the single pinned row sits on the replaced constant and flips under the edit (runtime mutants killed), so gap and unknown become exposed; RIPR-SPEC-0164 Example 4 reads the bare binding as a catch-all

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (38)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (1)

Reason:
Source-only composition preserves main #10852 exposed verdicts and its exact-value discriminator summaries while retaining #10192 hidden kind/reason suffixes. The corresponding JSON facts and formatter contract were read independently. No analyzer execution or golden blessing was performed in this continuation; native comparison remains pending.

Command:
`git merge --no-commit --no-ff 4375bc7cc53e49d39bac2b53b2e8e524f790d6f3` (manual conflict composition afterward)

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (38)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (39)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (40)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (41)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (42)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (43)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (44)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (45)

Reason:
RIPR-SPEC-0122: the all-clear Start here says no test gap was found and that nothing is needed (#14080); human text only, check.json unchanged

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_controls (46)

Reason:
RIPR-SPEC-0122: a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (47)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (48)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (49)

Reason:
RIPR-SPEC-0164: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_controls (50)

Reason:
RIPR-SPEC-0164: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless match_arm_controls --reason "..."`

Updated:
- `expected/human.txt`
