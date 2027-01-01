//! #14175: an edit that leaves a line's code unchanged and only adds, removes
//! or rewords its trailing line comment seeds no probe. The seeding loop in
//! `diff.rs` asks these helpers; they read comment starts from the shared
//! lexical scanner so a `//` inside a string or block comment stays code.
//!
//! Equal text is not equal meaning when another edited line moved a comment
//! or string boundary, so every neutral pair also needs [`same_code_context`]:
//! the two lines must read as the same code, and hold the same string
//! contents, in their own files.

/// 1-based line of `source` to the byte column where that line's actual line
/// comment starts. A line comment runs to the end of its line, so each line
/// holds at most one.
pub(super) fn line_comment_columns(source: &str) -> std::collections::BTreeMap<usize, usize> {
    let mut columns = std::collections::BTreeMap::new();
    if !source.contains("//") {
        return columns;
    }
    let mut starts = crate::analysis::extract::line_comment_starts(source)
        .into_iter()
        .peekable();
    let (mut line, mut line_start) = (1usize, 0usize);
    for (offset, byte) in source.bytes().enumerate() {
        if starts.peek().is_none() {
            break;
        }
        if starts.next_if_eq(&offset).is_some() {
            columns.insert(line, offset - line_start);
        }
        if byte == b'\n' {
            line += 1;
            line_start = offset + 1;
        }
    }
    columns
}

/// Whether `after` and `before` hold the same code and differ only in a
/// trailing line comment that was added, removed or reworded (#14175). Each
/// `*_comment` is the byte column where that side's file reads an actual line
/// comment on the line (see [`line_comment_columns`]), so a `//` inside a
/// string or block comment is code or data here and keeps its probe. Fails
/// closed when neither side holds a comment, when a column does not land on
/// `//` in the changed text (a line-1 byte-order mark, a stale index), when
/// the code before the comment differs in any byte other than whitespace
/// before the comment, for a documentation comment (`///`, `//!`) on either
/// side, and for a line that is only a comment.
pub(super) fn is_trailing_line_comment_only_change(
    after: &str,
    after_comment: Option<usize>,
    before: &str,
    before_comment: Option<usize>,
) -> bool {
    if after == before || (after_comment.is_none() && before_comment.is_none()) {
        return false;
    }
    // `///` and `//!` are documentation attributes, tokens a macro can
    // match, so they are not comments here; `////` is an ordinary comment.
    let is_doc = |tail: &str| {
        tail.starts_with("//!") || (tail.starts_with("///") && !tail.starts_with("////"))
    };
    let code = |text: &'_ str, comment: Option<usize>| match comment {
        Some(at) => text
            .split_at_checked(at)
            .filter(|(_, tail)| tail.starts_with("//") && !is_doc(tail))
            .map(|(code, _)| code.trim_end().to_string()),
        None => Some(text.trim_end().to_string()),
    };
    match (code(after, after_comment), code(before, before_comment)) {
        (Some(after), Some(before)) => !after.trim().is_empty() && after == before,
        _ => false,
    }
}

/// One line read on its own: its masked code with whitespace runs collapsed,
/// and the raw text of each string and character literal in order. `None`
/// when the line ends inside a block comment or a string (it would not read
/// the same on its own as in its file), or when it holds a documentation
/// block comment (`/**`, `/*!`), which is an attribute a macro can match.
fn inline_code(line: &str) -> Option<(String, Vec<&str>, bool)> {
    let probe = format!("{line}\nX");
    let masked = crate::analysis::extract::mask_comments_and_strings(&probe);
    if !masked.ends_with('X') {
        return None;
    }
    let ranges = crate::analysis::extract::rust_identity_spans(line).literal_ranges;
    let literals: Vec<&str> = ranges
        .iter()
        .filter_map(|&(open, close)| line.get(open..=close))
        .collect();
    let masked_line = masked.get(..line.len())?;
    let is_comment = |at: usize| {
        masked_line.as_bytes().get(at) == Some(&b' ')
            && !ranges
                .iter()
                .any(|&(open, close)| (open..=close).contains(&at))
    };
    // An actual line comment ends the code; a `/*` after its `//` is
    // comment text, and a `///` or `//!` is a documentation attribute.
    let line_comment = crate::analysis::extract::line_comment_starts(line)
        .first()
        .copied();
    if line_comment.is_some_and(|at| {
        let tail = &line[at..];
        tail.starts_with("//!") || (tail.starts_with("///") && !tail.starts_with("////"))
    }) {
        return None;
    }
    let block_opens: Vec<usize> = line
        .match_indices("/*")
        .map(|(at, _)| at)
        .filter(|&at| is_comment(at) && line_comment.is_none_or(|start| at < start))
        .collect();
    let doc_comment = block_opens.iter().any(|&at| {
        let tail = &line[at..];
        tail.starts_with("/*!")
            || (tail.starts_with("/**") && !tail.starts_with("/***") && !tail.starts_with("/**/"))
    });
    if doc_comment {
        return None;
    }
    // Each literal becomes one `"` so its position stays visible; its text
    // is compared through `literals`.
    let mut code = String::with_capacity(masked_line.len());
    let mut at = 0;
    while let Some(character) = masked_line.get(at..).and_then(|rest| rest.chars().next()) {
        if let Some(&(_, close)) = ranges.iter().find(|&&(open, _)| open == at) {
            code.push('"');
            at = close + 1;
        } else {
            code.push(character);
            at += character.len_utf8();
        }
    }
    Some((token_spacing(&code), literals, !block_opens.is_empty()))
}

/// `code` with each whitespace run dropped unless it separates two tokens
/// that would otherwise join: two word characters (`a b` against `ab`), or
/// two punctuation characters that form a longer Rust token (`& &` against
/// `&&`). So `x = y ;` and `x = y;` read alike, as Rust reads them.
fn token_spacing(code: &str) -> String {
    const JOINING: [&str; 26] = [
        "&&", "||", "<<", ">>", "==", "!=", "<=", ">=", "->", "=>", "::", "..", "+=", "-=", "*=",
        "/=", "%=", "^=", "&=", "|=", "<-", "//", "/*", "*/", ".=", "#!",
    ];
    let is_word = |character: char| {
        crate::analysis::is_name_letter(character)
            || matches!(character, '_' | '"' | '\'')
            || !character.is_ascii()
    };
    let mut spaced = String::with_capacity(code.len());
    let mut pending_space = false;
    for character in code.trim().chars() {
        if character.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && let Some(previous) = spaced.chars().last() {
            let pair: String = [previous, character].into_iter().collect();
            if (is_word(previous) && is_word(character)) || JOINING.contains(&pair.as_str()) {
                spaced.push(' ');
            }
        }
        pending_space = false;
        spaced.push(character);
    }
    spaced
}

/// Whether `after` and `before` hold the same code and differ only in block
/// comments inside the line (`if x > 1 /* old */ {` reworded, added or
/// removed) and the spacing around them. Each line is read on its own, so
/// the caller must also check that each reads the same in its own file
/// ([`reads_alone_as_in_file`]). Fails closed when the texts are equal, when
/// neither side holds a block comment, when either line ends inside a
/// comment or string, for a documentation block comment, and for a line
/// with no code. A comment that separated two tokens (`a/*x*/b` against
/// `ab`) changes the collapsed code and keeps its probe.
pub(super) fn is_inline_block_comment_only_change(after: &str, before: &str) -> bool {
    if after == before || !(after.contains("/*") || before.contains("/*")) {
        return false;
    }
    match (inline_code(after), inline_code(before)) {
        (Some(after), Some(before)) => {
            (after.2 || before.2)
                && !after.0.is_empty()
                && (after.0, after.1) == (before.0, before.1)
        }
        _ => false,
    }
}

/// Whether `text`, the changed text of 1-based `line` of `file`, reads as
/// the same code alone as it does in its file: the masked line in the file,
/// whitespace collapsed, equals the line masked on its own. A line inside a
/// multi-line comment or string in its file masks differently and fails.
pub(super) fn reads_alone_as_in_file(file: &LexicalLines, line: usize, text: &str) -> bool {
    let alone = crate::analysis::extract::mask_comments_and_strings(text);
    let collapse = |masked: &str| masked.split_whitespace().collect::<Vec<_>>().join(" ");
    file.code(line, None)
        .is_some_and(|(in_file, _)| collapse(in_file) == collapse(&alone))
}

/// One file read by the shared lexical scanner: its text with comment and
/// string contents blanked, each line's byte range, and each string
/// literal's delimiter offsets.
pub(super) struct LexicalLines {
    masked: String,
    lines: Vec<(usize, usize)>,
    strings: Vec<(usize, usize)>,
}

impl LexicalLines {
    pub(super) fn of(source: &str) -> Self {
        // Each line's byte range without its line ending, so a CRLF line
        // and its LF twin cover the same columns.
        let mut lines = Vec::new();
        let mut start = 0;
        for piece in source.split_inclusive('\n') {
            let body = piece.strip_suffix('\n').unwrap_or(piece);
            let body = body.strip_suffix('\r').unwrap_or(body);
            lines.push((start, start + body.len()));
            start += piece.len();
        }
        Self {
            masked: crate::analysis::extract::mask_comments_and_strings(source),
            lines,
            strings: crate::analysis::extract::string_literal_spans(source)
                .into_iter()
                .map(|(open, close, _)| (open, close))
                .collect(),
        }
    }

    /// The 1-based `line` up to byte column `cut` (the whole line when
    /// `None`): its masked text without trailing whitespace, and the parts of
    /// string literals that lie in it, as columns.
    fn code(&self, line: usize, cut: Option<usize>) -> Option<(&str, Vec<(usize, usize)>)> {
        let (start, line_end) = *self.lines.get(line.checked_sub(1)?)?;
        let end = match cut {
            Some(cut) => start.checked_add(cut).filter(|end| *end <= line_end)?,
            None => line_end,
        };
        let text = self.masked.get(start..end)?.trim_end();
        let strings = self
            .strings
            .iter()
            .filter(|(open, close)| *open < end && *close >= start)
            .map(|(open, close)| (open.max(&start) - start, close.min(&end) - start))
            .collect();
        Some((text, strings))
    }
}

/// Whether line `new_line` of the new file and `old_line` of the old file,
/// each up to its own `*_cut` column, read as the same code in their own
/// files (#14175). A line that is live code on one side and comment text on
/// the other differs in its masked form; a line that is string content on one
/// side only differs in its string columns. Fails closed for a line or column
/// outside its file.
pub(super) fn same_code_context(
    new: &LexicalLines,
    new_line: usize,
    new_cut: Option<usize>,
    old: &LexicalLines,
    old_line: usize,
    old_cut: Option<usize>,
) -> bool {
    match (new.code(new_line, new_cut), old.code(old_line, old_cut)) {
        (Some(new), Some(old)) => new == old,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
