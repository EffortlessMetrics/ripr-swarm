<!-- section: Fixed -->
- Python: a test that builds a class inside `pytest.raises` no longer counts as checking a raise in its constructor when the `with` body also runs another statement or expression, such as `check_retries(-1); Config(retries=-1)`. That other code can raise the expected error itself, so the test passes whichever message the constructor raises (#19746).
