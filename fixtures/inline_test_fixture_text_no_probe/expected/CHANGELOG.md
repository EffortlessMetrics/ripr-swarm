# Golden Output Changes

## Pending — inline_test_fixture_text_no_probe (1)

Reason:
RIPR-SPEC-0002: new #3718 fixture, inline cfg(test) fixture-text change yields zero probes (scaffold placeholder manually replaced after inspection)

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (2)

Reason:
RIPR-SPEC-0002: drop trailing blank-context line from diff.patch for git diff --check; input_identity re-hash only

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (3)

Reason:
RIPR-SPEC-0002: correct hunk line counts after trailing-context removal; input_identity re-hash only

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (4)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (5)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (6)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (7)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (8)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (9)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (10)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (11)

Reason:
RIPR-SPEC-0147: #18055 names an edit confined to an inline test module as evidence_only_change

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (12)

Reason:
RIPR-SPEC-0147: #18055 evidence_only_change detail in plain wording

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — inline_test_fixture_text_no_probe (13)

Reason:
RIPR-SPEC-0147: a test-only change names a verify-separately recovery, not a failure (#20835)

Command:
`cargo xtask goldens bless inline_test_fixture_text_no_probe --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
