<!-- section: Fixed -->
- TypeScript: with no `ripr.toml`, a Laravel app is now analyzed. A `package.json` at the root with JavaScript or TypeScript under `resources/` switches the language on, as it already did for `src/`, `lib/` and the test directories. Beside a `Cargo.toml` still only `src/` counts (#21316).
