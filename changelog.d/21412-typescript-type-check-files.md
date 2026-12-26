<!-- section: Fixed -->
- TypeScript: a change in a file that only a type checker reads no longer gets findings that ask for a test. This covers `test-d/` (tsd's default directory) and the like (`test-dts/`, `dts-test/`, `type-tests/`, `typetests/`, `__typetests__/`), and an `errors.ts` with `// THROWS` comments for `check-dts` that no other file imports (#21412).
