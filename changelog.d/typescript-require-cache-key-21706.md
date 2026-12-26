<!-- section: Fixed -->
- A JavaScript or TypeScript test file that writes `require.cache` under a key that cannot name the changed module (a relative or bare string such as `'fake-key'`) no longer withholds credit for that module's functions. When the key may name the module, the limitation now says the file writes the module cache instead of saying it replaces the function (#21706).
