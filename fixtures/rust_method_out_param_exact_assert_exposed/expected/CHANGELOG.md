# Golden Output Changes

## Pending — rust_method_out_param_exact_assert_exposed (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17496 (rust_method_out_param_exact_assert_exposed), #17412

Command:
`cargo xtask goldens bless rust_method_out_param_exact_assert_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_method_out_param_exact_assert_exposed (2)

Reason:
RIPR-SPEC-0108: drop the trailing blank context line from diff.patch so git diff --check passes; same edit (#17496, #17412)

Command:
`cargo xtask goldens bless rust_method_out_param_exact_assert_exposed --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_method_out_param_exact_assert_exposed (3)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_method_out_param_exact_assert_exposed --reason "..."`

Updated:
- `expected/human.txt`
