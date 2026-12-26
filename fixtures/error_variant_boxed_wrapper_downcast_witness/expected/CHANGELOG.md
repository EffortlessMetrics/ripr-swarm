# Golden Output Changes

## Pending — error_variant_boxed_wrapper_downcast_witness (1)

Reason:
RIPR-SPEC-0106: issue #3700 producer regression fixture pinning boxed-error wrapper downcast witness credit and fail-closed companions

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (2)

Reason:
RIPR-SPEC-0106: issue #3700 producer regression fixture pinning boxed-error wrapper downcast witness credit and fail-closed companions

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (3)

Reason:
RIPR-SPEC-0106: re-bless after #3700 wrapper-seam fail-open gate — wrong-sibling and unrelated-enum witness sites corrected from exposed to weakly_exposed

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (4)

Reason:
RIPR-SPEC-0106: re-hash after stripping trailing whitespace from diff.patch blank context lines for git diff --check; parser treats blank and space-only context identically, classifications unchanged (2 exposed, 10 weak)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (5)

Reason:
RIPR-SPEC-0106: re-hash after adding Display and Error impls so the fixture input compiles standalone like its siblings; impls sit outside all diff hunks, classifications unchanged (2 exposed, 10 weak)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (6)

Reason:
RIPR-SPEC-0106: #3700 round-2 review (coderabbit g262-) — wrapper-seam missing-discriminator text and advice now name the wrapper-to-variant binding instead of generic exact-variant advice; classifications unchanged (2 exposed, 10 weak)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (7)

Reason:
RIPR-SPEC-0106: #3700 final consolidation — wrapper map_err seams emit the typed wrapper_error_binding_unresolved limitation instead of lexical binding credit; classifications unchanged except the wrapper sites drop below exposed

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (8)

Reason:
RIPR-SPEC-0106: normalize empty context lines in the fixture diff.patch for git diff --check hygiene; classifications unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (9)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (10)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (11)

Reason:
RIPR-SPEC-0122: omit zero-count languages, keep the empty-result caveat to empty runs, cut digest lines at word boundaries

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (12)

Reason:
RIPR-SPEC-0122: exposed findings default to info severity

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (13)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (14)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (15)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — error_variant_boxed_wrapper_downcast_witness (15)

Reason:
RIPR-SPEC-0122: bounded human surfaces disclose their windows - related-test and observed-value caps, digest missing-discriminator and related-test totals, Hidden block names omitted findings by file:line (class) with the all-base-side distinction (#4320); RIPR-SPEC-0152: all-base-side runs name base-side evidence instead of a lower-priority framing

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (16)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`
## Pending — error_variant_boxed_wrapper_downcast_witness (15)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (17)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — error_variant_boxed_wrapper_downcast_witness (18)

Reason:
RIPR-SPEC-0001: quarantine unresolved property macro promotion and honor producer-owned typed limitations in human triage; ordinary discriminator controls remain unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (19)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — error_variant_boxed_wrapper_downcast_witness (20)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (21)

Reason:
RIPR-SPEC-0224: a matched related test keeps its oracle kind and strength in full output and adds why it still misses; verdicts unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (22)

Reason:
RIPR-SPEC-0224, #5508: observation_unconfirmed now reads 'ripr could not confirm that this assertion observes the changed behavior'; human-full re-blessed after rebase onto #5424. No verdict change.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (23)

Reason:
RIPR-SPEC-0224, #5508: an observation_unconfirmed row is labelled 'unconfirmed:' instead of 'misses:' in human-full. No verdict change.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (24)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`
## Pending - #5713 reviewed discarded-matcher calibration

Reason:
Reject the discarded theme_summary matches result as an oracle: its two wrapper findings become reachable_unrevealed with unknown/none metadata and the retained no_assertion consumer. Genuine typed/downcast asserting witnesses retain their credit or bounded wrapper limitation. Optional wrapper fields are absent for unrevealed findings; preserve secondary unresolved-binding missing text.

Producer:
Hosted required run37242804945 at613e800282fbf542435831660e4d23a8fa3a4b5a; immutable artifact11318434713, ZIP SHA2562353af6f2a55a514024683d93fb53d474228bd537e71a77bcd57898400b7b4a7.

Transfer:
Exact guarded producer-byte replacement after complete semantic review. No local build, rerun, normalization, or blanket blessing.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (25)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`
## #5713 incoming-main observation wording

Reason:
The existing observation_unconfirmed renderer (#5508) discloses an unknown
observation rather than an established miss. Only explanation wording changes;
classes, oracle kinds/strengths and other JSON values remain unchanged.
SPEC0094 singleton weak/unconfirmed policy and optional wrapper details remain.

Producer custody:
Exact b5af748229100b48bb327bcca813af963d6861c9 actual output from
run37252849648, artifact11322143395 (wildcard-calibration-1), ZIP SHA256
b59ea1caa1d210a1c667b7e9fc34011943e169ef35358575ae5ef206645d47d9.
Guarded producer-byte transfer after semantic review; no local cargo bless ran.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (26)

Reason:
RIPR-SPEC-0002: merge of origin/main onto the #5996 workspace-relative location owner — the expected files regenerate with main's triage/wording updates and the shared root-relative location form (issue #5996)
## Pending — error_variant_boxed_wrapper_downcast_witness (24)

Reason:
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (27)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (28)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (29)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (30)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (31)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (32)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (33)

Reason:
RIPR-SPEC-0001: diff-check reach evidence names only tests whose relation establishes reach (#9033)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (34)

Reason:
RIPR-SPEC-0224: human output words a test with no assertion 'uses no oracle' (#8747)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (35)

Reason:
RIPR-SPEC-0224: JSON evidence_path words a test with no assertion 'uses no oracle' (#8747)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (36)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (37)

Reason:
RIPR-SPEC-0224: multi-line related-test oracle collapses to one human evidence row (#9165); formatting only, no verdict change

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (38)

Reason:
RIPR-SPEC-0122: human output drops the observation_unverified token

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (39)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (40)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (41)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (42)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (43)

Reason:
RIPR-SPEC-0224

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (44)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (45)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (46)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (47)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (47)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (48)

Reason:
RIPR-SPEC-0122: #10701 a weak assertion on a changed return value or error with a direct caller test now reaches a repair start

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (49)

Reason:
RIPR-SPEC-0122: #10859 a workspace holding a macro or outside-crate item may generate a Drop impl no scan reads, so the return-value start is withheld

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (50)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (51)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (52)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (53)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (54)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (55)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (56)

Reason:
RIPR-SPEC-0122: Hidden rows sharing file, owner, class and reason merge into one row (#14299)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (57)

Reason:
RIPR-SPEC-0224 #14483: the JSON oracle summary and the Related test headline rank rows by the shared observation tier, so a no_call_path or assertion_not_observing row no longer speaks for the finding while a row that reaches the change is listed

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`

## Pending — error_variant_boxed_wrapper_downcast_witness (58)

Reason:
RIPR-SPEC-0122: grouped Hidden rows name their members' line runs instead of a covering range (#14682); a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (59)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (60)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (61)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (62)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (63)

Reason:
RIPR-SPEC-0108: merge swarm main 4badffabd0 (#16460 Terms wording and 1.217 composed tree) on Linux 1.95.0

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (64)

Reason:
RIPR-SPEC-0122: describe the Hidden and removed-code test evidence without assuming owner reach (#16456)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (64)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/check.json`

## Pending — error_variant_boxed_wrapper_downcast_witness (65)

Reason:
RIPR-SPEC-0106: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (66)

Reason:
RIPR-SPEC-0001: history-sync join of public ripr 17006048 with swarm main cbf02183 (#17103)

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`

## Pending — error_variant_boxed_wrapper_downcast_witness (67)

Reason:
RIPR-SPEC-0122: joined human wording after main's plain error-path entry

Command:
`cargo xtask goldens bless error_variant_boxed_wrapper_downcast_witness --reason "..."`

Updated:
- `expected/human.txt`
