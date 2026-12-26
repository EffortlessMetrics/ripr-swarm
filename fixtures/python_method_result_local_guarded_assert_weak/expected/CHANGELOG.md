# Golden Output Changes

## Pending — python_method_result_local_guarded_assert_weak (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/human.txt`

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
RIPR-SPEC-0238: a Python finding a base would not start says it has no startable repair packet (#17401)

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_local_guarded_assert_weak (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_guarded_assert_weak (4)

Reason:
RIPR-SPEC-0028: an assertion behind a guard the test does not set does not establish that the check runs (#17881)

Command:
`cargo xtask goldens bless python_method_result_local_guarded_assert_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
