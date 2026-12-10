# Golden Output Changes

## Pending — python_bool_method_bare_assert_exposed (1)

Reason:
RIPR-SPEC-0028: a bare assert on an inline-constructed receiver of a provably bool method is an exact pin (#18687)

Command:
`cargo xtask goldens bless python_bool_method_bare_assert_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
