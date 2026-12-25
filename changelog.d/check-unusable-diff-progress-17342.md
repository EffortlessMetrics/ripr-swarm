<!-- section: Fixed -->
- `ripr check` on a diff it cannot use (a `--diff` file that is not a unified diff, or a Git diff with combined hunks or conflict markers) now reports only that problem, without a trailing `ripr progress: failed` line that looked like a crash (#17342).
