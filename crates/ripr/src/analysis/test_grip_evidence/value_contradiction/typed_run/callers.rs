//! Which tests name the owner when other types have a function of its name
//! (#21671).

use super::decimals::FloatType;
use super::values::IntType;
use crate::analysis::RustIndex;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary, TestSummary};

/// The types of the standard library whose `from` calls none of the crate's.
const LIBRARY_TYPES: [&str; 8] = [
    "Arc", "Box", "Cow", "PathBuf", "Rc", "String", "Vec", "char",
];

/// Whether every mention of the owner's name in `test` is `Other::name`, for
/// a type that has its own function of that name.
pub(super) fn names_only_others(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let body = mask_comments_and_strings(test.body.as_str());
    let Some(holders) = holders_of(&body, &owner.name) else {
        return false;
    };
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let source = &file.data().source;
    holders.iter().all(|holder| {
        let of_the_crate = || {
            index.functions().iter().any(|function| {
                function.name == owner.name
                    && matches!(&function.impl_context,
                        FunctionImplContext::Impl { self_type } if self_type == holder)
            })
        };
        let of_the_library = || {
            LIBRARY_TYPES.contains(holder)
                || IntType::named(holder).is_some()
                || FloatType::named(holder).is_some()
        };
        holder != self_type
            // Another name for the owner's type.
            && !source.contains(&format!(" as {holder}"))
            && !source.contains(&format!("type {holder}"))
            && (of_the_crate() || of_the_library())
    })
}

/// The `Other` of each `Other::name`. `None` when `name` stands alone, behind
/// a dot or behind anything else.
fn holders_of<'b>(body: &'b str, name: &str) -> Option<Vec<&'b str>> {
    let in_a_name = |character: char| character.is_alphanumeric() || character == '_';
    let mut holders = Vec::new();
    for (at, _) in body.match_indices(name) {
        let (before, after) = (body.get(..at)?, body.get(at + name.len()..)?);
        if before.ends_with(in_a_name) || after.starts_with(in_a_name) {
            continue;
        }
        let before = before.strip_suffix("::")?;
        let holder = before.rsplit(|character| !in_a_name(character)).next()?;
        holders.push(holder);
    }
    holders
        .iter()
        .all(|holder| !holder.is_empty())
        .then_some(holders)
}

#[cfg(test)]
mod tests;
