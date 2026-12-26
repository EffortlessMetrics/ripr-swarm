//! #20789: walk a `use` declaration's item list without recursion.
//!
//! The recursive reader went one stack frame per brace level and rescanned
//! the rest of the item at every level, so a deeply nested tree in a test
//! file (`use {{{{..b..}}}};`) overflowed a classify worker's stack and
//! aborted `ripr check`. This walker keeps the same reading (source order,
//! an item whose first `{` has no matching `}` is skipped, text after an
//! item's brace group is ignored) on an explicit stack and visits each byte
//! once, so no depth is too deep and no import is dropped.

/// Calls `leaf(prefix, item)` for every brace-less item of `items` in source
/// order, where `prefix` is `outer` followed by the heads of the brace
/// groups around the item, whitespace removed (`a::{b::{c}}` gives
/// `("a::b::", "c")`), and `item` is trimmed and not empty. Stops at the
/// first `leaf` that returns `true` and returns `true`; `false` when every
/// item was visited.
pub(super) fn walk_use_items(
    outer: &str,
    items: &str,
    mut leaf: impl FnMut(&str, &str) -> bool,
) -> bool {
    struct Frame {
        /// Where this group's items end (its `}` or the end of `items`).
        end: usize,
        /// The prefix length to restore when this group ends.
        restore: usize,
        pos: usize,
        item_start: usize,
        depth: i64,
        /// The current item opened a brace group (or an unmatched `{`), so
        /// it is not itself a leaf.
        braced: bool,
    }
    let bytes = items.as_bytes();
    let closes = brace_closes(bytes);
    let mut prefix = outer.to_string();
    let mut frames = vec![Frame {
        end: items.len(),
        restore: prefix.len(),
        pos: 0,
        item_start: 0,
        depth: 0,
        braced: false,
    }];
    let finish =
        |prefix: &str, item: &str, braced: bool, leaf: &mut dyn FnMut(&str, &str) -> bool| {
            let item = item.trim();
            !braced && !item.is_empty() && !item.contains('{') && leaf(prefix, item)
        };
    while let Some(top) = frames.last_mut() {
        if top.pos >= top.end {
            let item = items.get(top.item_start..top.end).unwrap_or("");
            if finish(&prefix, item, top.braced, &mut leaf) {
                return true;
            }
            prefix.truncate(top.restore);
            frames.pop();
            continue;
        }
        let at = top.pos;
        match bytes[at] {
            b'{' if top.depth == 0 && !top.braced => {
                top.braced = true;
                match closes.get(at).copied().flatten() {
                    Some(close) if close < top.end => {
                        let head: String = items
                            .get(top.item_start..at)
                            .unwrap_or("")
                            .split_whitespace()
                            .collect();
                        top.pos = close + 1;
                        let restore = prefix.len();
                        prefix.push_str(&head);
                        frames.push(Frame {
                            end: close,
                            restore,
                            pos: at + 1,
                            item_start: at + 1,
                            depth: 0,
                            braced: false,
                        });
                        continue;
                    }
                    // Unmatched: the rest of the list is this item, skipped.
                    _ => top.depth += 1,
                }
            }
            b'(' | b'[' | b'{' => top.depth += 1,
            b')' | b']' | b'}' => top.depth -= 1,
            b',' if top.depth == 0 => {
                let item = items.get(top.item_start..at).unwrap_or("");
                let braced = top.braced;
                top.item_start = at + 1;
                top.braced = false;
                if finish(&prefix, item, braced, &mut leaf) {
                    return true;
                }
            }
            _ => {}
        }
        if let Some(top) = frames.last_mut() {
            top.pos += 1;
        }
    }
    false
}

/// For each `{` byte, the index of its matching `}`, counting braces only.
fn brace_closes(bytes: &[u8]) -> Vec<Option<usize>> {
    let mut closes = vec![None; bytes.len()];
    let mut open = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'{' => open.push(at),
            b'}' => {
                if let Some(start) = open.pop()
                    && let Some(slot) = closes.get_mut(start)
                {
                    *slot = Some(at);
                }
            }
            _ => {}
        }
    }
    closes
}

#[cfg(test)]
mod tests;
