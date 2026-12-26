# Golden Output Changes

## Pending — owner_return_pin_identity_traps (1)

Reason:
RIPR-SPEC-0197: initial golden for owner-return pins (#4478)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (2)

Reason:
RIPR-SPEC-0122 / #4520: bounded human check output leads the exposure line with the plain word the summary uses

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (3)

Reason:
RIPR-SPEC-0197 (#4478) acceptance fixture re-rendered in main's format: every identity trap stays non-exposed; per-finding confidence tracks main's current scoring, the 0-exposed contract is unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (4)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — owner_return_pin_identity_traps (5)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (6)

Reason:
RIPR-SPEC-0224, #5508: observation_unconfirmed now reads 'ripr could not confirm that this assertion observes the changed behavior', an unknown rather than a claim that the assertion misses. The miss token and every decision field are unchanged.

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (7)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (8)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (9)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (10)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (11)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (12)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (13)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (14)

Reason:
RIPR-SPEC-0001: #7593 pure proximity reach prompts inspection before assertion changes; exposure evidence is unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (15)

Reason:
RIPR-SPEC-0259: Next step for error_path/return_value weakly_exposed findings names the missing input when the strongest related oracle is already exact (#7393); guidance text only, no class or evidence change

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (16)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (17)

Reason:
RIPR-SPEC-0001: output contract changed - 7798 collapse tautological unknown-sink flow row when sink text restates the kind label

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (18)

Reason:
RIPR-SPEC-0108: #7642 matched oracle rows with a proximity-only relation now carry no_call_path on exposed and unknown classes so sibling tests no longer render as unqualified oracle evidence

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (19)

Reason:
RIPR-SPEC-0122: #7643 hidden-block bullets append each finding's currentness category when the omitted set mixes categories, connecting the count line's clauses to its rows

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (20)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (21)

Reason:
RIPR-SPEC-0122: #8389 Summary names base-side findings, Hidden total equals listed bullets, all-unknown footer no longer claims a found absence

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (22)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (23)

Reason:
RIPR-SPEC-0224: ungraded oracle reads '<kind> oracle, not graded against this probe' (#8388)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (24)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (25)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (27)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (28)

Reason:
RIPR-SPEC-0108: a name-token relation no longer credits an oracle, and a name-token-only owner gets inspection-first guidance rather than assertion advice (#9169); regenerated over main's #9373/#9244 wording

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_return_pin_identity_traps (29)

Reason:
RIPR-SPEC-0224

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (30)

Reason:
Conditional ReturnValue guidance when an exact assertion exists (RIPR-SPEC-0259, #8954); aligned tail-return and semicolon effect fixtures (RIPR-SPEC-0094)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (31)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (32)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (31)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (33)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (34)

Reason:
RIPR-SPEC-0122: check now prints one hand-written-test step when a gap has neither a repair start nor a stub, and only stub commands that produce a stub (#10710)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (35)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (36)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (37)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (38)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (39)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (40)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (41)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (42)

Reason:
RIPR-SPEC-0083: #13037 default missing-check line says no assertion was tied to the changed value when the next step says an exact assertion exists

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (43)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (44)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (45)

Reason:
RIPR-SPEC-0122: a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (46)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (47)

Reason:
RIPR-SPEC-0001: #7807 a removed line read as static_unknown only for lack of context is not reported again when its block replacement's modeled probe carries the whole removed text as before

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (48)

Reason:
RIPR-SPEC-0197: the overridden-default trap's test no longer reads as reaching Reader::next_word (#15273)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (49)

Reason:
RIPR-SPEC-0122: the Summary names findings whose reach is a test link ripr could not confirm (#15295)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (50)

Reason:
RIPR-SPEC-0197: a test whose every mention of the owner's name is a local closure or let binding of its body no longer relates by direct_owner_call (#14552)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (51)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (52)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (53)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`

## Pending — owner_return_pin_identity_traps (54)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (55)

Reason:
RIPR-SPEC-0108: #16609 discriminate summary says assertions exist but none is established as observing the change, instead of no assertion found

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`

## Pending — owner_return_pin_identity_traps (56)

Reason:
RIPR-SPEC-0122: the Summary's unconfirmed-link qualifier says no test is known to notice or reach the change (#18346)

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_identity_traps (57)

Reason:
RIPR-SPEC-0186: an owner-named call that does not settle on the associated owner (bare rival call, ambiguous sibling impl, <T as Tr>:: path) no longer lists its arguments as owner input (#19638); classes unchanged

Command:
`cargo xtask goldens bless owner_return_pin_identity_traps --reason "..."`

Updated:
- `expected/check.json`
