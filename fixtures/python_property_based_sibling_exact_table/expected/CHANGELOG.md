# Golden Output Changes

## Pending — python_property_based_sibling_exact_table

Reason:
RIPR-SPEC-0238: a property-based sibling no longer hides an exact table (#17646)

Command:
`cargo xtask goldens bless python_property_based_sibling_exact_table --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_property_based_sibling_exact_table (1)

Reason:
RIPR-SPEC-0028: diff.patch drops its trailing blank context lines (git diff --check); only input_identity changes

Command:
`cargo xtask goldens bless python_property_based_sibling_exact_table --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_property_based_sibling_exact_table (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_property_based_sibling_exact_table --reason "..."`

Updated:
- `expected/human.txt`
