# Fixture: python_pytest_addopts_marker_deselected

Spec: RIPR-SPEC-0238

Governing issue: #17966.

## Given

`pyproject.toml` sets `addopts = "-m 'not slow'"`. The only test of the
changed `price` is marked `@pytest.mark.slow`, so a plain `pytest` run
reports it as deselected.

## When

`cargo xtask fixtures python_pytest_addopts_marker_deselected`

## Then

Exactly one finding, `static_unknown`, with the
`pytest.collection(-m)` activation control named. The native run reports
`1 deselected` on the old and on the new `price`.

## Must Not

Report `exposed`: the project's default invocation does not run the test.
The control is `python_pytest_addopts_marker_selected`.
