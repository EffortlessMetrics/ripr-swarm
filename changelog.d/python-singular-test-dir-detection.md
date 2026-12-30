<!-- section: Fixed -->
- Python: a project with no marker file whose tests live in `test/` (singular) now enables the Python preview on a zero-config `ripr check`, as `tests/` already did. Before, the first run read "The Python adapter is preview and not enabled" and asked for a hand-written `ripr.toml` (#17738).
