<!-- section: Fixed -->
- Python: a `pytest.raises` test again credits a change to an unpacking assignment (`a, b = (1,)` to `a, b = 1, 2`). The later-raise rule read such a line as unable to raise and dropped the exception assertion, so a test that goes red read `weakly_exposed` (#17974 follow-up, review comment on #18266).
