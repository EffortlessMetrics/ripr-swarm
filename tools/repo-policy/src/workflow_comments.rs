//! Remove YAML comments without erasing scalar content from a policy scan.
//! This is lexical filtering, not YAML validation or scalar evaluation.

/// Preserve quotes, plain-scalar hashes and literal/folded block contents.
/// In particular, shell quotes inside a plain YAML scalar are ordinary text;
/// they cannot protect a whitespace-separated `#` from YAML's comment rule.
pub(crate) fn without_comments(text: &str) -> String {
    // YAML versions disagree about these Unicode line separators. Preserve all
    // source for a conservative marker scan instead of guessing a comment end.
    if text
        .chars()
        .any(|c| matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}'))
    {
        return text.to_string();
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut output = String::with_capacity(normalized.len());
    let mut quote = None;
    let mut block: Option<(usize, Option<usize>)> = None;
    let mut flow_depth = 0usize;
    let mut plain = false;
    let mut expect_scalar = true;
    let mut plain_indent = None;
    let mut pending_parent = None;

    for line in normalized.lines() {
        let bytes = line.as_bytes();
        let indent = bytes.iter().take_while(|byte| **byte == b' ').count();
        let blank = bytes.iter().all(|byte| matches!(*byte, b' ' | b'\t'));
        if let Some((parent, content)) = block {
            let content = content.unwrap_or(indent);
            if blank || (indent > parent && indent >= content) {
                if !blank {
                    block = Some((parent, Some(content)));
                }
                output.push_str(line);
                output.push('\n');
                continue;
            }
            block = None;
        }
        // Unicode whitespace such as NBSP is scalar content, not YAML separation.
        let comment = line.trim_start_matches([' ', '\t']).starts_with('#');
        if quote.is_none() && (blank || comment) {
            output.push('\n');
            continue;
        }
        if quote.is_none() && flow_depth == 0 {
            plain = plain_indent.is_some_and(|parent| indent > parent);
            expect_scalar = !plain;
            if !plain {
                plain_indent = None;
            }
        }

        let mut parent = plain_indent.or(pending_parent).unwrap_or(indent);
        let mut scalar_start = indent;
        let mut index = indent;
        let mut end = bytes.len();
        while index < bytes.len() {
            let byte = bytes[index];
            if let Some(delimiter) = quote {
                if delimiter == b'"' && byte == b'\\' {
                    index += 2;
                    continue;
                }
                if byte == delimiter {
                    if delimiter == b'\'' && bytes.get(index + 1) == Some(&b'\'') {
                        index += 2;
                        continue;
                    }
                    quote = None;
                }
                index += 1;
                continue;
            }
            if byte == b'#' && (index == 0 || matches!(bytes[index - 1], b' ' | b'\t')) {
                end = index;
                break;
            }
            if byte.is_ascii_whitespace() {
                index += 1;
                continue;
            }
            let separated = bytes.get(index + 1).is_none_or(u8::is_ascii_whitespace);
            if byte == b':' && (separated || (flow_depth > 0 && !plain)) {
                if flow_depth == 0 {
                    parent = scalar_start;
                }
                plain = false;
                expect_scalar = true;
            } else if flow_depth > 0 && matches!(byte, b',' | b']' | b'}') {
                if byte != b',' {
                    flow_depth -= 1;
                }
                plain = false;
                expect_scalar = byte == b',';
            } else if expect_scalar && matches!(byte, b'[' | b'{') {
                flow_depth += 1;
            } else if expect_scalar && matches!(byte, b'-' | b'?') && separated {
                // A block sequence entry or explicit mapping key precedes a node.
                parent = indent;
            } else if expect_scalar && matches!(byte, b'&' | b'!') {
                // Anchors and tags precede the scalar's actual style indicator.
                while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                continue;
            } else if expect_scalar && matches!(byte, b'\'' | b'"') {
                scalar_start = index;
                quote = Some(byte);
                plain = false;
                expect_scalar = false;
            } else if expect_scalar && flow_depth == 0 && matches!(byte, b'|' | b'>') {
                let header = line[index..].split_ascii_whitespace().next().unwrap_or("");
                if let Some(explicit_indent) = block_header_indent(header) {
                    // A header on its own line inherits the key/sequence node's
                    // indentation, not the header line's content indentation.
                    if index == indent && pending_parent.is_none() {
                        parent = 0;
                    }
                    block = Some((parent, explicit_indent.map(|extra| parent + extra)));
                }
                expect_scalar = false;
                plain = false;
            } else if expect_scalar {
                scalar_start = index;
                expect_scalar = false;
                plain = true;
            }
            index += 1;
        }
        if flow_depth == 0 {
            plain_indent = (plain && block.is_none()).then_some(parent);
            pending_parent = (expect_scalar && quote.is_none()).then_some(parent);
        }
        output.push_str(&line[..end]);
        output.push('\n');
    }
    output
}

fn block_header_indent(header: &str) -> Option<Option<usize>> {
    let mut indent = None;
    let mut chomp = false;
    for byte in header.bytes().skip(1) {
        match byte {
            b'1'..=b'9' if indent.is_none() => indent = Some(usize::from(byte - b'0')),
            b'+' | b'-' if !chomp => chomp = true,
            _ => return None,
        }
    }
    Some(indent)
}
