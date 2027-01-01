//! Patch-file input contracts for `ripr check --diff`.

#![cfg(feature = "lang-rust")]

#[path = "diff_file_contracts/diff_file_copy_sections.rs"]
mod diff_file_copy_sections;
#[path = "diff_file_contracts/diff_file_mnemonic_prefixes.rs"]
mod diff_file_mnemonic_prefixes;
#[path = "diff_file_contracts/diff_file_trailing_text.rs"]
mod diff_file_trailing_text;
#[path = "diff_file_contracts/diff_file_utf16.rs"]
mod diff_file_utf16;
#[path = "diff_file_contracts/inventory.rs"]
mod inventory;
