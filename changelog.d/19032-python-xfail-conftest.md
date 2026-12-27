<!-- section: Fixed -->
- Python now leaves a parameter table unread if it omitted an expected failure and a parent `conftest.py` mentions `runxfail`. A pytest hook can turn that row into an ordinary test that fails the run (#19032).
