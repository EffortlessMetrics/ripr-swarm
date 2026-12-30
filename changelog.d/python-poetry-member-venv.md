<!-- section: Fixed -->
- Python: in a Poetry monorepo with one virtual environment at the root, the pytest command for a project that the root installs as a path dependency now runs from the root with `.venv/bin/python`, as it already did for a uv workspace member. It named PATH `python` in the project directory, which has none of the installed packages (#20823).
