//! Which names a file declares as types a bare path can name (#17827).
//!
//! `struct`, `enum`, `union` and `type` items put a name in the type
//! namespace. An associated type (`type Buffer;` in a `trait`, or
//! `type Buffer = ..;` in an `impl`) does not: it is only reachable as
//! `Self::Buffer` or `<T as Trait>::Buffer`, never as bare `Buffer`. Counting
//! it made an inherent `Buffer` look ambiguous whenever a trait of the same
//! workspace had an associated type of that name (itoa's `Sealed::Buffer`).
//!
//! The scan reads masked source text, so it also sees `macro_rules!` bodies,
//! where impls are often spelled. It only sets a `type` aside when the
//! innermost group around it is the body of an `impl` or `trait`, and no
//! enclosing group is a macro call other than a `macro_rules!` definition.
//! A brace block inside the header itself (a const generic argument or
//! default, `impl W<{ .. }>`) is not the body. Anything else, and any file
//! whose delimiters do not pair up anywhere, keeps the count (an ambiguous
//! name withholds credit; a missed one could give it).

const ITEM_KEYWORDS: [&str; 4] = ["struct", "enum", "union", "type"];

/// One open delimiter group.
struct Group {
    open: u8,
    /// Start of the text that heads the next group opened inside this one:
    /// just past the last `;`, `{` or `}` seen directly in this group.
    boundary: usize,
    /// This group is the body of an `impl` or `trait`.
    associated_items: bool,
    /// This group, or one around it, is the argument of a macro call that is
    /// not a `macro_rules!` definition. Such a macro may emit its tokens
    /// anywhere, so nothing inside is known to be an associated item.
    opaque_macro: bool,
}

/// The names `masked` (comments, strings and char literals blanked) declares
/// with `struct`, `enum`, `union` or `type`, one entry per declaration,
/// leaving out associated types.
pub(super) fn declared_type_names(masked: &str) -> Vec<&str> {
    let bytes = masked.as_bytes();
    let mut names = Vec::new();
    // Associated types set aside; counted after all when the file's
    // delimiters turn out not to pair up.
    let mut set_aside = Vec::new();
    let mut stack: Vec<Group> = Vec::new();
    let mut file_boundary = 0usize;
    // Delimiters that do not pair up: stop trusting the nesting.
    let mut unbalanced = false;
    let mut offset = 0usize;
    while let Some(&byte) = bytes.get(offset) {
        match byte {
            b'{' | b'(' | b'[' => {
                let (boundary, parent_opaque) =
                    stack.last().map_or((file_boundary, false), |top| {
                        (top.boundary, top.opaque_macro)
                    });
                let header = masked.get(boundary..offset).unwrap_or("");
                stack.push(Group {
                    open: byte,
                    boundary: offset + 1,
                    associated_items: byte == b'{' && heads_associated_items(header),
                    opaque_macro: parent_opaque || heads_opaque_macro_call(header),
                });
                offset += 1;
            }
            b'}' | b')' | b']' => {
                let expected = match byte {
                    b'}' => b'{',
                    b')' => b'(',
                    _ => b'[',
                };
                match stack.pop() {
                    Some(group) if group.open == expected => {}
                    _ => unbalanced = true,
                }
                if byte == b'}' {
                    match stack.last_mut() {
                        Some(top) => top.boundary = offset + 1,
                        None => file_boundary = offset + 1,
                    }
                }
                offset += 1;
            }
            b';' => {
                match stack.last_mut() {
                    Some(top) => top.boundary = offset + 1,
                    None => file_boundary = offset + 1,
                }
                offset += 1;
            }
            _ if is_ident_byte(byte) => {
                let end = bytes[offset..]
                    .iter()
                    .position(|byte| !is_ident_byte(*byte))
                    .map_or(bytes.len(), |length| offset + length);
                let word = masked.get(offset..end).unwrap_or("");
                if ITEM_KEYWORDS.contains(&word) {
                    let associated = word == "type"
                        && !unbalanced
                        && stack
                            .last()
                            .is_some_and(|top| top.associated_items && !top.opaque_macro);
                    if let Some(name) = declared_name(masked, end) {
                        if associated {
                            set_aside.push(name);
                        } else {
                            names.push(name);
                        }
                    }
                }
                offset = end;
            }
            _ => offset += 1,
        }
    }
    if unbalanced || !stack.is_empty() {
        names.append(&mut set_aside);
    }
    names
}

/// The identifier after an item keyword that ends at `after_keyword`, or
/// `$` when a macro fragment names the item.
fn declared_name(masked: &str, after_keyword: usize) -> Option<&str> {
    let rest = masked.get(after_keyword..)?.trim_start();
    let end = rest
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .unwrap_or(rest.len());
    if end > 0 {
        Some(&rest[..end])
    } else if rest.starts_with('$') {
        // `type $n = ..;` in a macro body: the generated name is unknown,
        // counted under `$` (#7666).
        rest.get(..1)
    } else {
        None
    }
}

/// Whether `header` (the text between the previous item boundary and a `{`)
/// starts an `impl` or `trait`: after attributes, visibility and the
/// `unsafe` / `default` / `auto` qualifiers, its first word is that keyword.
/// A macro arm (`(..) => {`) starts with a matcher, so it never qualifies.
fn heads_associated_items(header: &str) -> bool {
    // A `{` while a `<` of the header is still open is a const generic
    // block (`impl W<{ type Buffer = u8; 3 }> {}`), not the body: its items
    // are ordinary ones. `->` closes nothing, and a `<` or `>` inside
    // parentheses or brackets (`[u8; (2 > 1) as usize]`, `ty!(>)`) is not a
    // generic bracket of the header.
    let mut depth = 0i32;
    let mut nested = 0i32;
    let mut previous = 0u8;
    for byte in header.bytes() {
        match byte {
            b'(' | b'[' => nested += 1,
            b')' | b']' => nested -= 1,
            b'<' if nested == 0 => depth += 1,
            b'>' if nested == 0 && previous != b'-' => depth -= 1,
            _ => {}
        }
        if depth < 0 || nested < 0 {
            return false;
        }
        previous = byte;
    }
    if depth != 0 || nested != 0 {
        return false;
    }
    let mut rest = header.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix('#') {
            // `#[..]` or `#![..]`; brackets inside the attribute nest.
            let after = after.trim_start();
            let after = after.strip_prefix('!').unwrap_or(after).trim_start();
            let Some(closed) = skip_group(after, b'[', b']') else {
                return false;
            };
            rest = closed.trim_start();
            continue;
        }
        let end = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        match word {
            "impl" | "trait" => return true,
            "unsafe" | "default" | "auto" => rest = after.trim_start(),
            "pub" => {
                let after = after.trim_start();
                rest = if after.starts_with('(') {
                    match skip_group(after, b'(', b')') {
                        Some(closed) => closed.trim_start(),
                        None => return false,
                    }
                } else {
                    after
                };
            }
            _ => return false,
        }
    }
}

/// The text after the group that `text` opens with, or `None` when `text`
/// does not start with `open` or the group never closes.
fn skip_group(text: &str, open: u8, close: u8) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == open {
            depth += 1;
        } else if *byte == close {
            depth -= 1;
            if depth == 0 {
                return text.get(index + 1..);
            }
        }
    }
    None
}

/// Whether `header` ends in a macro call (`name!` before the delimiter) that
/// is not a `macro_rules! name` definition.
fn heads_opaque_macro_call(header: &str) -> bool {
    let header = header.trim_end();
    if header.ends_with('!') {
        return true;
    }
    // `macro_rules! name {`: the definition's own name follows the `!`.
    let name_start = header
        .char_indices()
        .rfind(|&(_, ch)| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let before_name = header.get(..name_start).unwrap_or("").trim_end();
    match before_name.strip_suffix('!') {
        Some(callee) => !callee.trim_end().ends_with("macro_rules"),
        None => false,
    }
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

#[cfg(test)]
mod tests;
