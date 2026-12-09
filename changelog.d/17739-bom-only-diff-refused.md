<!-- section: Fixed -->
- `ripr check --diff` refuses a diff file that is only a UTF-16 byte-order mark
  (for example `printf '\377\376' > bad.diff`) with exit 2 and the next step
  `git diff --output=<file> ...`, instead of reporting "nothing was in scope
  (analysis complete)" and exiting 0. The shared diff loader makes the same
  refusal for stdin and every command that reads `--diff` (#17739).
