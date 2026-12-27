<!-- section: Fixed -->
- Start here ranks a Python `def` / `async def` line ahead of lower unrelated
  findings when the changed behavior sits on that line (a default argument or a
  one-line body), instead of treating every `def` header as declaration-only
  (#22106).