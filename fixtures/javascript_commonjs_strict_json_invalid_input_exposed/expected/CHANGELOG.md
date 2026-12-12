# Golden Output Changes

## Pending — javascript_commonjs_strict_json_invalid_input_exposed (1)

Reason:
RIPR-SPEC-0243, RIPR-SPEC-0246 and RIPR-SPEC-0108. Strict CommonJS tests should give JSON.parse catch arms credit only when an input reaches them (#17972, #17777).

Command:
`ripr check --root fixtures/javascript_commonjs_strict_json_invalid_input_exposed/input --diff fixtures/javascript_commonjs_strict_json_invalid_input_exposed/diff.patch --mode fast` with `--json`, `--legend` and `--format human-full`, using the fixture output normalization from xtask.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
