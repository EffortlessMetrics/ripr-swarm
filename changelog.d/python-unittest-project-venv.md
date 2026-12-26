<!-- section: Fixed -->
- Python: a `unittest` verify command names the project's virtual environment (`.venv/bin/python -m unittest ...`), as the pytest command already did. In a uv workspace the member's packages are installed only there, so the printed `python -m unittest ...` failed to import them while reading `high` confidence (#20823).
