<!-- section: Fixed -->
- TypeScript preview: a change in a function that tests reach only through its
  callers earns `exposed` when an equality on the caller holds on the changed
  code alone. It read `static_unknown` before, whatever the test checked
  (#21401).
