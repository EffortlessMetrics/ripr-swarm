<!-- section: Fixed -->
- A TypeScript module-level string constant changed (`export const GREETING =
  'hello'` -> `'hi'`) and read only through a template interpolation
  (`` `${GREETING}, ${name}` ``) or `+` concatenation in an exported function
  no longer reads `no_static_path` when a test calls that function. It reads
  `weakly_exposed` through the module-entry edge, never `exposed` from reach
  alone. An exported `const` primitive literal is now followed like a private
  one; an exported object or `let`, a tagged template and `X += s` still leave
  no edge (#12950).
