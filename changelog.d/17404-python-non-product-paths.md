<!-- section: Changed -->
- Python: a changed Sphinx `docs/conf.py`, a file under `typing_tests/`, or a repository-root `setup.py`/`noxfile.py` build script is no longer reported as production code with no test path. The check names these files as skipped, and `[languages.python] handwritten_files` admits one back (#17404).
