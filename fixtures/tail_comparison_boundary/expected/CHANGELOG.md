# Golden Output Changes

## Pending — tail_comparison_boundary (1)

Reason:
RIPR-SPEC-0001: new fixture pinning that a comparison which is the whole tail of a -> bool owner propagates to the returned value, so a wrapper-reached threshold names its missing equality boundary (items == 10) and an on-boundary test is exposed

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (#4002); this fixture's golden was blessed on a base before that change, so --diff envelopes now omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed.

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (3)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (4)

Reason:
RIPR-SPEC-0122: exposed findings default to info severity

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (5)

Reason:
RIPR-SPEC-0122: discriminator evidence line no longer says yes on findings that are not exposed

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (6)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value
RIPR-SPEC-0197 (#4478): the test's assert_eq pins the free owner's whole return value on its unconditional tail, so the return_value discriminator is confirmed

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (7)

Reason:
RIPR-SPEC-0021: emitted related tests keep relation-confidence order so the primary Related test is the strongest relation

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (8)

Reason:
RIPR-SPEC-0122: bounded human surfaces disclose their windows - related-test and observed-value caps, digest missing-discriminator and related-test totals, Hidden block names omitted findings by file:line (class) with the all-base-side distinction (#4320); RIPR-SPEC-0152: all-base-side runs name base-side evidence instead of a lower-priority framing

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (9)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (10)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — tail_comparison_boundary (11)

Reason:
RIPR-SPEC-0197 (#4478): earns_gift(5) == true pins the changed boundary tail, so the predicate return_value finding reads exposed; ships_free has no calling test and stays weakly_exposed

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (12)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — tail_comparison_boundary (13)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (14)

Reason:
RIPR-SPEC-0224, #5508: observation_unconfirmed now reads 'ripr could not confirm that this assertion observes the changed behavior', an unknown rather than a claim that the assertion misses. The miss token and every decision field are unchanged.

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (15)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (16)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (17)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (18)

Reason:
RIPR-SPEC-0159: big_order_ships_free calls shipping, which calls ships_free; it now relates as helper_owner_call instead of owner_named_test (which wrongly said no call path) (#6694/#6672); related-test order follows the stronger relation; class unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (19)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (20)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (21)

Reason:
RIPR-SPEC-0259: Next step for error_path/return_value weakly_exposed findings names the missing input when the strongest related oracle is already exact (#7393); guidance text only, no class or evidence change

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (22)

Reason:
RIPR-SPEC-0259: the exact-oracle Next step now requires an admitted strong oracle on a credited row; self-computed expectations and uncredited rows keep the family template (#7393); guidance text only, no class or evidence change

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (23)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (24)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (25)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (26)

Reason:
RIPR-SPEC-0197: a returned bare comparison (-> bool tail) now reads its resolved missing equality boundary (#9094), so the wrapper-reached ships_free return_value finding names items == 10 as a missing input (infection weak, same class)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (27)

Reason:
RIPR-SPEC-0001: diff-check reach evidence names only tests whose relation establishes reach (#9033)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (28)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (29)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (30)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (31)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (32)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (33)

Reason:
RIPR-SPEC-0224

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (34)

Reason:
Conditional ReturnValue guidance when an exact assertion exists (RIPR-SPEC-0259, #8954); aligned tail-return and semicolon effect fixtures (RIPR-SPEC-0094)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (35)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (36)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (35)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (37)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (38)

Reason:
RIPR-SPEC-0122: #10920 review - the weak-infection hint claimed no test input tells the versions apart; the admitted relational sibling case (#10916) has asserted inputs that evaluate differently, so the hint now states the assertion-level fact

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (39)

Reason:
RIPR-SPEC-0122: incomplete evidence stage tokens render as plain words in the human repair advisory (#11025)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (40)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (41)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (42)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (43)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (44)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (45)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (46)

Reason:
RIPR-SPEC-0122: Hidden rows sharing file, owner, class and reason merge into one row (#14299)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — tail_comparison_boundary (47)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (48)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (49)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (50)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (51)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — tail_comparison_boundary (52)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless tail_comparison_boundary --reason "..."`

Updated:
- `expected/human.txt`
