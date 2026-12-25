# Golden Output Changes

## Pending — module_const_clamp_separating_input_exposed (1)

Reason:
RIPR-SPEC-0197: a module integer const the owner names is read as its literal; equal values at every asserted input are not exposed (#17347)

Command:
`cargo xtask goldens bless module_const_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — module_const_clamp_separating_input_exposed (2)

Reason:
RIPR-SPEC-0197: a module integer const the owner names is read as its literal; equal values at every asserted input are not exposed (#17347)

Command:
`cargo xtask goldens bless module_const_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — module_const_clamp_separating_input_exposed (3)

Reason:
RIPR-SPEC-0197: main's collapsing-step owner-pin rule now reads this control weakly_exposed with or without the module-const reading (negative experiment); under-credit tracked in #19662

Command:
`cargo xtask goldens bless module_const_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — module_const_clamp_separating_input_exposed (4)

Reason:
RIPR-SPEC-0197: the owner pin reads the module const, so the separating input is exposed again (#19662)

Command:
`cargo xtask goldens bless module_const_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — module_const_clamp_separating_input_exposed (5)

Reason:
RIPR-SPEC-0197: a test that one version fails is credited

Command:
`cargo xtask goldens bless module_const_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
