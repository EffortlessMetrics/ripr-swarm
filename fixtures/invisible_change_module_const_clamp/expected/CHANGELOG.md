# Golden Output Changes

## Pending — invisible_change_module_const_clamp (1)

Reason:
RIPR-SPEC-0197: a module integer const the owner names is read as its literal; equal values at every asserted input are not exposed (#17347)

Command:
`cargo xtask goldens bless invisible_change_module_const_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — invisible_change_module_const_clamp (2)

Reason:
RIPR-SPEC-0197: a module integer const the owner names is read as its literal; equal values at every asserted input are not exposed (#17347)

Command:
`cargo xtask goldens bless invisible_change_module_const_clamp --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — invisible_change_module_const_clamp (3)

Reason:
RIPR-SPEC-0197: after #18209 the collapsing .min() step also leaves the owner pin weak; the module-const reading still marks infection weak (negative experiment: infection yes without it); verdict stays weakly_exposed

Command:
`cargo xtask goldens bless invisible_change_module_const_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — invisible_change_module_const_clamp (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless invisible_change_module_const_clamp --reason "..."`

Updated:
- `expected/human.txt`
