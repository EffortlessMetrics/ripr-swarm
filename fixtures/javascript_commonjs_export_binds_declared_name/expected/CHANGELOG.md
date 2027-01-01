# Golden Output Changes

## Pending — javascript_commonjs_export_binds_declared_name (1)

Reason:
RIPR-SPEC-0243: a declared function is credited only through an export name bound to it (#17992)

Command:
`cargo xtask goldens bless javascript_commonjs_export_binds_declared_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_commonjs_export_binds_declared_name (2)

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`cargo xtask goldens bless javascript_commonjs_export_binds_declared_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
