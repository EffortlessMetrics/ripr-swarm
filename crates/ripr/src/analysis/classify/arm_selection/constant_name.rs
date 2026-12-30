//! A bare CamelCase pattern name that may be a constant (#18857).
//!
//! `pattern_head` reads `Zero =>` as a unit variant by its case alone, but
//! Rust resolves a bare pattern name to any constant in scope first and then
//! compares by value: with `const Zero: Option<u32> = Some(0);`, `Zero =>`
//! takes `Some(0)`. Reading it as a variant other than `Some` would let an
//! earlier `Zero` arm be ruled out for an input it actually takes, and so
//! credit a later arm the input never reaches. Such a name is unreadable
//! whenever a constant of that name may be in scope.

use super::flattened_use_paths;
use super::{declares_constant, parent_glob_may_rebind};

/// Whether the bare, payload-free pattern name `name` may resolve to a
/// constant in the owner's file: a `const`/`static` item of that name, an
/// import that binds it from a module (not from a type, whose members a
/// `use` brings in are variants), an alias to it, or a glob of a
/// module, which may bring in any name. An unread file, or one whose item
/// macros may declare a constant, counts as well.
///
/// A CamelCase segment the workspace gives a module (`mod Consts`, listed in
/// `module_names`) is no type (#20056).
///
/// `None` is the prelude's variant; a glob or an item macro bringing in a
/// constant of that name is not read as one, so only an explicit
/// declaration or import of `None` demotes it.
pub(super) fn bare_name_may_be_constant(
    owner_source: Option<&str>,
    name: &str,
    macro_may_declare: bool,
    module_names: &std::collections::BTreeSet<String>,
) -> bool {
    let prelude = name == "None";
    let Some(source) = owner_source else {
        return !prelude;
    };
    if (macro_may_declare && !prelude) || declares_constant(source, name) {
        return true;
    }
    let imports = flattened_use_paths(source);
    let rebinds = imports.iter().any(|import| {
        let mut segments = import.path.rsplit("::");
        let last = segments.next().unwrap_or("");
        let from_type = segments
            .next()
            .is_some_and(|segment| names_a_type(segment) && !module_names.contains(segment));
        match &import.alias {
            Some(alias) => alias == name,
            None if last == "*" => !prelude && !from_type && import.path != "super::*",
            None => last == name && !from_type,
        }
    });
    rebinds || (!prelude && parent_glob_may_rebind(source))
}

/// A `use` path segment that names a type rather than a module: it starts
/// with an uppercase letter. Unlike `is_variant_name` it needs no
/// lowercase letter, so `enum E` and `enum IP` count; Rust names modules in
/// snake_case (the `non_snake_case` lint), so an uppercase segment before
/// the last is an enum, struct or trait (#18857 review).
fn names_a_type(segment: &str) -> bool {
    segment.starts_with(|ch: char| ch.is_ascii_uppercase())
}

#[cfg(test)]
mod tests;
