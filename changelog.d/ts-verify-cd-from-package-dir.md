<!-- section: Fixed -->
- TypeScript: `ripr check` run inside a workspace package prints a verify command that works there. The human text used the root-relative `(cd -- packages/b && ...)`, which fails inside `packages/b`. It now names the package from the current directory, and prints the plain command when you are already in it. JSON keeps the root-relative `cwd` (#20823).
