<!-- section: Fixed -->
- Python: a test that the project's default pytest run deselects or skips no longer counts as evidence. `addopts` `-m` and `-k` expressions and a `conftest.py` `pytest_collection_modifyitems` hook (such as the `--runslow` recipe) are now read, and a finding whose only related test they turn off reads `static_unknown` with the control named, not `exposed` (#17966).
