# Golden Output Changes

## Pending — javascript_rounding_wrap_whole_input (1)

Reason:
RIPR-SPEC-0248 and RIPR-SPEC-0108: a rounding call wrapped around a whole tested value is not discriminated, with a fractional control (#17778)

The fixture input holds the post-edit source (re-blessed 2026-12-09).

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_whole_input (2)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_rounding_wrap_whole_input (3)

Reason:
RIPR-SPEC-0079: use the canonical receipt filename for the printed gap ID (#16330)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_whole_input (4)

Reason:
RIPR-SPEC-0248: repair shape now uses the related node:assert test's own spelling (assert.strictEqual), #17346

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_whole_input (5)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
