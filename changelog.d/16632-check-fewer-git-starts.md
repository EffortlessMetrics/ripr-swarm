<!-- section: Changed -->
- `ripr check` starts fewer Git processes: it asks once per run whether Git
  tracks its cache directory, and shares one read of the ignored-file status
  between the parts that need it. A check of a small branch went from 27 to
  21 Git processes, and one of tokio from 27 to 19, with the same output.
  Each process start costs 150 ms and more on Windows (#16632).
