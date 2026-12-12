<!-- section: Fixed -->
- The editor sidecar no longer re-reads a finding's file through a plain open
  when it places a diagnostic. A file that is not a regular file, such as a
  FIFO swapped in after analysis, is refused, and the diagnostic stays on the
  analyzer's line instead of blocking the sidecar (#19029).
