<!-- section: Fixed -->
- `ripr check` and `ripr doctor` now detect an interrupted cherry-pick or revert under the reftable ref backend as well as the files backend, and a branch named `REVERT_HEAD` or `CHERRY_PICK_HEAD` no longer reads as one (#18030).
