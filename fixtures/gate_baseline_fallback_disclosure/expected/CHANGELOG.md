# Golden Output Changes

## Pending — the gate says when it could not compare the baseline (#21193)

Reason:
A baseline that waives a candidate, for an input that records no evaluated base
revision, now carries `baseline_change` (`status: not_checked`) and a
`Baseline change` Markdown section. Decisions, statuses and warnings are
unchanged.

Command:
`ripr gate evaluate` with each fixture's recorded inputs (the output was checked
byte for byte apart from `analyzer_version`).

Updated:
- `gate-baseline/{line-moved-canonical-match,missing-canonical-identity,mixed-canonical-and-legacy-entries,two-gaps-one-line-same-class}/gate-decision.{json,md}`

## Pending

Reason:
#1964 (audit B1-F1): a fallback-only baseline join is refused when the baseline
entry carries a canonical gap id that differs from the candidate's, matching
`ripr baseline diff`. The `fallback-only-new-canonical` scenario now blocks and
`two-gaps-one-line-same-class` blocks its colliding gap; their JSON and
Markdown change (status, decision, no `baseline_match_kind`, no fallback
warning). The other three scenarios are unchanged.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs`

Updated:
- `expected/gate-baseline/fallback-only-new-canonical/gate-decision.{json,md}`
- `expected/gate-baseline/two-gaps-one-line-same-class/gate-decision.{json,md}`

Reason:
PR review round 1: the gate `subject` block now covers every CLI-supplied
decision-changing input, so the baseline scenario goldens gain a `baseline`
content-hash entry beside `pr_guidance`. Decisions, warnings, and Markdown
are unchanged; `analyzer_version` stays pinned.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs`

Updated:
- `expected/gate-baseline/*/gate-decision.json` (5 scenarios)

# Golden Output Changes

## Pending

Reason:
#5263: gate-decision.json now records an additive `subject` identity block
(build `analyzer_version`, per-input sha256 content hashes, and the copied
producer receipt). Decisions, warnings, `baseline_match_kind` disclosure,
status and Markdown are unchanged; `analyzer_version` is pinned to a fixed
placeholder in goldens with a shape check on the renderer's own stamp.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs`

Updated:
- `expected/gate-baseline/*/gate-decision.json` (5 scenarios)

# Golden Output Changes

## Pending

Reason:
#3906 (F60-14, F60-2(c)): gate-decision Markdown leads a carried repair start with the after-phase step and labels verify and receipt as the manual alternative that names its prerequisites. JSON is unchanged.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs`

Updated:
- `expected/gate-baseline/*/gate-decision.md`

## Pending

Reason:
new fixture for issue #1934 baseline fallback disclosure corpus; comment-only diff keeps the check golden minimal

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (3)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (4)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (5)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (6)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — gate_baseline_fallback_disclosure (7)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless gate_baseline_fallback_disclosure --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
