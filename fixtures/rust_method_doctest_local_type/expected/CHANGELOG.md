# Golden Output Changes

## Pending — rust_method_doctest_local_type (1)

Reason:
RIPR-SPEC-0279: an inherent method's doc example relates only through a receiver of its own library type (#17427)

Command:
`cargo xtask goldens bless rust_method_doctest_local_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_method_doctest_local_type (2)

Reason:
RIPR-SPEC-0279: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_method_doctest_local_type --reason "..."`

Updated:
- `expected/human.txt`
