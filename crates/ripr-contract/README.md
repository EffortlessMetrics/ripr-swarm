# ripr-contract

Internal implementation package for `ripr` (ADR 0027).

`ripr-contract` holds the domain DTOs and adapter result shells used by the
`ripr` facade, and the small host services (bounded file reads, path and text
helpers) that the facade and its language adapters share. It is published to
crates.io only in lockstep with `ripr` (same version, exact version
requirement from its consumer). `cargo package` can package both crates
together, but the qualified `cargo install --offline` of the extracted `ripr`
crate still needs `ripr-contract` from a registry, so the real candidate
cannot be installed before `ripr-contract` is published.

The public API is the `ripr` crate: contract types are re-exported at their
established `ripr::` paths. This crate's own API is not a separate public
contract, carries no separate stability promise, and may change in any
release. Use `ripr`, not this crate, as a direct dependency.

## Cargo features

The features exist for `ripr` and are not a configuration surface. The
`lang-*` features mirror the `ripr` features of the same names, which forward
to them; enable language support on `ripr`. `test-fixtures` compiles shared
fixture builders for `ripr`'s own test suite and is not meant for other
crates.

## License

Licensed under either of

- Apache License, Version 2.0 (`LICENSE-APACHE`)
- MIT license (`LICENSE-MIT`)

at your option.
