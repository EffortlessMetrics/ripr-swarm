<!-- section: Fixed -->
- On Windows, replacing a ripr output file that another program has open
  for reading (a virus scanner, search indexer, sync client or viewer) no
  longer fails on the first try: the final rename is retried for about a
  second, so a brief scan does not stop `ripr continue` or a report write.
  When the file stays held, the error names the likely cause and the fix
  instead of a bare `Access is denied. (os error 5)`, and the repair-attempt
  message spells the path like the rest of the run (#17912).
