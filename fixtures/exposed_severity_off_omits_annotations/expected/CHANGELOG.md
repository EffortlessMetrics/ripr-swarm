# Golden Output Changes

## Pending — exposed_severity_off_omits_annotations (1)

Reason:
RIPR-SPEC-0008: exposed findings configured off are omitted from SARIF and GitHub annotations (#17602)

Command:
`cargo xtask goldens bless exposed_severity_off_omits_annotations --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
- `expected/sarif.json`
- `expected/github.txt`

## Pending — exposed_severity_off_omits_annotations (2)

Reason:
RIPR-SPEC-0017: annotation title names the unrevealed-gap meaning (main #18577), applied to this PR's exposed-off fixture

Command:
`cargo xtask goldens bless exposed_severity_off_omits_annotations --reason "..."`

Updated:
- `expected/github.txt`

## Pending — exposed_severity_off_omits_annotations (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless exposed_severity_off_omits_annotations --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
- `expected/sarif.json`
- `expected/github.txt`
