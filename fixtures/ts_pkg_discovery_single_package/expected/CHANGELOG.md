# Golden Output Changes

## Pending

Reason:
Initial golden for single-package TypeScript discovery: package_root, workspace_root, framework_hint=jest, runner_hint=npm evidence lines added by RIPR-SPEC-0085 PR 2

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
PR 3: add typescript_verify_command evidence line; jest tests/math.test.ts inferred from jest framework + npm runner

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
PR5: additive oracle metadata lines (observed/expected/confidence/evidence_ref)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0088 §PR8: named limitation now surfaced for blocked TS packet

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0094: additive relation_reason+relation_confidence fields now populated in TS related_tests (DirectOwnerCall->direct_owner_call/high, ImportedOwnerCall->import_path_affinity/medium, etc.); existing fixture classes, oracle strength, and probe data unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive typescript_test_runner evidence field (TS must-use roadmap item 3)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
issue 2273: digest discriminator label reflects observed-advisory state for exposed preview findings; preview_limited safe action distinguishes complete-but-advisory repair packet

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
show preview language metadata in human finding digests

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0076: raise exposed default severity from info to warning so the strongest finding class is not quieter than weaker classes

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0151: additive per-finding source_currentness disposition (#3280); removed-only Rust probes record the base-side line coordinate

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0152: preview findings resolve candidate_current from head-side delta evidence; base-deleted findings gain the human revision label and leave actionable projections

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (3)

Reason:
RIPR-SPEC-0082/RIPR-SPEC-0122 wording owner change (PR #3978): Why lines re-derived from reach/observe stage state, preview notes use language display names with singular file counts, recovery detail lines end with exactly one period; mechanical re-render of unchanged fixture evidence

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (4)

Reason:
RIPR-SPEC-0122 (#4216): TS/JS preview safe next action is terminal for a closed repair packet (quotes the validator's why_not_actionable) and says no repair for an exposed finding

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (5)

Reason:
RIPR-SPEC-0122: omit zero-count languages, keep the empty-result caveat to empty runs, cut digest lines at word boundaries

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (6)

Reason:
RIPR-SPEC-0122: exposed findings default to info severity

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (7)

Reason:
RIPR-SPEC-0046 RIPR-SPEC-0047: check JSON now carries a top-level source_subject stamp with the analysis-time content digests of the files a derived gap ledger names (#4544); no finding, classification, or human output changed.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (8)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (9)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — ts_pkg_discovery_single_package (10)

Reason:
RIPR-SPEC-0085: TypeScript verify commands launch the framework through the package runner (npx --no-install, pnpm exec, yarn, bun run) because node_modules/.bin is not on PATH

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (11)

Reason:
RIPR-SPEC-0140: issue 5988 populates identity.config_identity from the canonical finding-affecting config fingerprint whenever a ripr.toml is loaded, so fixtures that load one record it (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (12)

Reason:
RIPR-SPEC-0140: issue 5988 review repair publishes the fingerprint of the exact loaded ripr.toml text in identity.config_identity, so fixtures that load one record the text fingerprint (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (13)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (14)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (15)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (16)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (17)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (18)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (19)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (20)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (21)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (22)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (23)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (24)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (25)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (26)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (27)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (28)

Reason:
RIPR-SPEC-0088: TypeScript preview check JSON states top-level canonical_gap_id (#10709)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (29)

Reason:
RIPR-SPEC-0027 (#10704): an unmodeled TypeScript change shape (literal return, fallback/default literal, identity no-op, comment-only edit) reads infection_unknown with an infection_evidence_unknown stop reason and no repair packet instead of weakly_exposed/exposed decided by oracle strength alone; a changed line under an if arm no related test enters reads reachable_unrevealed with infection no

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

Note (#10700): `expected/human.txt` also moves its repair-refusal opening from the no-gap-id wording to `nothing to repair here`; that move is #10702/#10885 behavior, not caused by confidence_basis, and its transitional entry was removed in this bless.

## Pending — ts_pkg_discovery_single_package (30)

Reason:
RIPR-SPEC-0026: additive confidence_basis and Why capped line for TypeScript/JavaScript preview findings (#10700)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (31)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (32)

Reason:
RIPR-SPEC-0118 / #10692: observed-assertion label replaces Discriminator in the default check digest; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (33)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (34)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (35)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (36)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (37)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (38)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (39)

Reason:
RIPR-SPEC-0085: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_pkg_discovery_single_package (40)

Reason:
RIPR-SPEC-0085: #17346 Jest verify command runs with --coverage=false so a global coverage threshold cannot fail a single-file run

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`

## Pending — ts_pkg_discovery_single_package (41)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_pkg_discovery_single_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
