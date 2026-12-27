<!-- section: Fixed -->
- TypeScript: a change in a file that only a type checker reads no longer gets findings that ask for a test. This covers `test-d/` (tsd's default directory) and the like (`test-dts/`, `dts-test/`, `type-tests/`, `typetests/`, `__typetests__/`), and an `errors.ts` with `// THROWS` comments for `check-dts`, as long as no other file may import it (#21412).
