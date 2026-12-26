# Golden Output Changes

## Pending — javascript_commonjs_strict_json_valid_input (1)

Reason:
RIPR-SPEC-0243, RIPR-SPEC-0246 and RIPR-SPEC-0108. Strict CommonJS tests should give JSON.parse catch arms credit only when an input reaches them (#17972, #17777).

Command:
`ripr check --root fixtures/javascript_commonjs_strict_json_valid_input/input --diff fixtures/javascript_commonjs_strict_json_valid_input/diff.patch --mode fast` with `--json`, `--legend` and `--format human-full`, using the fixture output normalization from xtask.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_commonjs_strict_json_valid_input (2)

Reason:
RIPR-SPEC-0246: TypeScript unentered-guard notes say no related test statically reaches the changed line; GitHub annotation segments end with a period (#17342)

Command:
`cargo xtask goldens bless javascript_commonjs_strict_json_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
