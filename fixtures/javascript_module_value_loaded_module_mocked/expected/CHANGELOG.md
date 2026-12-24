# Golden Output Changes

## Pending — javascript_module_value_loaded_module_mocked (1)

Reason:
RIPR-SPEC-0243: a module-scope value whose module a test loads reads static_unknown, a mocked module keeps no_static_path (#17558)

Command:
`cargo xtask goldens bless javascript_module_value_loaded_module_mocked --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_module_value_loaded_module_mocked (2)

Reason:
RIPR-SPEC-0243: diff.patch drops its trailing blank context line (git diff --check); only input_identity changes

Command:
`cargo xtask goldens bless javascript_module_value_loaded_module_mocked --reason "..."`

Updated:
- `expected/check.json`

## Pending — javascript_module_value_loaded_module_mocked (3)

Reason:
RIPR-SPEC-0088: runner-neutral no-related-test reason; projects on mocha/node:test are not told Jest/Vitest (#18348)

Command:
`cargo xtask goldens bless javascript_module_value_loaded_module_mocked --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_module_value_loaded_module_mocked (4)

Reason:
RIPR-SPEC-0088: runner-neutral preview card limits line (#19729)

Command:
`cargo xtask goldens bless javascript_module_value_loaded_module_mocked --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
