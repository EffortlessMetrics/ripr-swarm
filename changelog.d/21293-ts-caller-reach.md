<!-- section: Fixed -->
- TypeScript/JavaScript: a changed function that tests run only through another function (a member of an exported object, a callback, a factory, a long chain of callers) no longer reads `no_static_path` with "No statically linked test call"; the finding reads `static_unknown` and names the test and the function whose code leads to the change (#21293).
