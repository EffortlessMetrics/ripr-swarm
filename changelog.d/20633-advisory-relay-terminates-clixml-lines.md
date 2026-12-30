<!-- section: Internal / CI -->
- The Windows advisory step runner now terminates every relayed line, breaking
  the line after a PowerShell CLIXML document, so a child that writes
  serialized records without a trailing newline can no longer glue the next
  libtest result row onto it and turn both advisory samples into incomplete
  evidence (#20633).
