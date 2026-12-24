<!-- section: Fixed -->
- Windows: ripr now reads an unquoted backslash in a repair command literally,
  as `cmd.exe` and PowerShell do, so a pasted `--root D:\ws\sub` is no longer
  read as the relative path `D:wssub` when the command is checked (#19622).
