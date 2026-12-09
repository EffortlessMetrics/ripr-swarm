<!-- section: Fixed -->
- Python assertions inside `contextlib.suppress(AssertionError)` or `pytest.raises(AssertionError)`, and assertions after the raising statement of a `pytest.raises` block, no longer count as strong exact-value checks, so such tests no longer report a changed behavior as `exposed` (#17971).
