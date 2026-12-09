//! Exercise the dormant producer at the same private module boundary used by
//! the adapter, without requiring Go dispatch or a public parser API.
#![cfg(feature = "lang-go")]
#[path = "../src/analysis/language/go/mod.rs"]
mod go;
