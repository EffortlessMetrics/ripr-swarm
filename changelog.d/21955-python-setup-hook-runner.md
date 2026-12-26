<!-- section: Fixed -->
- Python: a `pytest.skip` or `pytest.xfail` in a setup hook that pytest does not call for the test no longer hides the test: `setup_function` beside a test in a class, `setUp` in a plain class, `asyncSetUp` in a plain `TestCase`, or a nose-style `setup` (#21955).
