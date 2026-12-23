# Golden Output Changes

## Pending — python_bool_method_non_bool_weak (1)

Reason:
RIPR-SPEC-0028: a bare assert on a method that does not provably return bool stays weakly_exposed (#18687)

Command:
`cargo xtask goldens bless python_bool_method_non_bool_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
