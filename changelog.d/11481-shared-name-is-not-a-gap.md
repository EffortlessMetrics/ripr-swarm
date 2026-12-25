<!-- section: Fixed -->
- Rust: a test whose name only shares a word with the changed function no
  longer makes ripr claim a test gap when a different test reaches the function
  through its callers. The finding now says that ripr cannot trace that path,
  and names the test to look at (#11481).
