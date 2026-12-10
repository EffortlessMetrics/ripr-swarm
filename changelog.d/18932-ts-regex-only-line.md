<!-- section: Fixed -->
- TypeScript and JavaScript: a changed line whose only code is a regex literal (a pattern Prettier wrapped under its `const`, or a pattern on its own argument row) now gets a finding like the one-line spelling does. `ripr check` used to report "no changed line is behavior ripr checks" for it, which hid 17 real surviving Stryker mutants in destr and pathe (#18932).
