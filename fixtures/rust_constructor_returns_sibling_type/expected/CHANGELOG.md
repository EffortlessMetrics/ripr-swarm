# Golden Output Changes

## Pending — rust_constructor_returns_sibling_type (1)

Reason:
RIPR-SPEC-0197 #17150: a constructor returns the standard String through a re-export, so its caller cannot reach the local comparison helper.

Command:
`cargo xtask goldens bless rust_constructor_returns_sibling_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_constructor_returns_sibling_type (2)

Reason:
RIPR-SPEC-0197 #17150: main's shared next-step wording and legend placement changed; the verdict and stages are the same.

Command:
`cargo xtask goldens bless rust_constructor_returns_sibling_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_constructor_returns_sibling_type (3)

Reason:
RIPR-SPEC-0197: history-sync join wording for a missing test path; class unchanged

Command:
`cargo xtask goldens bless rust_constructor_returns_sibling_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
