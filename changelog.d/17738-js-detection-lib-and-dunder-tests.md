<!-- section: Changed -->
- Zero-config detection now treats JavaScript or TypeScript source under
  `lib/` and `__tests__/` like `src/`, `test/` and `tests/` for a root with a
  `package.json`, so the common Jest layout (`lib/price.js` plus
  `__tests__/price.test.js`) enables the TypeScript preview instead of
  reporting "analysis incomplete". `package.json` alone, a stray script in
  another directory such as `assets/`, vendored or hidden trees, and a root
  beside a `Cargo.toml` (only `src/` counts) still do not enable it (#17738).
