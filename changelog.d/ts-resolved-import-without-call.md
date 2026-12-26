<!-- section: Fixed -->
- TypeScript: when a test imports the changed function through a workspace package that resolves, but ripr finds no call of it to follow, the finding now says so. It used to blame the package manifest, which was already right (#20900).
