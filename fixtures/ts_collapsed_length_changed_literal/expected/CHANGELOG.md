# Golden Output Changes

## Pending — ts_collapsed_length_changed_literal (1)

Reason:
RIPR-SPEC-0243: new fixture pinning the #17980 collapsed-observation rule for a changed returned literal

Command:
`cargo xtask goldens bless ts_collapsed_length_changed_literal --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_collapsed_length_changed_literal (2)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_collapsed_length_changed_literal --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
