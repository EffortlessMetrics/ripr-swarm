# Golden Output Changes

## Pending — python_method_result_local_exposed (1)

Reason:
RIPR-SPEC-0238: #17883 an exact equality on a method owner's result through a bound receiver observes the owner's output

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_exposed (2)

Reason:
RIPR-SPEC-0238: #18849 owner-result credit refuses order-erasing wrappers and changed side-effect writes

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — python_method_result_local_exposed (3)

Reason:
RIPR-SPEC-0238: the #11044 boundary witness does not pair a result-local assertion; class stays exposed, the observer row reads missing (#18849)

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_method_result_local_exposed (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/human.txt`
