<!-- section: Fixed -->
- TypeScript preview: a test that checks a value computed in `beforeEach`, or
  that reaches the changed function through a table of functions
  (`const table = { size: clamp }`), earns `exposed` when its check holds on
  the changed code alone. It read `static_unknown` before (#23218).
