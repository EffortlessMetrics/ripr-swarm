# Golden Output Changes

## Pending — ts_changed_field_unchanged_child (1)

Reason:
RIPR-SPEC-0243: new fixture pinning the #14858 unchanged-child downgrade

Command:
`cargo xtask goldens bless ts_changed_field_unchanged_child --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — ts_changed_field_unchanged_child (2)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless ts_changed_field_unchanged_child --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_changed_field_unchanged_child (3)

Reason:
RIPR-SPEC-0243: quote the changed nested field value whole (#17566)

Command:
`cargo xtask goldens bless ts_changed_field_unchanged_child --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_changed_field_unchanged_child (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_changed_field_unchanged_child --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
