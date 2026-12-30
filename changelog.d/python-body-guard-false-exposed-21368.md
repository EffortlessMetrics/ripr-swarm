<!-- section: Fixed -->

- Tighten the Python test-body guard reader so unrelated environment writes, unreadable keys, `sys.argv` assignment, in-block exits, undo/with-target patches, and similar shapes no longer false-credit `exposed` when the guard can still skip the assertion (#21368).
