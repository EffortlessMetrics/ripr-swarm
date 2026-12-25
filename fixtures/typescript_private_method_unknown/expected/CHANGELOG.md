# Golden Output Changes

## Pending — cross-surface annotation conformance (#12925)

Add the existing finding projection as `sarif.json` and `github.txt` under
RIPR-SPEC-0008 cross-surface conformance. Class, canonical identity,
configured severity and refusal guidance come from the existing producer;
the check/human goldens and analyzer behavior are unchanged.

## Pending — typescript_private_method_unknown (1)

Reason:
RIPR-SPEC-0243: pin truthful unknown reach and advisory output for private methods without tests

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (2)

Reason:
Regenerate from renderer after hand-edit; RIPR-SPEC-0243 private_member_reach_unknown guidance wording

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (3)

Reason:
RIPR-SPEC-0246: plain wording for TypeScript preview check text (#11619)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (4)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (5)

Reason:
RIPR-SPEC-0088: retain source-file provenance for advisory TypeScript-family unknown findings; verdicts and repair authority unchanged (#12930)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

The incidental new `human.txt` copied by the blessing command was discarded;
this update retains the existing human-surface inventory.

## Pending — typescript_private_method_unknown (6)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (7)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (8)

Reason:
RIPR-SPEC-0008: preview-language GitHub file= and SARIF uris anchored at the checkout top level (#15367)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/human.txt`
- `expected/sarif.json`
- `expected/github.txt`

## Pending — typescript_private_method_unknown (9)

Reason:
RIPR-SPEC-0008: SARIF alert messages are one plain line (#15374)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — typescript_private_method_unknown (10)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_private_method_unknown (11)

Reason:
RIPR-SPEC-0114 RIPR-SPEC-0246 (#17084): name the traced test edge instead of no related test; static_unknown cannot show an assertion is unneeded

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
- `expected/sarif.json`
- `expected/github.txt`

## Pending — typescript_private_method_unknown (12)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_private_method_unknown --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
- `expected/sarif.json`
- `expected/github.txt`
