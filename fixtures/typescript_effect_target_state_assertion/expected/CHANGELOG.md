# Golden Output Changes

## Pending — typescript_effect_target_state_assertion (1)

Reason:
RIPR-SPEC-0243: an exact assertion credits a side-effect edit only when it reads state the changed statement writes (#18059)

Command:
`cargo xtask goldens bless typescript_effect_target_state_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_effect_target_state_assertion (2)

Reason:
RIPR-SPEC-0243: add human-full golden for the effect-target pair (#18059)

Command:
`cargo xtask goldens bless typescript_effect_target_state_assertion --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_effect_target_state_assertion (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_effect_target_state_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
