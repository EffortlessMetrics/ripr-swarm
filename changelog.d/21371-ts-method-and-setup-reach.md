<!-- section: Fixed -->
- TypeScript/JavaScript: a changed method or constructor that tested code leads to by its class (`Ky.create(..)`, `new Ky(..)`), and a changed function that a test file calls outside any test (`enableMapSet()`), no longer read `no_static_path`; the finding reads `static_unknown` and names the test file (#21371).
