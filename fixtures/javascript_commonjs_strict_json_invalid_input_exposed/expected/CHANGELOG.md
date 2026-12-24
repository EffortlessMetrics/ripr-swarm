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

## Pending — javascript_commonjs_strict_json_invalid_input_exposed (2)

Reason:
RIPR-SPEC-0243, RIPR-SPEC-0246 and RIPR-SPEC-0108. Refresh the human wording for an exposed finding whose observing test is not singled out (#18270). The verdict is unchanged (#17972).

Command:
`cargo xtask goldens bless javascript_commonjs_strict_json_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_commonjs_strict_json_invalid_input_exposed (3)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless javascript_commonjs_strict_json_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`
