<!-- section: Fixed -->
- TypeScript/JavaScript: AVA `t.like` is credited as a field pin only when the test is registered through AVA's own `test` and `t` is used solely as `t.method(...)`; a type-only `ava` import beside a `tap` test, or a rebound or passed-on `t`, stays `weakly_exposed` (#17692).
