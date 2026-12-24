<!-- section: Fixed -->
- The Python repair edit cage no longer counts Git-ignored logs and other run output under `.tox/` or `.nox/` as edits. Tracked files, non-ignored files, importable files, `bin/` and `Scripts/` contents and `pyvenv.cfg` stay observed, so creating or reinstalling into an environment during an attempt is still refused (#10801).
