<!-- section: Fixed -->
- Python: a changed line that calls `keyword.iskeyword`, `keyword.issoftkeyword` or `typing.cast` (imported with `from ... import`) is no longer read as "cannot tell" because of the import. These standard functions depend only on their arguments. `os`, `sys`, `platform` and project imports keep the limit (#21212).
