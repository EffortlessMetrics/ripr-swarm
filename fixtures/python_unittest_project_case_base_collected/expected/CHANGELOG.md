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
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_unittest_project_case_base_collected --reason "..."`

Updated:
- `expected/human.txt`
