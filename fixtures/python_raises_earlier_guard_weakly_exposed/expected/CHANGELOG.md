# Golden Output Changes

## Pending — python_raises_earlier_guard_weakly_exposed (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_earlier_guard_weakly_exposed (1)

Reason:
RIPR-SPEC-0224: #17974 over-credit fixtures

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raises_earlier_guard_weakly_exposed (2)

Reason:
RIPR-SPEC-0224: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401)

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_earlier_guard_weakly_exposed (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raises_earlier_guard_weakly_exposed (4)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
