//! An unwrapped pin beside a one-exit owner.
//!
//! When the changed expression is the owner's only exit
//! ([`super::ReturnPathGate::Any`]), `assert_eq!(owner(..), Some(3))` is
//! read as an exact pin of the returned value. The same comparison spelled
//! `assert_eq!(owner(..).unwrap(), 3)` holds exactly when the call returned
//! `Some(3)`: `Option::unwrap` and `Result::unwrap` are inherent and panic on
//! `None` / `Err`, so a passing test saw the `Some` / `Ok` payload. The
//! unwrapped spelling therefore reads as the wrapped comparison, as it
//! already does beside an `Ok(..)` / `Some(..)` tail with opposite early
//! exits (RIPR-SPEC-0225 decision 6).
//!
//! The reading needs the owner's declared return to be the standard
//! `Option<..>` or `Result<..>`, by the same authority
//! `callee_returns_std_result_or_option` uses: the declared head spells the
//! bare name, no workspace type takes that name, and the owner's file neither
//! imports another item under it nor binds the constructor names as values,
//! and the owner's module, and each module around it in the file, holds no
//! macro call other than a standard one that writes no type
//! ([`macro_made_name`], #21901).
//! Anything else (a custom type with its own `unwrap`, a path-qualified or
//! aliased return) keeps the refusal.

use super::super::super::rust_index::RustIndex;
use super::super::helper_transfer::file_rebinds_prelude_name;
use super::{declared_return_type, source_binds_value_name, workspace_type_name_count};
use std::path::Path;

mod macro_made_name;

/// The constructor an unwrapped pin stands for (`"Some"` or `"Ok"`) beside
/// the one-exit owner `name` declared at `owner_start_line` of `owner_file`,
/// or `None` when the assertion unwraps nothing or the owner's return is not
/// established as the standard `Option` / `Result`.
pub(super) fn wrapper(
    owner_file: &Path,
    owner_start_line: usize,
    name: &str,
    assertion: &str,
    index: &RustIndex,
) -> Option<&'static str> {
    // The owner lookup is a scan; only an assertion that unwraps needs it.
    if !assertion.contains(".unwrap()") && !assertion.contains(".expect(") {
        return None;
    }
    let owner = index.functions().iter().find(|function| {
        function.start_line == owner_start_line
            && function.name == name
            && function.file == owner_file
    })?;
    let returned = declared_return_type(&owner.body)?;
    let (std_type, head, opposite) = [("Option", "Some", "None"), ("Result", "Ok", "Err")]
        .into_iter()
        .find(|(std_type, _, _)| {
            returned
                .strip_prefix(std_type)
                .is_some_and(|rest| rest.trim_start().starts_with('<'))
        })?;
    if workspace_type_name_count(std_type, index) != 0 {
        return None;
    }
    let source = &index.files().get(owner_file)?.source;
    if file_rebinds_prelude_name(source, std_type)
        || [head, opposite]
            .into_iter()
            .any(|constructor| source_binds_value_name(source, constructor))
        || macro_made_name::module_macro_may_bind(
            owner_file,
            source,
            owner_start_line,
            name,
            std_type,
            index,
        )
    {
        return None;
    }
    Some(head)
}
