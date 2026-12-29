<!-- section: Fixed -->
- Python findings for an edited `and`/`or` operand now explain when an
  earlier guard returns before the chain runs, including inside `bool(...)`.
  The finding stays `weakly_exposed` and keeps the same test advice (#22311).
