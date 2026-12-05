#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(missing_docs))]
//! Contract types shared by the `ripr` facade and its internal support
//! crates (ADR 0027, #8382/#12726).
//!
//! This crate owns the language-neutral domain DTOs and value-origin shells
//! that language adapters and the facade exchange. It is an implementation
//! package published in lockstep with `ripr`; its types are re-exported at
//! their established `ripr::domain` paths and are not a separate public API.

pub mod analysis;
pub mod analysis_outcome;
pub mod cache_integrity;
pub mod config;
pub mod core_error;
pub mod domain;
pub mod path_identity;
mod path_unicode;
pub mod value_origins;

#[cfg(test)]
mod static_limit_wire_tests;
