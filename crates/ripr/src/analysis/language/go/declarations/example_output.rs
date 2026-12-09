//! Go examples read the last comment group inside the function body. Keep its
//! source range distinct from the declaration, including when the output is empty.
use super::super::parser::Limit;
use std::ops::Range;
use tree_sitter::Node;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExampleOutput {
    Absent,
    Directive {
        span: Range<usize>,
        unordered: bool,
        expected: String,
    },
    /// A block containing an embedded carriage return needs scanner normalization.
    Unresolved(Range<usize>),
}

pub(super) fn read(
    body: Node<'_>,
    source: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<ExampleOutput, Limit> {
    let mut cursor = body.walk();
    let mut group = Vec::new();
    let mut previous_end = body.start_byte();
    let mut inline = false;
    loop {
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        let node = cursor.node();
        if node.kind() == "comment" {
            let gap = &source[previous_end..node.start_byte()];
            let lines = gap.bytes().filter(|&b| b == b'\n').count();
            if group.is_empty()
                || !gap
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                || lines > usize::from(!inline)
            {
                group.clear();
                let before = source[..node.start_byte()]
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default();
                inline = !before.trim_matches([' ', '\t', '\r']).is_empty();
            }
            group.push(node);
            previous_end = node.end_byte();
        } else if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(classify(&group, source));
            }
        }
    }
}

fn classify(group: &[Node<'_>], source: &str) -> ExampleOutput {
    let (Some(first), Some(last)) = (group.first(), group.last()) else {
        return ExampleOutput::Absent;
    };
    let span = first.start_byte()..last.end_byte();
    let mut lines = Vec::new();
    for node in group {
        let raw = &source[node.byte_range()];
        let content = if let Some(comment) = raw.strip_prefix("//") {
            if let Some(text) = comment.strip_prefix(' ') {
                text
            } else if is_directive(comment) {
                continue;
            } else {
                comment
            }
        } else if let Some(comment) = raw.strip_prefix("/*").and_then(|c| c.strip_suffix("*/")) {
            if comment.contains('\r') {
                return ExampleOutput::Unresolved(span);
            }
            comment
        } else {
            return ExampleOutput::Unresolved(span);
        };
        let content = content.replace('\r', "");
        for line in content.split('\n') {
            let line = line.trim_end_matches([' ', '\t', '\r']);
            if !line.is_empty() || lines.last().is_some_and(|s: &String| !s.is_empty()) {
                lines.push(line.to_owned());
            }
        }
    }
    if lines.last().is_some_and(|s| !s.is_empty()) {
        lines.push(String::new());
    }
    let joined = lines.join("\n");
    // go/doc uses the POSIX whitespace class, including vertical tab.
    let text = joined.trim_start_matches([' ', '\t', '\n', '\u{000b}', '\u{000c}', '\r']);
    let (unordered, len) = if text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("output:"))
    {
        (false, 7)
    } else if text
        .get(..17)
        .is_some_and(|s| s.eq_ignore_ascii_case("unordered output:"))
    {
        (true, 17)
    } else {
        return ExampleOutput::Absent;
    };
    let suffix = text[len..].trim_start_matches(' ');
    let expected = suffix.strip_prefix('\n').unwrap_or(suffix).to_owned();
    ExampleOutput::Directive {
        span,
        unordered,
        expected,
    }
}

fn is_directive(comment: &str) -> bool {
    comment.starts_with("line ")
        || comment.starts_with("extern ")
        || comment.starts_with("export ")
        || comment.split_once(':').is_some_and(|(key, value)| {
            !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && value
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}
