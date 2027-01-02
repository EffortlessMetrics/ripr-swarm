//! Words of a mocking API that a test file only talks about (#23437).
//!
//! ```ts
//! // Create a mock logger that captures all calls
//! test('works with a mock', () => { .. });
//! ```

use std::ops::Range;

/// Whether the word at `at` stands in a comment, or in a string literal that is
/// prose (it holds a space). A string that is the bare word can name a member
/// (`vi['mock']`), a package name can be a mocking library (`'simple-mock'`),
/// and a file called `./mock` can hold the helper that replaces the member:
/// none of them is prose.
pub(super) fn is_prose(source: &str, at: Range<usize>) -> bool {
    let mask = super::classifier::ts_mask_keeping_byte_offsets(source);
    let blank = mask
        .get(at.clone())
        .is_some_and(|word| word.bytes().all(|byte| byte == b' '));
    if !blank || mask.len() != source.len() {
        return false;
    }
    let before = mask[..at.start].trim_end();
    if !before.ends_with(['\'', '"', '`']) {
        return true;
    }
    let after = mask[at.end..].trim_start();
    let end = source.len() - after.len();
    source
        .get(before.len()..end)
        .is_some_and(|text| text.contains(char::is_whitespace))
}
