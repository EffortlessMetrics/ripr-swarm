<!-- section: Fixed -->
- `ripr` no longer waits forever or reads without a limit when some Python sources, a `package.json` or a file named in a TypeScript rerun is a named pipe or a link to a device. These files are now read only when they are regular files. (#17514)
