<!-- section: Security -->
- VS Code on Windows: the extension resolves `ripr` on PATH to an absolute
  `.com`, `.exe`, `.bat` or `.cmd` file before probing and launching it, so a
  `ripr.bat` or `ripr.exe` at the workspace root can no longer start in place
  of the server the probe checked. Empty, `.` and relative PATH entries are
  skipped, and an `.exe` starts without a shell (#17823).
