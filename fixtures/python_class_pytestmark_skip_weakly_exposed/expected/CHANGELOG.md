# Golden Output Changes

## Pending — python_class_pytestmark_skip_weakly_exposed (1)

Reason:
RIPR-SPEC-0238: #17963 named skip mark and class pytestmark fixtures

Command:
`cargo xtask goldens bless python_class_pytestmark_skip_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_pytestmark_skip_weakly_exposed (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_class_pytestmark_skip_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`
