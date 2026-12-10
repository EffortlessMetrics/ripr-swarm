<!-- section: Fixed -->
- TypeScript: a module mock off the owner's path is kept as a `mocked_module` limit when the owner's imports pass through a bare specifier that no `package.json` declares and that is not a Node built-in (a Vite `resolve.alias` such as `datastore`, or a Jest `moduleNameMapper` key), since that specifier may load the mocked module (#19022).
