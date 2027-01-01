//! #23398: an expected value that the test names instead of writing it out.
//!
//! `let want = 9; assert_eq!(cut(6), want)` and `assert_eq!(cut(6), LIMIT)`
//! check what `assert_eq!(cut(6), 9)` does. A pin that runs both versions of
//! the owner has to know the value, so the name is followed to it.

use super::{
    assigned_value_offset, constant_scope, immutable_let_value, is_plain_identifier,
    receiver_let_bindings, single_constant_value,
};
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{RustIndex, TestSummary};
use crate::analysis::mask_comments_and_strings;
use std::collections::BTreeSet;
use std::path::Path;

/// The constants whose old value the diff may have replaced. A test that
/// compares the owner with one may pass on both versions: the two moved
/// together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::analysis::classify) struct ReplacedConstants {
    names: BTreeSet<String>,
    /// A removed line holds a value and no name (`18;` below `const LIMIT:
    /// u32 =`), so any constant may be the one.
    unnamed: bool,
}

impl ReplacedConstants {
    pub(in crate::analysis::classify) fn read(files: &[ChangedFile]) -> Self {
        let mut read = Self::default();
        for line in files.iter().flat_map(|file| &file.removed_lines) {
            let text = line.text.trim();
            let mut words = text
                .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .filter(|word| !word.is_empty());
            while let Some(word) = words.next() {
                if matches!(word, "const" | "static") {
                    read.names.extend(words.next().map(str::to_string));
                }
            }
            read.unnamed |= text.ends_with(';') && !text.contains([' ', '=']);
        }
        read
    }

    fn may_hold(&self, name: &str) -> bool {
        self.unnamed || self.names.contains(name)
    }
}

/// The value `operand` stands for, when it is a name. A constant is read only
/// when the diff is known to leave it alone. `owner` is the changed
/// function's name and file.
pub(super) fn named_expected_value(
    index: &RustIndex,
    test: &TestSummary,
    operand: &str,
    owner: (&str, &Path),
    replaced: Option<&ReplacedConstants>,
) -> Option<String> {
    let is_kept = |name: &str| replaced.is_some_and(|replaced| !replaced.may_hold(name));
    let value = follow_name(index, test, operand, owner, &is_kept)?;
    // The shared reading blanks a text (`let want = "ab-101";`). The one `let`
    // of this name still has it.
    let written = receiver_let_bindings(test, operand.trim()).and_then(|bindings| {
        let [binding] = bindings.as_slice() else {
            return None;
        };
        let start = assigned_value_offset(&mask_comments_and_strings(binding))?;
        Some(binding.get(start..)?.trim().to_string())
    });
    Some(match written {
        Some(text) if !is_plain_identifier(&text) => text,
        _ => value,
    })
}

/// See [`super::expected_operand_value`]. `reads_constant` says which
/// constants may be read.
pub(super) fn follow_name(
    index: &RustIndex,
    test: &TestSummary,
    operand: &str,
    (owner_name, owner_file): (&str, &Path),
    reads_constant: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let in_scope = constant_scope(index, test, owner_file);
    let mut seen = BTreeSet::new();
    let mut current = mask_comments_and_strings(operand).trim().to_string();
    let mut value = None;
    while is_plain_identifier(&current) && current != owner_name && seen.insert(current.clone()) {
        let next =
            receiver_let_bindings(test, &current).and_then(|bindings| match bindings.as_slice() {
                [binding] => immutable_let_value(index, test, binding),
                [] if reads_constant(&current) => single_constant_value(index, &current, &in_scope),
                _ => None,
            });
        let Some(next) = next else {
            break;
        };
        current = next.trim().to_string();
        value = Some(current.clone());
    }
    value
}

#[cfg(test)]
mod tests;
