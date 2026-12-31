# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0154: initial parity fixture (#3284)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0154: initial parity fixtures — identical oracle, classification, and gap accounting across equivalent harness forms (#3284)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158: the additive per-value provenance field now surfaces the evaluation chains and call sources the line-keyed assertion_texts map dropped (deferred #3295 follow-up)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (1)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (2)

Reason:
RIPR-SPEC-0001 (#4216 row 5): brace-only and else-only changed lines (`}`, `} else {`) no longer seed static_unknown probes. Only those findings are removed; every remaining finding is byte-identical, and summary/outcome counts drop by the removed count.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (3)

Reason:
RIPR-SPEC-0001: the one-line signature of a new function whose body is added too carries no behavior of its own and is no longer probed (parity with the TypeScript and Python adapters)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (4)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (5)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (6)

Reason:
RIPR-SPEC-0122: bounded human surfaces disclose their windows - related-test and observed-value caps, digest missing-discriminator and related-test totals, Hidden block names omitted findings by file:line (class) with the all-base-side distinction (#4320); RIPR-SPEC-0152: all-base-side runs name base-side evidence instead of a lower-priority framing

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (7)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (8)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — assertion_form_parity_assert_msg (9)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — assertion_form_parity_assert_msg (10)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (11)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (12)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (13)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (14)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (15)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (16)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (17)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (18)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (19)

Reason:
RIPR-SPEC-0001: output contract changed — 7798 collapse tautological unknown-sink flow row when sink text restates the kind label

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (20)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (21)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (22)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (23)

Reason:
RIPR-SPEC-0224: ungraded oracle reads '<kind> oracle, not graded against this probe' (#8388)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (24)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (25)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (27)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (28)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (29)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (30)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (31)

Reason:
RIPR-SPEC-0122: #10622 observed-boundary weak-oracle next step and advisory

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (32)

Reason:
RIPR-SPEC-0122: boundary-observed Next step says ripr grades the assertion as a weak check (#10622)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (33)

Reason:
RIPR-SPEC-0287: #10683 check no longer prints an agent stub command for a weak-oracle boundary finding that agent stub now refuses; it prints the refusal reason naming the existing test

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (34)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (34)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (35)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (36)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (37)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (38)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (39)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (40)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (41)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (42)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (43)

Reason:
RIPR-SPEC-0122: Hidden rows sharing file, owner, class and reason merge into one row (#14299)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (44)

Reason:
RIPR-SPEC-0154: each own-line branch value of the tail if/else is now a return_value probe (#14385); the else-branch row moves from static_unknown to propagation_unknown and the then-branch row reads weakly_exposed under the same weak assert! oracle

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (45)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`

## Pending — assertion_form_parity_assert_msg (46)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (47)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (48)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (49)

Reason:
RIPR-SPEC-0443: re-apply the bare-name tail weakly_exposed move on main's human wording

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (50)

Reason:
RIPR-SPEC-0154: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_form_parity_assert_msg (51)

Reason:
RIPR-SPEC-0197: for a changed condition a lone equality, and its guard twin, is graded as the assert_eq! that it equals (#21408); both forms move together

Command:
`cargo xtask goldens bless assertion_form_parity_assert_msg --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
