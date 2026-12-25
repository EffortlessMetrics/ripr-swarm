//! Language-neutral analysis run DTOs (cancellation, per-language run
//! status, source-extension identity) and the dependency-free path and text
//! services the adapters share with the facade.

pub mod cancellation;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub mod disk_spelling;
pub mod input_boundary;
pub mod language_outcome;
pub mod language_run;
pub mod path_glob;
pub mod source_kind;
pub mod source_text;
