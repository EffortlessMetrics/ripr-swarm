# Golden Output Changes

## Pending — python_unittest_plain_case_base_not_collected (1)

Reason:
RIPR-SPEC-0028 / #17880: new fixture; native pytest and unittest runs establish the class (a plain project class named TestCase is not a unittest case base)

Command:
`cargo xtask goldens bless python_unittest_plain_case_base_not_collected --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_unittest_plain_case_base_not_collected (2)

Reason:
RIPR-SPEC-0108 / #17880: add the full human classification projection the honesty corpus reads; class and JSON unchanged

Command:
`cargo xtask goldens bless python_unittest_plain_case_base_not_collected --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_unittest_plain_case_base_not_collected (3)

Reason:
RIPR-SPEC-0028: #17880 merge main's #17598 no-path wording (says what ripr could not find, asks to check existing tests first)

Command:
`cargo xtask goldens bless python_unittest_plain_case_base_not_collected --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_unittest_plain_case_base_not_collected (4)

Reason:
RIPR-SPEC-0026: unplaced and compound Python boundaries name the analyzer limit and a conditional manual step instead of a test edit (#10985, #14345)

Command:
`cargo xtask goldens bless python_unittest_plain_case_base_not_collected --reason "..."`

Updated:
- `expected/human.txt`
