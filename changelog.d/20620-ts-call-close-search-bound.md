<!-- section: Changed -->
- `ripr check` no longer searches past the 8 KiB argument limit for the
  closing parenthesis of each call while looking for TypeScript or JavaScript
  prototype writes. A call that wraps a large body was read to its close once
  for itself and again for every call nested in it. A warm `check` of a
  17-file change in backstage went from about 5.5 s to 5.1 s with identical
  output (#20620).
