<!-- section: Fixed -->
- Windows: ripr now reads an unquoted backslash in a repair command literally,
  as `cmd.exe` and PowerShell do, so a pasted `--root` with a drive letter and
  backslashes is no longer read as a relative path with the backslashes
  dropped when the command is checked (#19622).
