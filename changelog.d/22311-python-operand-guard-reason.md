<!-- section: Fixed -->
- Python findings for an edited `and`/`or` operand now explain when an
  earlier guard returns before the chain runs, including inside `bool(...)`.
  The finding stays `weakly_exposed`. When an unconditional return makes
  the line unreachable, ripr no longer suggests a test input for it (#22311).
