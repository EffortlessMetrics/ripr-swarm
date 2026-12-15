# Golden Output Changes

## Pending — rust_tuple_guard_literal_first (1)

Reason:
RIPR-SPEC-0233/0443: literal-first assert_eq reads like call-first (#18248)

Command:
`cargo xtask goldens bless rust_tuple_guard_literal_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_tuple_guard_literal_first (2)

Reason:
RIPR-SPEC-0443: other-branch summary wording from main #18355 (related tests that can run the owner); class unchanged

Command:
`cargo xtask goldens bless rust_tuple_guard_literal_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_tuple_guard_literal_first (3)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_tuple_guard_literal_first --reason "..."`

Updated:
- `expected/human.txt`
