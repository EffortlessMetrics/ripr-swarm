<!-- section: Fixed -->
- `ripr check` on a diff that changes many lines of functions with many related
  tests no longer repeats the same per-test work for every changed line. A
  2,400-line code move in ripr itself takes about 6 minutes instead of 30, with
  the same findings (#19968).
