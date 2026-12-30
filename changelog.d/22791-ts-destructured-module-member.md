<!-- section: Fixed -->
- TypeScript preview: `const { run } = ns.other` no longer counts as the module's
  own `run` when the module writes `other` with another function of that name, so
  a test of that function no longer makes the change read `exposed` (#22791).
