<!-- section: Fixed -->
- The "not ready" reason that bare `ripr repair` and `ripr agent stub` give
  when `ripr check` reads a changed spot as `weak` or `unrevealed` no longer
  says "tests reach it" when the finding's reach is unconfirmed or
  callee-only. It now says ripr could not confirm that a test reaches it. A
  confirmed reach keeps the old wording, and the reason's lead
  (`` `ripr check` reads this changed code as <class> ``) is unchanged, as is
  the `error.kind` consumers branch on (#18028).
