# Golden Output Changes

## Pending — python_method_call_on_test_module_class_not_owner_reach (1)

Reason:
RIPR-SPEC-0028: a method call on a test-module class does not relate a same-named owner method (#17644)

Command:
`cargo xtask goldens bless python_method_call_on_test_module_class_not_owner_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_call_on_test_module_class_not_owner_reach (2)

Reason:
RIPR-SPEC-0028: a call on a class the test module defines is not a call of the owner, so only the heuristic link remains (#17644, #17674)

Command:
`cargo xtask goldens bless python_method_call_on_test_module_class_not_owner_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_call_on_test_module_class_not_owner_reach (3)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_call_on_test_module_class_not_owner_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_call_on_test_module_class_not_owner_reach (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless python_method_call_on_test_module_class_not_owner_reach --reason "..."`

Updated:
- `expected/human.txt`
