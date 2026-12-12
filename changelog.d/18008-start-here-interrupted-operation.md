<!-- section: Fixed -->
- `ripr check` human `Start here` now leads with the in-progress merge, rebase or cherry-pick and its finish-or-abort step when the run is stopped by `unresolved_conflict_markers`, ahead of any removed-code summary (#18008). Runs without conflict markers or without a Git operation in progress keep their bytes; machine formats, counts and exit code 2 are unchanged.
