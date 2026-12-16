# Golden Output Changes

## Pending — python_unittest_project_case_base_collected (1)

Reason:
RIPR-SPEC-0028 / #17880: new fixture; native pytest and unittest runs establish the class (a plain project class named TestCase is not a unittest case base)

Command:
`cargo xtask goldens bless python_unittest_project_case_base_collected --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_unittest_project_case_base_collected (2)

Reason:
RIPR-SPEC-0108 / #17880: add the full human classification projection the honesty corpus reads; class and JSON unchanged

Command:
`cargo xtask goldens bless python_unittest_project_case_base_collected --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_unittest_project_case_base_collected (3)

Reason:
RIPR-SPEC-0002: #17751 preview note wording (folded from #18907); wording only, no verdict change

Command:
`cargo xtask goldens bless python_unittest_project_case_base_collected --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
