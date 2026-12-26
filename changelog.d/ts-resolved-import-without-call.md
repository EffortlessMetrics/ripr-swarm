<!-- section: Fixed -->
- TypeScript: when a test imports the changed function through a workspace package that resolves, but ripr finds no call of it to follow, the finding now says so. When the test does call it and ripr cannot follow that call (a mock of the source file, for example), the finding says that instead. It used to blame the package manifest, which was already right (#20900).
