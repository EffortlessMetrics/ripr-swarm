# Golden Output Changes

## Pending — javascript_prototype_method_exposed

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`ripr check --root fixtures/javascript_prototype_method_exposed/input --diff fixtures/javascript_prototype_method_exposed/diff.patch --mode fast` with the affected output formats.

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_prototype_method_exposed (1)

Reason:
RIPR-SPEC-0243: a CommonJS prototype-assigned method is owned as an instance method (#17565)

Command:
`cargo xtask goldens bless javascript_prototype_method_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_prototype_method_exposed (2)

Reason:
RIPR-SPEC-0243: a CommonJS prototype-assigned method is owned as an instance method (#17565)

Command:
`cargo xtask goldens bless javascript_prototype_method_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_prototype_method_exposed (3)

Reason:
RIPR-SPEC-0243: a CommonJS prototype-assigned method is owned as an instance method (#17565)

Command:
`cargo xtask goldens bless javascript_prototype_method_exposed --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — javascript_prototype_method_exposed (4)

Reason:
RIPR-SPEC-0224: exposed finding with abstaining headline no longer says no discriminating test identified (#17145)

Command:
`cargo xtask goldens bless javascript_prototype_method_exposed --reason "..."`

Updated:
- `expected/human.txt`
