# Golden Output Changes

## Pending — python_plain_case_base_python_classes_collected (1)

Reason:
RIPR-SPEC-0028: #17880 control, a plain-case-base class that pytest collects another way stays exposed

Command:
`cargo xtask goldens bless python_plain_case_base_python_classes_collected --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_plain_case_base_python_classes_collected (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_plain_case_base_python_classes_collected --reason "..."`

Updated:
- `expected/human.txt`
