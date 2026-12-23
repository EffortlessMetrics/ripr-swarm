<!-- section: Fixed -->
- A same-file test that cannot run a type's `Display` or `Debug` `fmt` impl,
  such as one that only formats a plain number, no longer supplies the oracle
  for a change in a helper reached only through that impl (#20090).
