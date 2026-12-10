<!-- section: Fixed -->
- VS Code on Windows: repair and attempt-status actions now run a `ripr.cmd`
  or `ripr.bat` server shim (Scoop, Chocolatey, npm) through cmd.exe with the
  same quoting as the server launch, instead of failing to start. An argument
  cmd.exe would rewrite (`%`, `!`, `"`, `^`, a line break) is refused with a
  message naming `ripr.server.path` (#17823).
