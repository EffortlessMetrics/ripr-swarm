#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(missing_docs))]
//! Contract types shared by the `ripr` facade and its internal support
//! crates (ADR 0027, #8382/#12726).
//!
//! This crate owns the language-neutral domain DTOs and value-origin shells
//! that language adapters and the facade exchange. It is an implementation
//! package published in lockstep with `ripr`; its types are re-exported at
//! their established `ripr::domain` paths and are not a separate public API.
//!
//! It also holds the small host services those adapters share with the
//! facade and that have no dependency above this crate: bounded file reads
//! ([`bounded_input`]) and, under [`analysis`], the run-scoped input
//! boundary, exact-spelling path checks, path globs, line-ending
//! normalization, the language path router, the command-word tokenizer, the
//! read-limit disclosure and the parse work counters; and under [`config`], the
//! per-language settings and path predicates the preview adapters read. They
//! sit here so an adapter can compile below the facade (#14199); the facade
//! keeps their crate-private paths.
//!
//! # Depend on `ripr`, not on this crate
//!
//! The supported Rust API is the [`ripr`](https://docs.rs/ripr) crate. It
//! re-exports the contract types an integration needs from its crate root
//! (`ripr::Finding`, `ripr::ExposureClass`, `ripr::Summary` and the other
//! types documented there), and its semver policy covers those paths.
//!
//! This crate carries no stability promise of its own. Any item here may be
//! renamed, moved or removed in any release, including a patch release, and
//! each `ripr` release requires exactly one `ripr-contract` version
//! (`=x.y.z`), so two `ripr-contract` versions never serve one `ripr`.
//! Enums and structs are deliberately not `#[non_exhaustive]`: `ripr` is
//! the only supported consumer and relies on exhaustive matching across the
//! crate boundary.
//!
//! # Cargo features
//!
//! The features exist for `ripr` and are not a configuration surface:
//!
//! - `lang-rust`, `lang-typescript`, `lang-python`, `lang-perl` mirror the
//!   `ripr` features of the same names, which forward to them. Enable
//!   language support on `ripr`.
//! - `test-fixtures` compiles shared fixture builders for `ripr`'s own test
//!   suite. It adds test-only items and is not meant for other crates.

pub mod analysis;
pub mod analysis_outcome;
pub mod bounded_input;
pub mod cache_integrity;
pub mod config;
pub mod core_error;
pub mod diff_scope_guard;
pub mod domain;
pub mod path_identity;
mod path_unicode;
pub mod value_origins;

#[cfg(test)]
mod static_limit_wire_tests;

#[cfg(test)]
mod test_activation_tests;
