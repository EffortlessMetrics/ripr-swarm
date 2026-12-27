<!-- section: Fixed -->
- `ripr check` no longer calls a changed line in an iterator or `Drop` impl a
  gap when a test gets the value from a function and uses it, as in
  `start.iter_days().rev()`. It now says that it cannot tell, because no code
  in the test names the method that runs (#22116).
