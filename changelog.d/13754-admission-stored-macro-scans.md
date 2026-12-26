<!-- section: Changed -->
- A narrowed Rust run reads the macro bindings of the files it withholds
  from the stored per-file scans where the text and the crate answers the
  scan asked for are unchanged, so a repeat `ripr check` or an editor save
  parses fewer withheld files again (#13754).
