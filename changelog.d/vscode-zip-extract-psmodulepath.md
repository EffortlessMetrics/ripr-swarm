<!-- section: Fixed -->
- The VS Code extension's managed server download on Windows no longer fails
  with "Downloaded archive did not contain ripr.exe" when VS Code inherits a
  PowerShell 7 `PSModulePath` (for example when started from a PowerShell 7
  terminal). Extraction now runs Windows PowerShell with its own module path,
  and an extraction error is reported as itself (#9526).
