# Golden Output Changes

## Pending

Reason:
gap-3 honesty-clarity reword (RIPR-SPEC-0101): jest framework known, no lockfile → limitation reworden from typescript_runner_hint_unresolved to typescript_package_manager_unresolved; verify command unchanged.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "gap-3 reword: framework-known case now emits typescript_package_manager_unresolved instead of typescript_runner_hint_unresolved (RIPR-SPEC-0101)"`

Updated:
- `expected/check.json`

## Pending

Reason:
RIPR-SPEC-0085 PR6: new monorepo fixture demonstrating package-local ownership enforcement and typescript_target_unresolved limitation for cross-package test references

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0088 §PR8: named limitation now surfaced for blocked TS packet

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0094: additive relation_reason+relation_confidence fields now populated in TS related_tests (DirectOwnerCall->direct_owner_call/high, ImportedOwnerCall->import_path_affinity/medium, etc.); existing fixture classes, oracle strength, and probe data unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive typescript_test_runner evidence field (TS must-use roadmap item 3)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
issue 2273: digest discriminator label reflects observed-advisory state for exposed preview findings; preview_limited safe action distinguishes complete-but-advisory repair packet

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
show preview language metadata in human finding digests

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0076: raise exposed default severity from info to warning so the strongest finding class is not quieter than weaker classes

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0151: additive per-finding source_currentness disposition (#3280); removed-only Rust probes record the base-side line coordinate

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0152: preview findings resolve candidate_current from head-side delta evidence; base-deleted findings gain the human revision label and leave actionable projections

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (1)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (2)

Reason:
RIPR-SPEC-0082/RIPR-SPEC-0122 wording owner change (PR #3978): Why lines re-derived from reach/observe stage state, preview notes use language display names with singular file counts, recovery detail lines end with exactly one period; mechanical re-render of unchanged fixture evidence

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (3)

Reason:
RIPR-SPEC-0027 position/arity witness guard #4102: the pkg-a assertion passes the boundary literal 100 in the price position while the changed comparison reads discountPct (argument 2); the assertion cannot observe the changed boundary, so the classification downgrades exposed -> weakly_exposed and gap_state already_observed -> advisory with missing_discriminator discountPct == 100. Package-local selection (RIPR-SPEC-0085) unchanged: same single related test and oracle evidence.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (4)

Reason:
RIPR-SPEC-0122 (#4216): TS/JS preview safe next action is terminal for a closed repair packet (quotes the validator's why_not_actionable) and says no repair for an exposed finding

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (5)

Reason:
RIPR-SPEC-0122 (#4216 review): closed-packet TS/JS safe action bounds the quoted reason, drops the causal 'so', and asks unknown-class findings for a manual check

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (6)

Reason:
RIPR-SPEC-0122: omit zero-count languages, keep the empty-result caveat to empty runs, cut digest lines at word boundaries
RIPR-SPEC-0087: additive typescript_boundary_input evidence line for a read-only parameter boundary; packet readiness unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (7)

Reason:
RIPR-SPEC-0046 RIPR-SPEC-0047: check JSON now carries a top-level source_subject stamp with the analysis-time content digests of the files a derived gap ledger names (#4544); no finding, classification, or human output changed.
RIPR-SPEC-0122: digest Next step wraps instead of cutting the remedy; stop reasons carry a gloss; boxed-wrapper limitation text has no whitespace runs (#4323)
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (8)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (9)

Reason:
RIPR-SPEC-0122: bounded human surfaces disclose their windows - related-test and observed-value caps, digest missing-discriminator and related-test totals, Hidden block names omitted findings by file:line (class) with the all-base-side distinction (#4320); RIPR-SPEC-0152: all-base-side runs name base-side evidence instead of a lower-priority framing

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (10)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (11)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — typescript_monorepo_package_local (12)

Reason:
RIPR-SPEC-0085: TypeScript verify commands launch the framework through the package runner (npx --no-install, pnpm exec, yarn, bun run) because node_modules/.bin is not on PATH

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (13)

Reason:
RIPR-SPEC-0140: issue 5988 populates identity.config_identity from the canonical finding-affecting config fingerprint whenever a ripr.toml is loaded, so fixtures that load one record it (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (14)

Reason:
RIPR-SPEC-0140: issue 5988 review repair publishes the fingerprint of the exact loaded ripr.toml text in identity.config_identity, so fixtures that load one record the text fingerprint (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (15)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (16)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (17)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (18)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (19)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (20)

Reason:
RIPR-SPEC-0088: retain the named limitation and give a terminal manual observation check instead of asking for internal packet fields (#8630); verdict, JSON and packet eligibility unchanged.

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (21)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (22)

Reason:
typescript row-local related-test miss (#5495, RIPR-SPEC-0224): rows gain a typed non-decisional miss; class, stages and decision fields unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (23)

Reason:
RIPR-SPEC-0224: typescript row-local miss narrowed after review (#5495): no_assertion, missing_input and assertion_not_observing withheld; class, stages and decision fields unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (24)

Reason:
RIPR-SPEC-0224: TypeScript row-miss narrowed to proven paths (#5495)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (25)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (27)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (28)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (29)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (30)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (31)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (32)

Reason:
RIPR-SPEC-0224 (#10040): the TypeScript row-owned MissedBoundary fact now emits missing_input with the hedged 'seen' wording instead of observation_unconfirmed

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (33)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (34)

Reason:
RIPR-SPEC-0224: TS missing_input rows carry the finding's boundary as row-owned miss_support, so the renderer names it (#5495)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (35)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (36)

Reason:
RIPR-SPEC-0088: TypeScript preview check JSON states top-level canonical_gap_id (#10709)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (37)

Reason:
RIPR-SPEC-0026: additive confidence_basis and Why capped line for TypeScript/JavaScript preview findings (#10700)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (38)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (39)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (40)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (41)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (42)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (43)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (44)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (45)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (46)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (47)

Reason:
RIPR-SPEC-0085: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_monorepo_package_local (48)

Reason:
RIPR-SPEC-0085: #17346 Jest verify command runs with --coverage=false so a global coverage threshold cannot fail a single-file run

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_monorepo_package_local (49)

Reason:
RIPR-SPEC-0088: nested TypeScript package verify carries cwd (#18019); command unchanged

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_monorepo_package_local (50)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_monorepo_package_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
