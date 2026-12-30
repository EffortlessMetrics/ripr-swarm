<!-- section: Fixed -->
- Rust: a changed function no longer lists the doc examples of other functions in the same file as related tests. In a library that keeps many functions in one file, they filled the hover and the report. An example that calls the changed function stays (#20306).
- Editor: the hover no longer ends its first line with "Hover the highlighted code to inspect the static evidence." The Problems row keeps it (#20306).
