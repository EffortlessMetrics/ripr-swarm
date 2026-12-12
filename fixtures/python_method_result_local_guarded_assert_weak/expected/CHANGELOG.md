# Golden Output Changes

## Pending — python_method_result_local_guarded_assert_weak (1)

Reason:
RIPR-SPEC-0238: #17865 result-local assertion must read the changed sink

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_guarded_assert_weak (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/human.txt`
