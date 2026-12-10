<!-- section: Fixed -->
- When Python analysis is enabled, the editor server now refreshes Python findings when pytest settings change, for example `testpaths` in `pyproject.toml` or `pytest.ini`. It used to keep the old finding although the tests were no longer collected (#18067). A Rust-only session, including a binary built without `lang-python`, ignores these files.
