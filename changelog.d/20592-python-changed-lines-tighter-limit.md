<!-- section: Internal / CI -->
- The test that counts the text a Python check reads per changed line now
  fails when one extra changed line reads more than half of the file; the
  first limit sat above the four whole-file passes per line that main still
  had. It also counts the scan of re-export files for namespace writes
  (#20592).
