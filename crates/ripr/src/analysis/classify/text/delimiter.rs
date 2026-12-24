use super::super::activation::char_literal_close;

pub(in crate::analysis) fn delimited_contents_at(text: &str, open_index: usize) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.get(open_index) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let chars = text.char_indices().collect::<Vec<_>>();
    let mut at = chars.partition_point(|(idx, _)| *idx < open_index);
    while let Some(&(idx, ch)) = chars.get(at) {
        at += 1;
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            // A paren or quote spelled as a char literal (`')'`, `b'"'`) is
            // not a delimiter (#7990).
            '\'' => {
                if let Some(close) = char_literal_close(&chars, at - 1) {
                    at = close + 1;
                }
            }
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let start = open_index + 1;
                    return text.get(start..idx).map(ToString::to_string);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
