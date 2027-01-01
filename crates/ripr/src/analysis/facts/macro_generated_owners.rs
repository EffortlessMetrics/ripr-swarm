//! The function a same-file `macro_rules!` invocation defines, read as a
//! synthetic function fact (RIPR-SPEC-0240 generated owner, #9478).
//!
//! `syntax::expand_owner_macro_at` expands the bounded shape it documents
//! into one line of Rust; this pass parses that line with the ordinary
//! file-fact producer and pins every line the fact carries to the
//! invocation, so a reader that locates the owner's change by line points
//! at the source the user wrote.
//!
//! The fact is never registered in the index. Every index reader that finds
//! an owner by name or line range (probe ownership, call identity, item
//! nesting, rival definitions) keeps seeing no function at the invocation,
//! which is the fail-closed reading. Only a caller that asks for the
//! generated owner of one changed line gets it, with its macro name, so it
//! can never be mistaken for a hand-written definition.

use super::FunctionFact;
use crate::analysis::syntax::ra::summarize_file_with_parser;
use crate::analysis::syntax::{
    ExpandedOwnerMacro, expand_owner_macro_at, expand_owner_macro_with_invocation,
};
use std::path::Path;

/// A function defined by an item-position macro invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct MacroGeneratedOwner {
    /// The macro the invocation names.
    pub macro_name: String,
    /// The expanded function, on one line, pinned to the invocation line:
    /// `start_line == end_line` is the invocation's line and `body` is the
    /// one-line expansion.
    pub function: FunctionFact,
}

/// The function the item-position invocation on `line` of `source` defines,
/// when the invocation and its definition fit the bounded expansion.
pub(in crate::analysis) fn macro_generated_owner(
    path: &Path,
    source: &str,
    line: usize,
) -> Option<MacroGeneratedOwner> {
    pinned(path, expand_owner_macro_at(source, line)?)
}

/// [`macro_generated_owner`] for the old side of a one-line edit of the
/// invocation: `before` replaces the invocation's line. The caller must only
/// ask when the diff changes no other line of the file, since the rest of
/// `source` (the definition included) is read as it is now.
pub(in crate::analysis) fn macro_generated_owner_before(
    path: &Path,
    source: &str,
    line: usize,
    before: &str,
) -> Option<MacroGeneratedOwner> {
    pinned(
        path,
        expand_owner_macro_with_invocation(source, line, before)?,
    )
}

/// A one-line edit of an owner-macro invocation read as an edit of the
/// generated function's tail (RIPR-SPEC-0197 generated owners, #9478).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct GeneratedOwnerChange {
    /// The generated function after the edit, pinned to the invocation line.
    pub owner: MacroGeneratedOwner,
    /// The function's tail expression before and after the edit. Every other
    /// part of the one-line expansion is identical on both sides.
    pub before_tail: String,
    pub tail: String,
}

/// The generated-owner reading of the edit `before` -> current text of the
/// invocation on `line`. The caller must establish that the diff changes no
/// other line of the file.
pub(in crate::analysis) fn generated_owner_change(
    path: &Path,
    source: &str,
    line: usize,
    before: &str,
) -> Option<GeneratedOwnerChange> {
    let after = macro_generated_owner(path, source, line)?;
    let old = macro_generated_owner_before(path, source, line, before)?;
    if old.macro_name != after.macro_name || old.function.name != after.function.name {
        return None;
    }
    let (before_tail, tail) = crate::analysis::syntax::changed_owner_tail(
        old.function.body.as_str(),
        after.function.body.as_str(),
    )?;
    Some(GeneratedOwnerChange {
        owner: after,
        before_tail,
        tail,
    })
}

fn pinned(path: &Path, expansion: ExpandedOwnerMacro) -> Option<MacroGeneratedOwner> {
    let facts = summarize_file_with_parser(path, &expansion.text).ok()?;
    if facts.used_lexical_fallback || !facts.tests.is_empty() {
        return None;
    }
    let [mut function] = <[FunctionFact; 1]>::try_from(facts.functions).ok()?;
    if function.name != expansion.owner_name || function.start_line != 1 || function.end_line != 1 {
        return None;
    }
    function.start_line = expansion.line;
    function.end_line = expansion.line;
    for call in &mut function.calls {
        call.line = expansion.line;
    }
    for returned in &mut function.returns {
        returned.line = expansion.line;
    }
    for literal in &mut function.literals {
        literal.line = expansion.line;
    }
    Some(MacroGeneratedOwner {
        macro_name: expansion.macro_name,
        function,
    })
}

#[cfg(test)]
mod tests;
