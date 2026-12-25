# Golden Output Changes

## Pending — javascript_catch_json_parse_valid_input (1)

Reason:
RIPR-SPEC-0246 and RIPR-SPEC-0108: a catch arm guarding JSON.parse of valid JSON literals is unreached, with an invalid-input control (#17777)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_valid_input (2)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_catch_json_parse_valid_input (3)

Reason:
RIPR-SPEC-0079: use the canonical receipt filename for the printed gap ID (#16330)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_valid_input (4)

Reason:
RIPR-SPEC-0246: repair shape now uses the related node:assert test's own spelling (assert.strictEqual), #17346

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_valid_input (5)

Reason:
RIPR-SPEC-0087: a proved CommonJS binding no longer reads unresolved, a refused one names its require, and a change no related call runs offers no packet (#20501)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
