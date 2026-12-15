# Golden Output Changes

## Pending — python_string_transform_discriminating_control (1)

Reason:
RIPR-SPEC-0028: #17798 a changed string literal in a method chain no related input separates reads weakly_exposed; one separating input keeps it exposed

Command:
`cargo xtask goldens bless python_string_transform_discriminating_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_string_transform_discriminating_control (2)

Reason:
RIPR-SPEC-0028: #17798 add the human-full surface the honesty corpus reads

Command:
`cargo xtask goldens bless python_string_transform_discriminating_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_string_transform_discriminating_control (3)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_string_transform_discriminating_control --reason "..."`

Updated:
- `expected/human.txt`
