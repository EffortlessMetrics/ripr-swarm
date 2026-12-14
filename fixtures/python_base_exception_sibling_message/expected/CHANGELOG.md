# Golden Output Changes

## Pending — python_base_exception_sibling_message (1)

Reason:
RIPR-SPEC-0108: an assertion on a sibling BaseException message does not observe the edited raise (#17068)

Command:
`cargo xtask goldens bless python_base_exception_sibling_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_base_exception_sibling_message (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_base_exception_sibling_message --reason "..."`

Updated:
- `expected/human.txt`
