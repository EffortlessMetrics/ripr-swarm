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
RIPR-SPEC-0028: #17881 body guard the test does not set reads as a conditional skip, so the assertion under if sys.platform == plan9 no longer earns weak credit (static_unknown)

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
