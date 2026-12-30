<!-- section: Fixed -->
- A relative Jest `testMatch` such as `src/**/tests.ts` no longer gives
  coverage credit to files Jest skips. Use `<rootDir>/src/**/tests.ts`
  or `**/src/**/tests.ts` to select those files (#18845).
