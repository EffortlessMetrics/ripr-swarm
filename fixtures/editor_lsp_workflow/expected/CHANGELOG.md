# Fixture Changelog: editor_lsp_workflow

## 2026-05-10

- Added the canonical Lane 3 editor/LSP workflow fixture. It reuses the
  boundary-gap behavior while pinning the saved-workspace editor projection:
  diagnostics, hover, code actions, first-useful-action status, stale refresh
  guidance, and static-only limits.

## Pending

Reason:
RIPR-SPEC-0026 output(language): RustAdapter tags each Finding with language=rust; check.json gains the additive optional language field

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
audit LSP code-action titles: seam->test gap, analysis->Refresh Analysis

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/lsp-code-actions.json`

## Pending

Reason:
schema 0.2: dedup assertion text into finding-level assertion_texts map (#1035)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
content-addressed-probe-ids-#1053

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
platform-stable content-addressed ids (#1053): normalize owner path separators in fp8

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
add relation_reason and relation_confidence fields to related_test JSON output

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
changed semantic heads use canonical parser expressions and content-addressed probe identities

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0122: render the missing-discriminator value without restating the label

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0151: rebless check JSON for the additive source_currentness field; classifications, stages, confidence, counts, and recorded coordinates remain unchanged.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (3)

Reason:
#3906: the repair-eligible seam's editor projection now leads the agent loop with the repair start (`Start repair: copy repair command`, `ripr.copyAgentRepairCommand`, `ripr agent repair --root . --seam-id 67fc764ba37d77bd --phase before`) and the hover names it first; every other action and hover line is unchanged.

Command:
Hand-curated editor projection; the matching producer output is pinned by `cargo test -p ripr --lib lsp::tests::boundary_gap_lsp_code_actions_match_fixture_expectation`.

Updated:
- `expected/lsp-code-actions.json`
- `expected/lsp-hover.md`

## Pending — editor_lsp_workflow (4)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (5)

Reason:
RIPR-SPEC-0122: discriminator evidence line no longer says yes on findings that are not exposed

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (6)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (7)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (8)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (9)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — editor_lsp_workflow (10)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — editor_lsp_workflow (11)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (12)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (13)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (14)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (15)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (16)

Reason:
#4001: the LSP code-actions and hover goldens are pinned to production output (`lsp::tests::editor_lsp_workflow_lsp_goldens_match_production`); handoff commands carry `--root <root>` and `<root>/` redirects, and the hover page's missing-discriminator, suggested-test-shape and handoff sections are the production seam hover's lines verbatim

Command:
`cargo test -p ripr --lib editor_lsp_workflow_lsp_goldens_match_production`

Updated:
- `expected/lsp-code-actions.json`
- `expected/lsp-hover.md`

## Pending — editor_lsp_workflow (17)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (18)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (19)

Reason:
RIPR-SPEC-0001: bounded human check drill-down prints the eligible seam repair line (ripr repair <seam-id>, #8166 Slice C); fixture seam is the repair-eligible weakly gripped boundary gap

Command:
`cargo xtask goldens bless --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (20)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (21)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (22)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (23)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (24)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (25)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (26)

Reason:
RIPR-SPEC-0122: #10920 review - the weak-infection hint claimed no test input tells the versions apart; the admitted relational sibling case (#10916) has asserted inputs that evaluate differently, so the hint now states the assertion-level fact

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (27)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (28)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (29)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (30)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (31)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — editor_lsp_workflow (32)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (33)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (34)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (35)

Reason:
RIPR-SPEC-0020: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — editor_lsp_workflow (36)

Reason:
RIPR-SPEC-0186/RIPR-SPEC-0124 #16016: the history-preserving public import
amended this fixture's expected LSP diagnostic to record the narrower pairing
authority's weaker reading of the discriminate stage. The restored same-test
pairing authority reads the owner's boundary call as paired, so the
diagnostic's discriminate stage reads `yes` again. The expected output is
restored to the value production renders; no other field changes.

Command:
`cargo xtask goldens bless editor_lsp_workflow --reason "..."`

Updated:
- `expected/lsp-diagnostics.json`
