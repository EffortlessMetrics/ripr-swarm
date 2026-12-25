//! #20336: the owner's own name in a call of the owner is not a token of the
//! changed expression.
//!
//! A function named like a method its changed return calls (`max` calling
//! `.max()`, `sum` calling `.sum()`, `count` calling `.count()`) puts that
//! method's name among the probe tokens. Every direct assertion on the
//! function spells the same word as the call head (`assert_eq!(max(&[3, 9]),
//! 9)`), so the token reading credited any exact assertion as naming the
//! changed expression. Here the owner's name counts only where it is not the
//! head of a free call of the owner: a method call (`.max()`), a bare name or
//! a path segment still count.

use super::mask_comments_and_strings;

/// True when `text` names `owner` somewhere other than as the head of a
/// free call of the owner (`owner(..)`, `path::owner(..)`,
/// `owner::<T>(..)`). Comments and string contents are masked.
pub(super) fn names_owner_outside_its_calls(text: &str, owner: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(found) = masked[from..].find(owner) {
        let start = from + found;
        let end = start + owner.len();
        from = end;
        let whole_word = (start == 0 || !is_word(bytes[start - 1]))
            && bytes.get(end).is_none_or(|byte| !is_word(*byte));
        if !whole_word {
            continue;
        }
        let method = masked[..start].trim_end().ends_with('.');
        if method || !calls_at(&masked[end..]) {
            return true;
        }
    }
    false
}

/// True when `rest`, the text right after a name, opens that name's call:
/// optional whitespace, an optional turbofish `::<..>`, then `(`.
fn calls_at(rest: &str) -> bool {
    let mut rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix("::") {
        let Some(generics) = after.trim_start().strip_prefix('<') else {
            return false;
        };
        let mut depth = 1usize;
        let mut close = None;
        for (index, ch) in generics.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return false;
        };
        rest = generics[close + 1..].trim_start();
    }
    rest.starts_with('(')
}

#[cfg(test)]
mod tests {
    use super::names_owner_outside_its_calls;

    #[test]
    fn the_head_of_an_owner_call_is_not_a_mention() {
        for text in [
            "assert_eq!(max(&[3, 9]), 9);",
            "assert_eq!(count::<u8>(&[]), 0);",
            "assert_eq!(crate::sum(&[]), 0);",
            "assert_eq!(max (&[1]), 1, \"max of one\");",
            "assert_eq!(count::<Vec<u8>>(&[]), 0);",
        ] {
            assert!(
                !names_owner_outside_its_calls(text, text_owner(text)),
                "{text}"
            );
        }
    }

    #[test]
    fn a_method_a_name_or_a_path_segment_still_mentions_the_owner() {
        for (text, owner) in [
            (
                "assert_eq!(max(&a), a.iter().copied().max().unwrap());",
                "max",
            ),
            ("assert_eq!(v.iter().sum::<u32>(), 3);", "sum"),
            ("assert_eq!(count, 3);", "count"),
            ("assert_eq!(count::LIMIT, 3);", "count"),
        ] {
            assert!(names_owner_outside_its_calls(text, owner), "{text}");
        }
    }

    #[test]
    fn a_longer_word_containing_the_owner_is_not_a_mention() {
        assert!(!names_owner_outside_its_calls(
            "assert_eq!(maximum(&[3]), 3);",
            "max"
        ));
    }

    fn text_owner(text: &str) -> &'static str {
        ["max", "count", "sum"]
            .into_iter()
            .find(|owner| text.contains(owner))
            .unwrap_or("max")
    }
}
