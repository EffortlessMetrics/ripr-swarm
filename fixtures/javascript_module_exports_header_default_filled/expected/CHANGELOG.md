# Golden Output Changes

## Pending — javascript_module_exports_header_default_filled (1)

Reason:
RIPR-SPEC-0027 and RIPR-SPEC-0108: an assigned function header reads as its declaration, with an exposed body control (#17788)

Command:
`cargo xtask goldens bless javascript_module_exports_header_default_filled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_module_exports_header_default_filled (2)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_module_exports_header_default_filled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
