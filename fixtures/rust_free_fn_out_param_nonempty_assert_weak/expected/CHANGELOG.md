# Golden Output Changes

## Pending — rust_free_fn_out_param_nonempty_assert_weak (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17496 (rust_free_fn_out_param_nonempty_assert_weak), #17412

Command:
`cargo xtask goldens bless rust_free_fn_out_param_nonempty_assert_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_free_fn_out_param_nonempty_assert_weak (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_free_fn_out_param_nonempty_assert_weak --reason "..."`

Updated:
- `expected/human.txt`
