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
RIPR-SPEC-0197: the owner pin reads the module const, so the stay-weak control names the missing discriminating input like the literal spelling (#19662)

Command:
`cargo xtask goldens bless invisible_change_module_const_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
