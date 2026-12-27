# Golden Output Changes

## Pending — rust_method_own_doctest (1)

Reason:
RIPR-SPEC-0279: an inherent method's doc example relates only through a receiver of its own library type (#17427)

Command:
`cargo xtask goldens bless rust_method_own_doctest --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
