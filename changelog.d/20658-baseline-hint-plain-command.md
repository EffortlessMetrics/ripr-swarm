<!-- section: Fixed -->
- `ripr baseline create --from-check` refusals and help now print
  `ripr check --candidate-tree HEAD`, one command that reads the same in POSIX
  sh, cmd.exe and PowerShell. `ripr check --candidate-tree` accepts `HEAD` and
  records the resolved tree object ID; other revision names are still refused
  (#20658).
