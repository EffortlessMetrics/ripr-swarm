# Golden Output Changes

## Pending — typescript_inline_require_member (1)

Reason:
RIPR-SPEC-0243: inline require member call links like a file-level require (#17557)

Command:
`cargo xtask goldens bless typescript_inline_require_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_inline_require_member (2)

Reason:
RIPR-SPEC-0085: re-bless after #17391 added --coverage=false to the Jest verify command (formatting-only drift)

Command:
`cargo xtask goldens bless typescript_inline_require_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_inline_require_member (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_inline_require_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
