# Golden Output Changes

## Pending — python_attribute_unpack_keeps_helper_reach (1)

Reason:
RIPR-SPEC-0028: #17645 attribute unpacking is not a namespace write

Command:
`cargo xtask goldens bless python_attribute_unpack_keeps_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_attribute_unpack_keeps_helper_reach (2)

Reason:
RIPR-SPEC-0028: main's helper-only reach wording names the helper chain and grades its oracle as not graded against this probe; class unchanged

Command:
`cargo xtask goldens bless python_attribute_unpack_keeps_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_attribute_unpack_keeps_helper_reach (3)

Reason:
RIPR-SPEC-0028: diff.patch drops its trailing blank context lines (git diff --check); only input_identity changes

Command:
`cargo xtask goldens bless python_attribute_unpack_keeps_helper_reach --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_attribute_unpack_keeps_helper_reach (4)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_attribute_unpack_keeps_helper_reach --reason "..."`

Updated:
- `expected/human.txt`
