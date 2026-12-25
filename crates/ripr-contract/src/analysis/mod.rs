//! Language-neutral analysis run DTOs (cancellation, per-language run
//! status, source-extension identity) and the dependency-free path and text
//! services the adapters share with the facade.

pub mod cancellation;
pub mod command_words;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub mod disk_spelling;
pub mod input_boundary;
pub mod language_outcome;
pub mod language_run;
pub mod path_glob;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub mod read_limit_disclosure;
pub mod router;
pub mod source_kind;
pub mod source_text;
pub mod trace_env;
pub mod work_counts;
