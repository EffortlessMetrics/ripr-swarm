# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0158: new fixture pinning the bounded value-transfer behavior (family matrix observes exact boundaries; unsupported chains fail closed by name)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158: review round 2 — operand resolution hoisted per probe (provenance text unchanged in content but regenerated), the starts_with hunk made a real behavior change, and quote-aware splitting/char escapes/dedup refinements

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158: the body_of fallback is now observed by its own oracle (the else branch returns the changed default), and the starts_with hunk is a real behavior change; exact operands compare canonical renderings directly

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158: the additive per-value provenance field now surfaces the evaluation chains and call sources the line-keyed assertion_texts map dropped (deferred #3295 follow-up)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0162: the propagation_unknown why-hint stops asserting the propagation the class marks unknown, and unknown-class limitation prose renders under the Analyzer limit label (human-only; the shared decision-layer text is unchanged)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158 (#3215 acceptance): add chars().next()/chars().next_back() parser-helper families to the binding_value_family_matrix matrix — two new boundary predicates observed from exact test inputs through the bounded value-transfer chain (provenance retained); existing four families unchanged

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0158 (#3215 acceptance, review): owner-led test names fix the token-coincidence wrong-owner reach on bump's checked_add probe, and head gains a Some-arm boundary row (head("xray")) so the chars().next() Some arm is observed exactly — a constant-'f' Some-arm mutation now fails the fixture

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (3)

Reason:
RIPR-SPEC-0122: exposed findings default to info severity

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (4)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (5)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (6)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (7)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — binding_value_family_matrix (8)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (9)

Reason:
RIPR-SPEC-0197 bool-owner pin: assert!(owner(..)) on a bool owner pins its whole result, so its strength relative to the tail predicate is strong; kind stays relational_check and every class is unchanged

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (10)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (11)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: review fix #5268 - quoted string/char literals are now byte-encoded in the Rust gap discriminator key so distinct predicates never share one identity; golden-drift.json shows zero semantic flips on the re-run

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (12)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (13)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (14)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (15)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (16)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (17)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (18)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (19)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (20)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (21)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (22)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (23)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (24)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (25)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (26)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (27)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (28)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (29)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (29)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (30)

Reason:
RIPR-SPEC-0122: incomplete evidence stage tokens render as plain words in the human repair advisory (#11025)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (31)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (32)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (33)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (34)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (#12118)

Reason:
#12118: the `binding_predicate_relation` evidence on a finding retargeted from a changed `let` now names the changed `let` declaration line; only that evidence string in check.json changes, human output, classes and ids are unchanged.

Operation:
Manual edit: appended ` (changed `let <binding>` declared at line N)` to each `binding_predicate_relation` evidence string, N taken from the fixture diff.patch.

Execution:
Source-only edit; native `cargo xtask goldens bless` could not run because the local container is out of memory (SIGKILL compiling `ripr`); hosted `goldens check` is the proof.

Updated:
- `expected/check.json`

## Pending — binding_value_family_matrix (35)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (36)

Reason:
RIPR-SPEC-0162: the check digest states the analyzer limit once; a Why hint that the Analyzer limit line repeats word for word is dropped (#14308)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — binding_value_family_matrix (37)

Reason:
RIPR-SPEC-0122: a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (38)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (39)

Reason:
RIPR-SPEC-0158: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`

## Pending — binding_value_family_matrix (40)

Reason:
RIPR-SPEC-0158: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless binding_value_family_matrix --reason "..."`

Updated:
- `expected/human.txt`
