# Golden Output Changes

## Pending — rust_new_method_exact_return_assert_exposed (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17328 (rust_new_method_exact_return_assert_exposed), #17412

Command:
`cargo xtask goldens bless rust_new_method_exact_return_assert_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_new_method_exact_return_assert_exposed (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_new_method_exact_return_assert_exposed --reason "..."`

Updated:
- `expected/human.txt`
