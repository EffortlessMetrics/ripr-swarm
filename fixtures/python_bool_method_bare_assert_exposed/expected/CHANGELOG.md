# Golden Output Changes

## Pending — python_bool_method_bare_assert_exposed (1)

Reason:
RIPR-SPEC-0028: a bare assert on an inline-constructed receiver of a provably bool method is an exact pin (#18687)

Command:
`cargo xtask goldens bless python_bool_method_bare_assert_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_bool_method_bare_assert_exposed (2)

Reason:
RIPR-SPEC-0238: method annotated -> bool; self-rooted string predicate no longer read as bool (#18687)

Command:
`cargo xtask goldens bless python_bool_method_bare_assert_exposed --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_bool_method_bare_assert_exposed (3)

Reason:
RIPR-SPEC-0028: the positive fixture's method proves bool by a comparison body, not a -> bool annotation (#18687 review)

Command:
`cargo xtask goldens bless python_bool_method_bare_assert_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
