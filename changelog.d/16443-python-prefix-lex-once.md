<!-- section: Changed -->
- `ripr check` lexes a changed Python module once instead of once per changed
  line when it reads the statements above each changed guard. A diff of 1,200
  changed `if`/assignment pairs inside one function dropped from 41 s to 22 s
  in a debug build, with identical output (#16443).
