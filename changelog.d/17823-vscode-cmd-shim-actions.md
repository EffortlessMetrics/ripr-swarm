<!-- section: Fixed -->
- VS Code on Windows: repair and attempt-status actions now run a `ripr.cmd`
  or `ripr.bat` server shim (Scoop, Chocolatey, npm) through cmd.exe with the
  same quoting as the server launch, instead of failing to start. An argument
  cmd.exe would rewrite (`%`, `!`, `"`, `^`, a line break) is refused with a
  message naming `ripr.server.path` (#17823).
- VS Code on Windows: a bare `ripr.server.path` such as `ripr` now resolves
  through PATH to one absolute file before the probe, so the server launch
  and the repair and attempt-status actions run the same file, and a `ripr`
  that is only on PATH as `ripr.cmd` reaches the actions as a shim (#17823).
