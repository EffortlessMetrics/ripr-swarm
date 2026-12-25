# Golden Output Changes

## Pending — python_module_qualified_helper_caller (1)

Reason:
RIPR-SPEC-0028: new fixture for #17854 module-qualified helper call

Command:
`cargo xtask goldens bless python_module_qualified_helper_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_qualified_helper_caller (2)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless python_module_qualified_helper_caller --reason "..."`

Updated:
- `expected/human.txt`
