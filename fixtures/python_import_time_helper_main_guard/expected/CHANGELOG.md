# Golden Output Changes

## Pending — python_import_time_helper_main_guard (1)

Reason:
RIPR-SPEC-0028: #18964 import-time helper caller fixture

Command:
`cargo xtask goldens bless python_import_time_helper_main_guard --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_import_time_helper_main_guard (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_import_time_helper_main_guard --reason "..."`

Updated:
- `expected/human.txt`
