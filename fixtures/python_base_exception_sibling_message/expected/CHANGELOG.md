# Golden Output Changes

## Pending — python_base_exception_sibling_message (1)

Reason:
RIPR-SPEC-0108: an assertion on a sibling BaseException message does not observe the edited raise (#17068)

Command:
`cargo xtask goldens bless python_base_exception_sibling_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_base_exception_sibling_message (2)

Reason:
RIPR-SPEC-0122: patch-only --diff check names the missing base for a gap-bound start (#17584 after #18561 landed)

Command:
`cargo xtask goldens bless python_base_exception_sibling_message --reason "..."`

Updated:
- `expected/human.txt`
