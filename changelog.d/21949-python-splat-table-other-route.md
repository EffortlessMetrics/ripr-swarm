<!-- section: Fixed -->
- Python: a table passed as `f(*args)` that never enters the changed branch no longer hides a test that runs the branch through another function, a setup hook, a fixture, a helper module or another name (#21949).
- Python: when the direct test calls never enter the changed branch but another test may run it by such a way, the finding stays `weakly_exposed` and names that test. It no longer asks for an input the test may already pass (#21949).
