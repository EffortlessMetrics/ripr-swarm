<!-- section: Fixed -->
- Python: a `pytest.raises(..., match=...)` or `assertRaisesRegex` pin on an earlier argument guard no longer credits a later line as `exposed` when nothing after that line can raise (a plain local assignment, a continuation line of a plain `return (...)`). The guard ends the call before the changed line runs (#17974).
