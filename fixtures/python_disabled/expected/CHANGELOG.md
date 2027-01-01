# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0028: pin disabled Python preview behavior

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
schema 0.2: dedup assertion text into finding-level assertion_texts map (#1035)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0082 not-enabled disclosure + enabled/analyzed fields (#1111)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (3)

Reason:
RIPR-SPEC-0082/RIPR-SPEC-0122 wording owner change (PR #3978): Why lines re-derived from reach/observe stage state, preview notes use language display names with singular file counts, recovery detail lines end with exactly one period; mechanical re-render of unchanged fixture evidence

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (4)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (5)

Reason:
RIPR-SPEC-0122: analysis-outcome Limitation lines lead with plain words; kind, stage and recovery tokens stay in parentheses (#4323)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (6)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (7)

Reason:
RIPR-SPEC-0140: issue 5988 populates identity.config_identity from the canonical finding-affecting config fingerprint whenever a ripr.toml is loaded, so fixtures that load one record it (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (8)

Reason:
RIPR-SPEC-0140: issue 5988 review repair publishes the fingerprint of the exact loaded ripr.toml text in identity.config_identity, so fixtures that load one record the text fingerprint (single-field intended flip, formatting-only 1-line drift)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (9)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (10)

Reason:
RIPR-SPEC-0255: check discloses the loaded ripr.toml - human header gains a config: line and check JSON gains a top-level config_path member exactly when a config file loaded; fixture inputs carry ripr.toml, so both surfaces add the disclosure (#7536)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (11)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (12)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (13)

Reason:
RIPR-SPEC-0122: bounded limitation lines drop schema tokens (#8165)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (14)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (15)

Reason:
docs/OUTPUT_SCHEMA.md: summary.changed_files_by_language now lists the path-routed changed files of a language whose adapter did not run (#10719); human output gains the by-language line

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (16)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_disabled (17)

Reason:
RIPR-SPEC-0082: enable snippet starts from the explicit language list (#15989)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_disabled (18)

Reason:
RIPR-SPEC-0082: the enable hint for an existing languages list is one line to set

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_disabled (19)

Reason:
RIPR-SPEC-0082: preview note says not an all-clear and advisory, without a Rust baseline (#17751)

Command:
`cargo xtask goldens bless python_disabled --reason "..."`

Updated:
- `expected/human.txt`
