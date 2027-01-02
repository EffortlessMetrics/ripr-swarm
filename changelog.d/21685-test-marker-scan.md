<!-- section: Changed -->
- `ripr check` looks for test markers in each loaded Rust file once per
  marker that no shorter marker covers and with a faster byte search,
  instead of comparing every built-in marker at every byte. A check after
  an edit on a 5,000-file workspace takes about 24 s instead of about 26 s;
  results are unchanged (#21685).
