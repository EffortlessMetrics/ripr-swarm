<!-- section: Fixed -->
- Python: a changed numeric literal no longer reads `exposed` when every name
  its expression reads is bound to a constant before it on every call and both
  versions compute the same value there (`x = 0` before `return x * 2` changed
  to `return x * 3`). The edit changes no behavior, so it emits no finding,
  like a comment-only change (#17255).
