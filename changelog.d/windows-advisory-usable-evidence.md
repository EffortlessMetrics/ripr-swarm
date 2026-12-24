<!-- section: Internal / CI -->
- The nightly Windows Advisory lane can reach a verdict again: the
  `generated_review_workflow` test target compiles on Windows, the PowerShell
  shell-form test no longer writes CLIXML into the libtest result rows, and
  the file-policy facade runs from a copy of its test executable with
  deadlines that cover its own Cargo builds (#20633, #12668).
