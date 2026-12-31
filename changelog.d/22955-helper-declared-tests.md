<!-- section: Fixed -->
- TypeScript/JavaScript: when a helper of the project declares the tests of a file (`defineTests(transform, names)`) or hands out `it` and `expect`, a function that file uses no longer reads `no_static_path`; the finding reads `static_unknown`, names the file and says why its tests cannot be read (#22955).
