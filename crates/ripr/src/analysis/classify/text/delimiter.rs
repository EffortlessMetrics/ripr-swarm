use crate::analysis::extract::mask::{char_literal_close, raw_string_close};

pub(in crate::analysis) fn delimited_contents_at(text: &str, open_index: usize) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.get(open_index) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut resume = open_index;
    for (idx, ch) in text.char_indices() {
        if idx < resume {
            continue;
        }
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
            // A raw string (`r#"'"'"#`) is one unit: its inner quotes and
            // backslashes are content (#7990).
            '"' => match raw_string_close(bytes, idx) {
                Some(close) => resume = close + 1,
                None => in_string = true,
            },
            // A paren or quote spelled as a char literal (`')'`, `b'"'`) is
            // not a delimiter (#7990).
            '\'' => {
                if let Some(close) = char_literal_close(bytes, idx) {
                    resume = close + 1;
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
