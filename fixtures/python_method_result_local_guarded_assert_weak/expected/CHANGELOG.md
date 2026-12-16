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
