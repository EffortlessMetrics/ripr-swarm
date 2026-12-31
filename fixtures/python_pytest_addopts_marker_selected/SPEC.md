# Fixture: python_pytest_addopts_marker_selected

Spec: RIPR-SPEC-0238

Governing issue: #17966.

## Given

`pyproject.toml` sets `addopts = "-m 'not slow'"`. The test of the changed
`price` carries no mark; a sibling test in the same file is marked
`@pytest.mark.slow`.

## When

`cargo xtask fixtures python_pytest_addopts_marker_selected`

## Then

Exactly one finding, `exposed`. The native run passes on the old `price`
and fails on the new one, with the sibling deselected.

## Must Not

Lose the credit: a mark on another test of the file does not deselect this
one. This is the control of `python_pytest_addopts_marker_deselected`.
