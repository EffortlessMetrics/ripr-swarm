<!-- section: Fixed -->
- `ripr check` lexes a Python function once for its guard-prefix reads and reuses
  its parameter rebinding scan across changed lines in that function, cutting a
  diff of 600 changed `if`/assignment pairs in one function from 7.3 s to 3.1 s
  in a debug build (#16443).
