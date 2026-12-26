<!-- section: Fixed -->
- The printed Jest verify command now runs the named test when its path holds
  pattern characters, as in `pages/[id]/x.test.ts`, `app/(auth)/x.test.ts` or
  `src/routes/+page.test.ts`. Jest read such a path as a regular expression and
  ran another file or found no tests; the command now passes
  `--runTestsByPath` for these paths (#20657).
