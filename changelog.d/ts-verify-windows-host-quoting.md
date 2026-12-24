<!-- section: Fixed -->
- On Windows, the printed TypeScript verify command quotes the test file path
  with double quotes, so a path such as `src/routes/+page.test.ts` or
  `app/(auth)/login.test.ts` reaches the test runner from cmd.exe without
  literal `'` characters. A path holding `$`, a backtick or `%` gets no
  command on Windows (#20657).
