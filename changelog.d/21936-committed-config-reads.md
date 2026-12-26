<!-- section: Fixed -->
- `ripr check --committed` reads project configuration as committed too. An uncommitted edit to `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `pyproject.toml`, `pytest.ini`, `tox.ini`, `setup.cfg` or `conftest.py`, or an untracked or git-ignored source file, no longer changes the verdict on the commit, so the pre-push hook answers for what is being pushed (#21936).
