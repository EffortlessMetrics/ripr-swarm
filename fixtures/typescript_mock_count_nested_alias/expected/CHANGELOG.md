# Golden Output Changes

## Pending — typescript_mock_count_nested_alias (1)

Reason:
RIPR-SPEC-0243 decision 22 and RIPR-SPEC-0246 rule 9: an admitted nested unique count alias stays weak; original/equivalent/wrong-argument Node shim executions pass, while argument-pin controls reject actual 5 versus expected 8; only this new fixture is seeded.

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (2)

Reason:
RIPR-SPEC-0243 decision 22: retain the same Node compatibility fixture as approved TypeScript input bridge.ts; runtime original/rewrite/wrong-argument controls pass, old analyzer falsely exposes, repaired analyzer stays weak; update only this new fixture input identity, with no policy or gate edit.

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

Receipt clarification: after renaming the retained bridge to TypeScript, the normalized check/human output bytes and input_identity were unchanged. This run updates the runtime-surface receipt; it does not establish a changed input identity.

## Pending — typescript_mock_count_nested_alias (3)

Reason:
RIPR-SPEC-0243 decision 22: integrate accepted main #10258 digest wrapping; retain the complete missing/advisory prose for this owned mock-count fixture; classification, source oracle, JSON and human-full bytes are unchanged.

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (4)

Reason:
RIPR-SPEC-0106: preserve count/pin classifications and JSON/full evidence while aligning these five owned digests with accepted main summary legends and missing-gap Next wording.

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (5)

Reason:
RIPR-SPEC-0243: refresh stale fixture goldens to the current main output contract; plain summary wording from main e7a35fba89 #10886 and canonical_gap_id ordering from main 96d6dab294 #10919; goldens check at 5852202dcb judged formatting_only; classifications unchanged

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (6)

Reason:
RIPR-SPEC-0243: refresh stale mock-count fixture goldens to the current main output contract after the main merge; plain summary wording and confidence-basis keys from main, classifications unchanged

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (7)

Reason:
#10697: plain wording for discriminator and seam in default human output; mirror the shared evidence/legend/no-seam rewording and reword TS preview discriminator labels to missing-check wording (safe, observed-advisory and exact-error-variant)

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
- `expected/human.txt`

## Pending — typescript_mock_count_nested_alias (8)

Reason:
RIPR-SPEC-0243 mock-count path demotion; re-bless against current main wording

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (9)

Reason:
RIPR-SPEC-0243 re-bless after #11828: non-promotable TS preview finding reports gap_state unknown instead of advisory; mock-count demotion unchanged, no move toward actionable

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (10)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (11)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (12)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (13)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (14)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_mock_count_nested_alias (15)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_mock_count_nested_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
