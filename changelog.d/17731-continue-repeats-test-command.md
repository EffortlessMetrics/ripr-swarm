<!-- section: Changed -->
- `ripr continue` repeats the repair packet's test command under its
  `Next: Run the focused test` step for a Python or TypeScript repair, so you
  no longer scroll back to `ripr check` for it. The line says ripr did not run
  the command and which test it was written for. It is left out when you
  reported a test run or the packet no longer belongs to the attempt (#17731).
