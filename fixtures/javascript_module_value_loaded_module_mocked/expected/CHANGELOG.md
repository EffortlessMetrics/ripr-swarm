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
RIPR-SPEC-0027: keep the repository-root package and workspace root value in human-full evidence; diff.patch drops its whitespace-only trailing context line

Command:
`cargo xtask goldens bless javascript_module_value_loaded_module_mocked --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
