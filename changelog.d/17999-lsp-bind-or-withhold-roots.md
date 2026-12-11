<!-- section: Fixed -->
- The editor now withholds a gap-artifact command whose `--root` is `./sub`,
  `sub`, another absolute path or any `--root=<path>` spelling, instead of
  showing it as a portable command that would analyze whatever directory it is
  pasted into. `--root ./` binds to the selected workspace like `--root .`
  (#17999).
