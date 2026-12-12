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
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_inline_require_member --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
