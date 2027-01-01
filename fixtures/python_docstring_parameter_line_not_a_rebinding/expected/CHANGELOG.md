# Golden Output Changes

## Pending — python_docstring_parameter_line_not_a_rebinding (1)

Reason:
RIPR-SPEC-0238: One `weakly_exposed` finding that names the boundary input, as without the docstring line.

Command:
`cargo xtask goldens bless python_docstring_parameter_line_not_a_rebinding --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
