# Golden output change: python_constructor_raise_error_compared_after_block

Reason:
RIPR-SPEC-0028: #21345 still exposed; the credited assertion is now the comparison that needs the changed text, not the bare pytest.raises

Command:
`cargo xtask goldens bless python_constructor_raise_error_compared_after_block --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
