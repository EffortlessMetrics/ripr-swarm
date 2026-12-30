//! #22622: an integration test may call the owner through its package's own
//! library path with no `use` (`app::cut(100)`, `app::fees::cut(100)`).
//!
//! The repo view's guard readings (a seam inside an `if` block no call
//! enters, #18636; a seam after an early return every call takes, #18657)
//! read a test's owner calls as `owner(..)` or a path rooted in the owner's
//! own crate keywords. A package-path call was none of those, so the test
//! was unreadable and the seam kept its direct-call credit.
//!
//! This module only respells: it returns the test with that one path written
//! bare, for the existing reader to judge. It decides no credit. The path
//! is the one `own_crate_qualified_owner_path` establishes, the authority
//! that relates the test to the owner, so there is no second resolver.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use crate::analysis::rust_index::RustIndex;

/// `test` with every mention of `owner` spelled bare, when each mention in
/// the test's code is exactly the established package path. `None` when the
/// test spells no such path, or holds any other mention of the name: a bare
/// call beside the path may name another item, and a path the authority did
/// not establish may reach another crate. The caller then reads the test as
/// written.
pub(super) fn spelled_bare(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> Option<TestSummary> {
    let body = test.body.as_str();
    if !body.contains("::") {
        return None;
    }
    let path = super::super::own_crate_qualified_owner_path(index, test, owner)?;
    let qualifier = path.strip_suffix(owner.name.as_str())?;
    let masked = mask_comments_and_strings(body);
    let mentions = super::super::owner_pin::whole_word_offsets(&masked, &owner.name);
    if mentions.is_empty() {
        return None;
    }
    let continues_a_path = |ch: char| ch == ':' || ch == '_' || crate::analysis::is_name_letter(ch);
    let mut bare = String::with_capacity(body.len());
    let mut copied = 0;
    for mention in mentions {
        let start = mention.checked_sub(qualifier.len())?;
        if start < copied
            || masked.get(start..mention) != Some(qualifier)
            || masked[..start]
                .chars()
                .next_back()
                .is_some_and(continues_a_path)
        {
            return None;
        }
        bare.push_str(body.get(copied..start)?);
        copied = mention;
    }
    bare.push_str(body.get(copied..)?);
    Some(TestSummary {
        body: bare.into(),
        ..test.clone()
    })
}
