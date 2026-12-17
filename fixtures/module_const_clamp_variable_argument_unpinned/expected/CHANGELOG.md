
## Pending — module_const_clamp_variable_argument_unpinned (1)

Reason:
RIPR-SPEC-0197: a const-read owner-pin comparison credits only a call it evaluates as separating (#19662 review)

Command:
`cargo xtask goldens bless module_const_clamp_variable_argument_unpinned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — module_const_clamp_variable_argument_unpinned (2)

Reason:
RIPR-SPEC-0197: the unread argument is a table-loop binding now that #19691 reads a let-bound literal (#19662)

Command:
`cargo xtask goldens bless module_const_clamp_variable_argument_unpinned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
