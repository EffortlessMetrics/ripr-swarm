<!-- section: Fixed -->
- When a TypeScript or JavaScript test imports `expect` from Vitest, `toMatchObject` now recognizes an exact string or flat array of strings, including values from literal `test.each` rows. This avoids suggesting a second equality check for a return value the test already checks (#18986).
