# Golden Output Changes

## Pending — wildcard_oracle_wildcard_original (19e43c73)

Reason:
Independent score(1)==2 original/wrong controls pin whole-wildcard
non-promotion and retained exact/guarded discrimination. Actual source-bound
fast-mode CLI output retains one finding and one related test; no runtime
execution or representative-project accuracy claim is made by the analyzer.

Command:
`ripr check --root fixtures/wildcard_oracle_wildcard_original/input --diff fixtures/wildcard_oracle_wildcard_original/diff.patch --mode fast --json`
Repeated directly for human and human-full output with distinct cold caches;
CLI binary SHA2563690bf6f1a6cd80e6bc7d9f1fb97b7c6a5686ae2da09ffb1daf2263c77bc927d.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending - canonical fixture argv and landed Rust guidance

Reason:
The fixture runner passes forward-slash root/diff arguments on every platform.
The original frozen Windows calls used backslash arguments; quoting preceded
path normalization and left unnecessary quotes in the human goldens. Only
those known safe command arguments are reprojected here; hostile argument
quoting and the existing normalization/comparison policy remain unchanged.
The two wildcard short reports also retain the landed #5355/#5423
"Write a test for it" route at src/lib.rs:2; exposed and full reports do not
gain that route. Finding IDs, weak/strong oracles, evidence and recommendation
prose are unchanged. Required run 37215568518 observed the 12 human drifts
after policy, Clippy and 12016 tests passed; its first-difference report and
exact combined source justify this narrow expectation, pending successor CI.
No blanket bless, class promotion or representative accuracy claim is made.

Updated:
- expected/human.txt
- expected/human-full.txt

## Pending — wildcard_oracle_wildcard_original (1)

Reason:
RIPR-SPEC-0224: the examined wildcard test names why it misses the change (weak_assertion); verdict unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (2)

Reason:
RIPR-SPEC-0224: a matched related test keeps its oracle kind and strength in full output and adds why it still misses; verdicts unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (3)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (4)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (5)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (6)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (7)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (8)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (9)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (10)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (11)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (12)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (13)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (14)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (15)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (16)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (17)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (18)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (19)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (20)

Reason:
RIPR-SPEC-0122: #10701 a weak assertion on a changed return value or error with a direct caller test now reaches a repair start

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (21)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (22)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (23)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (24)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (25)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (26)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (27)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (28)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (29)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (30)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — wildcard_oracle_wildcard_original (31)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (32)

Reason:
RIPR-SPEC-0108: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_oracle_wildcard_original (33)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless wildcard_oracle_wildcard_original --reason "..."`

Updated:
- `expected/human.txt`
